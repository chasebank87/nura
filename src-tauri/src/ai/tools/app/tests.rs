//! `app_status` and the app-state kinds of `find` (ticket 23) on a synthetic vault with a fixed clock.
//! Every name, id and amount is invented. Differencing tests make the same call twice with one change in
//! between and compare the bytes the model would get.

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::{Age, DEVICE_TOOLS, Fake, Files, Kept, Needs, Until, Usage, batch_kind, noon};
use crate::{
    ai::tools::{
        Ctx, call,
        tests::{conversation, valid},
        tool,
    },
    records::{
        Batch, ai_sent, assistant,
        assistant::Role,
        render_token::{self, ELSEWHERE, Rendered},
        settings, trash,
    },
    row,
    sync::commands::testing as synced,
    vault::db::memory,
};

const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
}

/// Runs a tool as the agent loop does, at `now` on `device`, and stores its result with the device that
/// asked. Checks the result against the tool's output schema.
fn run(
    db: &mut Connection,
    talk: &str,
    device: &Fake,
    today: NaiveDate,
    now: i64,
    name: &str,
    args: Value,
) -> Value {
    let id = uuid::Uuid::new_v4().to_string();
    let batch = Batch::begin(db, "Nura").unwrap();
    let ctx = Ctx::counted(&batch, talk, &id, today).unwrap().on(now, device);
    let out = call(&ctx, name, args).unwrap().value().clone();
    drop(ctx);
    let mut part = json!({ "part": "result", "id": id, "tool": name, "result": out });
    if DEVICE_TOOLS.contains(&name) {
        part["device"] = json!(ai_sent::device(&batch.tx).unwrap());
    }
    assistant::add_message(
        &batch,
        talk,
        Role::Tool,
        &json!({ "seq": 0, "turn": "t", "parts": [part] }),
        None,
    )
    .unwrap();
    batch.commit(None).unwrap();
    assert!(valid(&(tool(name).unwrap().output)(), &out), "{name}: {out:#}");
    out
}

/// The same call on Saturday 2026-12-05 at noon, on a device that knows nothing.
fn status(db: &mut Connection, talk: &str, topic: &str) -> Value {
    run(db, talk, &Fake::default(), day(5), noon(day(5)), "app_status", json!({ "topic": topic }))
}

fn customer(batch: &Batch, id: &str) {
    batch
        .create("customer", row! { "id" => id, "name" => format!("Invented {id}"), "county_fips" => "39049", "status" => "client" })
        .unwrap();
}

fn customers(db: &mut Connection, ids: &[&str]) {
    let batch = Batch::begin(db, "Vault").unwrap();
    for id in ids {
        customer(&batch, id);
    }
    batch.commit(None).unwrap();
}

#[test]
fn the_age_buckets_run_from_within_an_hour_to_over_30_days_and_a_clock_ahead() {
    let now = noon(day(15));
    assert_eq!(Age::of(None, now), Age::Never);
    assert_eq!(Age::of(Some(now - 10), now), Age::WithinHour);
    assert_eq!(Age::of(Some(now - 2 * HOUR), now), Age::Today);
    assert_eq!(Age::of(Some(now - DAY), now), Age::Days1To7);
    assert_eq!(Age::of(Some(now - 7 * DAY), now), Age::Days1To7);
    assert_eq!(Age::of(Some(now - 8 * DAY), now), Age::Days8To30);
    assert_eq!(Age::of(Some(now - 31 * DAY), now), Age::Over30Days);
    assert_eq!(Age::of(Some(now + HOUR), now), Age::ClockAhead);
    assert_eq!(Until::of(Some(now + 3 * DAY), now), Until::Days1To7);
    assert_eq!(Until::of(Some(now - 1), now), Until::Passed);
    assert_eq!(Until::of(None, now), Until::None);
}

#[test]
fn adding_one_customer_once_the_step_is_done_changes_no_byte_of_setup() {
    let mut db = memory();
    let talk = conversation(&mut db);
    let before = status(&mut db, &talk, "setup");
    assert_eq!(before["data"]["customers_added"], false);
    customers(&mut db, &["c01"]);
    let one = status(&mut db, &talk, "setup");
    assert_eq!(one["data"]["customers_added"], true);
    customers(&mut db, &["c02"]);
    let two = status(&mut db, &talk, "setup");
    assert_eq!(one.to_string(), two.to_string());
    assert!(!one.to_string().contains("customers\""), "{one}");
}

/// A backup log entry with customer and policy totals that must never go out.
fn backed_up(db: &Connection, at: i64) {
    let entry = json!([{
        "id": "bk-1", "at": at, "kind": "daily", "path": "/Invented/Backups/nura-backup.nura", "size": 48_000_000,
        "customers": 4321, "policies": 8765, "documents": 12, "records": 99_999, "missing_documents": 0,
        "damaged_documents": 0, "checked_at": at, "damaged": false,
    }]);
    settings::set(db, "backup.log", &entry.to_string()).unwrap();
    settings::set(db, "backup.schedule", "\"daily\"").unwrap();
}

#[test]
fn two_backup_results_a_day_apart_differ_only_in_their_ages_and_hold_no_customer_or_policy_count() {
    let mut db = memory();
    customers(&mut db, &["c01"]);
    let at = noon(day(5));
    backed_up(&db, at);
    let talk = conversation(&mut db);
    let device = Fake::default();
    let first =
        run(&mut db, &talk, &device, day(5), at + 2 * HOUR, "app_status", json!({ "topic": "backup" }));
    let second =
        run(&mut db, &talk, &device, day(6), at + 2 * HOUR + DAY, "app_status", json!({ "topic": "backup" }));
    assert_eq!(first["data"]["last_verified"], "today");
    assert_eq!(second["data"]["last_verified"], "1_7d");
    let blank = |v: &Value| {
        let mut v = v.clone();
        v["data"]["last_verified"] = json!("age");
        v.to_string()
    };
    assert_eq!(blank(&first), blank(&second));
    for text in [first.to_string(), second.to_string()] {
        for leak in ["4321", "8765", "99999", "customers", "policies", "Invented", "nura-backup"] {
            assert!(!text.contains(leak), "{leak} in {text}");
        }
    }
    assert_eq!(first["data"]["schedule"], "daily");
    assert_eq!(first["data"]["warning"], "none");
}

#[test]
fn a_sync_queue_that_grows_by_one_customer_gives_the_same_bytes_and_only_real_trouble_is_stuck() {
    let mut db = memory();
    let talk = conversation(&mut db);
    let quiet = status(&mut db, &talk, "sync");
    assert_eq!(quiet["data"]["has_stuck"], false);
    // A record whose clock is ahead is the skew, not a stuck row.
    synced::park(&db, "plan", "pl-ahead", "ahead", noon(day(5)) - HOUR);
    assert_eq!(status(&mut db, &talk, "sync")["data"]["has_stuck"], false);

    for row in ["c01", "c02", "c03"] {
        synced::pending(&db, "customer", row);
    }
    let three = status(&mut db, &talk, "sync");
    synced::pending(&db, "customer", "c04");
    let four = status(&mut db, &talk, "sync");
    assert_eq!(three.to_string(), four.to_string());
    assert_eq!(three["data"]["has_stuck"], true);
    assert!(!three.to_string().contains("pending"), "{three}");

    // A record waiting for its parent is stuck too.
    let mut other = memory();
    let talk = conversation(&mut other);
    synced::park(&other, "task", "t-1", "waiting", noon(day(5)) - HOUR);
    assert_eq!(status(&mut other, &talk, "sync")["data"]["has_stuck"], true);
}

#[test]
fn reminders_send_settings_and_never_how_many_are_scheduled() {
    let mut db = memory();
    let prefs = json!({ "tasks": true, "task_lead": 15, "events": true, "event_lead": 60, "daily": true, "daily_time": "08:30" });
    settings::set(&db, "reminders", &prefs.to_string()).unwrap();
    let talk = conversation(&mut db);
    let device = Fake { reminders: Some("allowed"), ..Fake::default() };
    let out =
        run(&mut db, &talk, &device, day(5), noon(day(5)), "app_status", json!({ "topic": "reminders" }));
    let data = &out["data"];
    assert_eq!(data["permission"], "allowed");
    assert_eq!(data["task_lead"], 15);
    assert!(data.get("scheduled_7_days").is_none());
    assert!(!out.to_string().contains("08:30") && !out.to_string().contains("daily_time"), "{out}");
}

/// 15 clients, each with one medical document, and 5 of them with a second, general one: 20 documents.
fn documents(db: &mut Connection) {
    let batch = Batch::begin(db, "Vault").unwrap();
    for i in 0..15 {
        let c = format!("c{i:02}");
        customer(&batch, &c);
        let mut docs = vec![("medical", format!("d-m{i:02}"))];
        if i < 5 {
            docs.push(("general", format!("d-g{i:02}")));
        }
        for (category, d) in docs {
            batch
                .create(
                    "document",
                    row! { "id" => d.clone(), "name" => format!("Invented {d}.pdf"), "category" => category },
                )
                .unwrap();
            batch
                .create(
                    "document_link",
                    row! { "document_id" => d, "kind" => "customer", "record_id" => c.clone() },
                )
                .unwrap();
        }
    }
    batch.commit(None).unwrap();
}

#[test]
fn storage_releases_document_files_and_the_ledger_then_hides_a_document_count_1_to_10_away() {
    // Without the storage call, the medical documents' count goes out: 15 people, and every parent
    // has the same 15.
    let mut db = memory();
    documents(&mut db);
    let alone = conversation(&mut db);
    let medical = json!({ "kind": "document", "where": [{ "category": "medical" }] });
    let found = run(&mut db, &alone, &Fake::default(), day(5), noon(day(5)), "find", medical.clone());
    assert_eq!(found["data"]["count"], 15);

    let talk = conversation(&mut db);
    let storage = status(&mut db, &talk, "storage");
    assert_eq!(storage["data"]["document_files"], 20);
    let found = run(&mut db, &talk, &Fake::default(), day(5), noon(day(5)), "find", medical);
    assert_eq!(found["data"]["count"], "withheld");
}

#[test]
fn storage_rounds_sizes_and_counts_replaced_vaults() {
    let mut db = memory();
    let talk = conversation(&mut db);
    let now = noon(day(5));
    let device = Fake {
        files: Files {
            usage: Some(Usage {
                records: 12_345_678,
                documents: 987_654_321,
                replaced: 3_000_000,
                other: 0,
                free: 250_400_000_000,
            }),
            snapshots: vec![],
            replaced: vec![Kept { id: "r1".into(), at: now - DAY, until: now + 6 * DAY, size: 3_000_000 }],
        },
        ..Fake::default()
    };
    let out = run(&mut db, &talk, &device, day(5), now, "app_status", json!({ "topic": "storage" }));
    let data = &out["data"];
    assert_eq!(data["records_mb"], 12);
    assert_eq!(data["documents_mb"], 990);
    assert_eq!(data["free_gb"], 250);
    assert_eq!(data["replaced"], json!({ "count": 1, "total_mb": 3, "next_delete": "1_7d" }));
}

/// Trashes the records in one batch.
fn trashed(db: &mut Connection, records: &[(&str, &str)]) {
    let batch = Batch::begin(db, "Remove").unwrap();
    for (table, id) in records {
        batch.trash(table, id).unwrap();
    }
    batch.commit(None).unwrap();
}

fn task(batch: &Batch, id: &str, customer: Option<&str>) {
    batch
        .create("task", row! { "id" => id, "title" => format!("Synthetic task {id}"), "due_date" => "2026-12-20", "customer_id" => customer })
        .unwrap();
}

/// `find(trash, kind: task, deleted: today)` then `rows`, today by the real clock, since Trash stamps it.
fn task_trash_rows(db: &mut Connection) -> String {
    let talk = conversation(db);
    let today = crate::records::today();
    let now = crate::vault::attempts::now() as i64;
    let device = Fake::default();
    let found = run(
        db,
        &talk,
        &device,
        today,
        now,
        "find",
        json!({ "kind": "trash", "where": [{ "kind": "task" }, { "deleted": "today" }] }),
    );
    assert_eq!(found["data"]["count"], "withheld");
    let set = found["data"]["set"].as_str().unwrap().to_owned();
    let rows = run(
        db,
        &talk,
        &device,
        today,
        now,
        "rows",
        json!({ "set": set, "fields": ["kind", "days_left"], "limit": 10 }),
    );
    rows.to_string()
}

#[test]
fn rows_of_trashed_tasks_are_refused_the_same_way_whatever_the_tasks_are_linked_to() {
    let mut empty = memory();
    let none = task_trash_rows(&mut empty);

    let mut unlinked = memory();
    {
        let batch = Batch::begin(&mut unlinked, "Vault").unwrap();
        task(&batch, "t-free", None);
        batch.commit(None).unwrap();
    }
    trashed(&mut unlinked, &[("task", "t-free")]);
    let free = task_trash_rows(&mut unlinked);

    let mut linked = memory();
    {
        let batch = Batch::begin(&mut linked, "Vault").unwrap();
        customer(&batch, "c01");
        task(&batch, "t-free", None);
        task(&batch, "t-linked", Some("c01"));
        batch.commit(None).unwrap();
    }
    trashed(&mut linked, &[("task", "t-free")]);
    trashed(&mut linked, &[("task", "t-linked")]);
    let with = task_trash_rows(&mut linked);

    assert_eq!(none, json!({ "status": "error", "error": "rows_need_person_scope" }).to_string());
    assert_eq!(none, free);
    assert_eq!(none, with);
}

#[test]
fn a_trash_batch_of_an_event_and_a_clients_task_is_person_bearing() {
    let mut db = memory();
    {
        let batch = Batch::begin(&mut db, "Vault").unwrap();
        customer(&batch, "c01");
        for e in ["e-mixed", "e-alone"] {
            batch.create("event", row! { "id" => e, "name" => format!("Synthetic {e}"), "kind" => "seminar", "date" => "2026-12-20", "status" => "planned" }).unwrap();
        }
        task(&batch, "t-linked", Some("c01"));
        batch.commit(None).unwrap();
    }
    trashed(&mut db, &[("event", "e-mixed"), ("task", "t-linked")]);
    trashed(&mut db, &[("event", "e-alone")]);
    let now = crate::vault::attempts::now() as i64;
    let held = trash::held(&db, now).unwrap();
    let mixed = held.iter().find(|h| h.kinds.contains(&"task")).unwrap();
    assert_eq!(mixed.main_kind, "event");
    assert_eq!(batch_kind(mixed), "task");
    let alone = held.iter().find(|h| !h.kinds.contains(&"task")).unwrap();
    assert_eq!(batch_kind(alone), "event");

    let talk = conversation(&mut db);
    let today = crate::records::today();
    let device = Fake::default();
    let mut find = |kind: &str| {
        let out = run(
            &mut db,
            &talk,
            &device,
            today,
            now,
            "find",
            json!({ "kind": "trash", "where": [{ "kind": kind }] }),
        );
        let set = out["data"]["set"].as_str().unwrap().to_owned();
        let rows = run(
            &mut db,
            &talk,
            &device,
            today,
            now,
            "rows",
            json!({ "set": set, "fields": ["kind", "main_count"], "limit": 10 }),
        );
        (out["data"]["count"].clone(), rows)
    };
    let (count, rows) = find("event");
    assert_eq!(count, 1);
    assert_eq!(rows["data"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(rows["data"]["rows"][0]["kind"], "event");
    let (count, rows) = find("task");
    assert_eq!(count, "withheld");
    assert_eq!(rows["error"], "rows_need_person_scope");
}

#[test]
fn sync_issues_of_plans_have_rows_and_unpinned_ones_dont() {
    let mut db = memory();
    let at = noon(day(5)) - 2 * HOUR;
    synced::notice(&db, "type_merged", "plan", "pl-1", at);
    synced::notice(&db, "duplicate", "customer", "c-1", at);
    synced::park(&db, "plan", "pl-2", "waiting", at);
    let talk = conversation(&mut db);
    let device = Fake::default();
    let now = noon(day(5));
    let plans = run(
        &mut db,
        &talk,
        &device,
        day(5),
        now,
        "find",
        json!({ "kind": "sync_issue", "where": [{ "record_kind": "plan" }] }),
    );
    assert_eq!(plans["data"]["count"], 2);
    let set = plans["data"]["set"].as_str().unwrap().to_owned();
    let rows = run(
        &mut db,
        &talk,
        &device,
        day(5),
        now,
        "rows",
        json!({ "set": set, "fields": ["kind", "record_kind", "at"], "limit": 10 }),
    );
    assert_eq!(
        rows["data"]["rows"].as_array().unwrap().iter().map(|r| r["kind"].clone()).collect::<Vec<_>>(),
        [json!("type_merged"), json!("waiting")]
    );
    assert_eq!(rows["data"]["rows"][0]["at"], "today");

    let all = run(&mut db, &talk, &device, day(5), now, "find", json!({ "kind": "sync_issue" }));
    assert_eq!(all["data"]["count"], "withheld");
    let set = all["data"]["set"].as_str().unwrap().to_owned();
    let rows = run(
        &mut db,
        &talk,
        &device,
        day(5),
        now,
        "rows",
        json!({ "set": set, "fields": ["kind"], "limit": 10 }),
    );
    assert_eq!(rows, json!({ "status": "error", "error": "rows_need_person_scope" }));
    // The status counts them by kind and record kind, hiding 1 to 10.
    let sync = status(&mut db, &talk, "sync");
    assert!(sync["data"]["issues"].as_array().unwrap().iter().all(|i| i["count"] == json!({ "lt": 11 })));
}

#[test]
fn the_last_verified_backup_renders_on_the_device_that_asked_and_says_so_on_another() {
    let mut db = memory();
    backed_up(&db, noon(day(5)) - DAY);
    let talk = conversation(&mut db);
    let device = Fake::default();
    let token = "app.backup.last_verified";
    // No call asked for the backup yet.
    assert!(matches!(render_token::app_token(&db, &talk, token, &device).unwrap(), Rendered::Refused { .. }));
    status(&mut db, &talk, "backup");
    let Rendered::Value { text, .. } = render_token::app_token(&db, &talk, token, &device).unwrap() else {
        panic!()
    };
    assert!(text.contains("2026"), "{text}");
    // An unknown field of the namespace says nothing.
    assert!(matches!(
        render_token::app_token(&db, &talk, "app.backup.customers", &device).unwrap(),
        Rendered::Refused { .. }
    ));

    // The same conversation as another device stored it.
    let other = conversation(&mut db);
    let result = json!({ "status": "ok", "data": { "topic": "backup" } });
    let parts = json!({ "seq": 0, "turn": "t", "parts": [
        { "part": "result", "id": "x", "tool": "app_status", "result": result, "device": "00000000000000aa" }
    ] });
    let batch = Batch::begin(&mut db, "Nura").unwrap();
    assistant::add_message(&batch, &other, Role::Tool, &parts, None).unwrap();
    batch.commit(None).unwrap();
    assert_eq!(
        render_token::app_token(&db, &other, token, &device).unwrap(),
        Rendered::Elsewhere { text: ELSEWHERE }
    );
}

#[test]
fn each_call_names_what_it_reads_from_the_device() {
    let status = |topic: &str| Needs::of("app_status", &json!({ "topic": topic }));
    assert_eq!(status("storage"), Needs { usage: true, kept: true, reminders: false });
    assert_eq!(status("snapshots"), Needs { usage: false, kept: true, reminders: false });
    for topic in ["reminders", "setup"] {
        assert_eq!(status(topic), Needs { usage: false, kept: false, reminders: true }, "{topic}");
    }
    for topic in ["backup", "sync", "devices", "security", "appearance", "nura", "scan"] {
        assert_eq!(status(topic), Needs::default(), "{topic}");
    }
    let kept = Needs { usage: false, kept: true, reminders: false };
    assert_eq!(Needs::of("find", &json!({ "kind": "snapshot" })), kept);
    assert_eq!(Needs::of("find", &json!({ "kind": "replaced" })), kept);
    assert_eq!(Needs::of("find", &json!({ "kind": "trash" })), Needs::default());
    assert_eq!(Needs::of("rows", &json!({ "set": "s_aaaaaa" })), kept);
    assert_eq!(Needs::of("describe", &json!({})), Needs::default());
    assert_eq!(Needs::of_token("storage"), Needs { usage: true, kept: false, reminders: false });
    assert_eq!(Needs::of_token("backup"), Needs::default());
}

#[test]
fn every_topic_fits_its_schema_on_an_empty_vault() {
    let mut db = memory();
    let talk = conversation(&mut db);
    for topic in super::Topic::ALL {
        let out = status(&mut db, &talk, topic.name());
        assert_eq!(out["status"], "ok", "{out}");
        assert_eq!(out["data"]["topic"], topic.name());
    }
    let bad = run(
        &mut db,
        &talk,
        &Fake::default(),
        day(5),
        noon(day(5)),
        "app_status",
        json!({ "topic": "customers" }),
    );
    assert_eq!(bad["error"], "invalid_input");
}

// ---- Turns with the fake model ----

mod turns {
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::{DAY, HOUR, backed_up, customers};
    use crate::{
        ai::{
            agent::{
                End,
                tests::{Play, Room, Scripted, play},
            },
            tools::app::{Fake, Files, Kept, Needs, Usage},
        },
        records::{render_token, settings},
        sync::commands::testing as synced,
        vault::db::memory,
    };

    fn calls(name: &str, args: Value) -> Play {
        let arguments = args.to_string();
        Play::Events(
            json!([{ "id": "gen-synth-a", "model": "anthropic/claude-haiku-5.5", "choices": [{ "delta": { "tool_calls": [
            { "index": 0, "id": "toolu_a", "type": "function", "function": { "name": name, "arguments": arguments } }
        ] }, "finish_reason": "tool_calls" }], "usage": { "cost": 0.0001 } }]),
        )
    }

    fn says(text: &str) -> Play {
        Play::Events(
            json!([{ "id": "gen-synth-a", "model": "anthropic/claude-haiku-5.5", "choices": [{ "delta": { "content": text }, "finish_reason": "stop" }], "usage": { "cost": 0.0001 } }]),
        )
    }

    /// The vault the coverage questions run on: two clients, a verified backup, a plan merged by sync,
    /// one row from a newer build, reminders on and a pinned client.
    fn room() -> Room {
        let mut db = memory();
        customers(&mut db, &["c01", "c02"]);
        let now = 1_796_500_000;
        backed_up(&db, now - 3 * HOUR);
        synced::notice(&db, "type_merged", "plan_type", "pt-1", now - DAY);
        synced::unknown(&db, "customer", "c01");
        synced::pending(&db, "customer", "c02");
        let prefs = json!({ "tasks": true, "task_lead": 15, "events": false, "event_lead": 60, "daily": false, "daily_time": "09:00" });
        settings::set(&db, "reminders", &prefs.to_string()).unwrap();
        settings::set(&db, "passphrase_confirmed", &(now - 2 * DAY).to_string()).unwrap();
        let pins = json!([{ "kind": "customer", "id": "c01", "name": "Invented c01", "at": now }]);
        crate::records::commands::testing::draft(&db, "pins:v1", &pins.to_string());
        crate::records::commands::testing::draft(
            &db,
            "views:customers",
            &json!([{ "label": "Invented view", "state": {} }]).to_string(),
        );
        let room = Room::new(db);
        *room.device.lock().unwrap() = Fake {
            files: Files {
                usage: Some(Usage {
                    records: 5_000_000,
                    documents: 0,
                    replaced: 2_000_000,
                    other: 0,
                    free: 90_000_000_000,
                }),
                snapshots: vec![Kept {
                    id: "1".into(),
                    at: now - DAY,
                    until: now + 6 * DAY,
                    size: 5_000_000,
                }],
                replaced: vec![Kept {
                    id: "r1".into(),
                    at: now - 2 * DAY,
                    until: now + 5 * DAY,
                    size: 2_000_000,
                }],
            },
            reminders: Some("allowed"),
            ..Fake::default()
        };
        room
    }

    /// Each tool result the model got in the turn's last request.
    fn results(t: &Scripted) -> Vec<Value> {
        let bodies = t.chats();
        let last = bodies.last().unwrap();
        last["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
            .collect()
    }

    /// Nothing about either client or the backup's totals is in any request.
    fn clean(t: &Scripted) {
        for body in t.chats() {
            let text = body.to_string();
            for canary in ["Invented", "4321", "8765", "nura-backup", "Invented view"] {
                assert!(!text.contains(canary), "{canary} in {text}");
            }
        }
    }

    #[test]
    fn coverage_rows_101_183_to_198_and_214_to_217_answer_with_the_fake_model() {
        let room = room();
        let rows: Vec<(&str, Vec<Play>)> = vec![
            (
                "101",
                vec![
                    calls("app_status", json!({ "topic": "setup" })),
                    calls("app_status", json!({ "topic": "reminders" })),
                    says("Setup is done."),
                ],
            ),
            (
                "183",
                vec![
                    calls("app_status", json!({ "topic": "backup" })),
                    says("Your last good backup was ⟦app.backup.last_verified⟧."),
                ],
            ),
            (
                "185",
                vec![
                    calls("find", json!({ "kind": "backup" })),
                    calls(
                        "rows",
                        json!({ "set": "{{s}}", "fields": ["kind", "at", "size_mb", "checked"], "limit": 10 }),
                    ),
                    says("Here they are."),
                ],
            ),
            (
                "186",
                vec![
                    calls("find", json!({ "kind": "backup", "where": [{ "damaged_documents": true }] })),
                    says("None."),
                ],
            ),
            (
                "187",
                vec![
                    calls("app_status", json!({ "topic": "snapshots" })),
                    calls("find", json!({ "kind": "snapshot" })),
                    calls("rows", json!({ "set": "{{s}}", "fields": ["at", "delete_after"], "limit": 5 })),
                    says("One restore point."),
                ],
            ),
            (
                "188",
                vec![
                    calls("find", json!({ "kind": "replaced" })),
                    calls("rows", json!({ "set": "{{s}}", "fields": ["at", "size_mb"], "limit": 5 })),
                    says("One replaced copy."),
                ],
            ),
            (
                "189",
                vec![calls("app_status", json!({ "topic": "storage" })), says("⟦app.storage.free⟧ free.")],
            ),
            ("190", vec![calls("app_status", json!({ "topic": "sync" })), says("Sync is off here.")]),
            (
                "191",
                vec![
                    calls("app_status", json!({ "topic": "sync" })),
                    calls("find", json!({ "kind": "sync_issue" })),
                    calls("show", json!({ "target": "page:settings:sync" })),
                    says("⟦app.sync.pending⟧ changes wait to go."),
                ],
            ),
            ("192", vec![calls("app_status", json!({ "topic": "sync" })), says("No clock is ahead.")]),
            ("193", vec![calls("app_status", json!({ "topic": "devices" })), says("One device.")]),
            (
                "194",
                vec![
                    calls("app_status", json!({ "topic": "security" })),
                    says("The recovery record is off."),
                ],
            ),
            (
                "197",
                vec![
                    calls("app_status", json!({ "topic": "security" })),
                    says("Next prompt: ⟦app.passphrase.due_on⟧."),
                ],
            ),
            (
                "198",
                vec![
                    calls("app_status", json!({ "topic": "appearance" })),
                    calls("app_status", json!({ "topic": "reminders" })),
                    says("Done."),
                ],
            ),
            (
                "214",
                vec![
                    calls("app_status", json!({ "topic": "nura" })),
                    calls("find", json!({ "kind": "egress", "where": [{ "when": "yesterday" }] })),
                    calls(
                        "rows",
                        json!({ "set": "{{s}}", "fields": ["status", "bytes_kb", "cost_cents"], "limit": 20 }),
                    ),
                    says("Here is the spend."),
                ],
            ),
            (
                "215",
                vec![
                    calls("find", json!({ "kind": "recent", "where": [{ "which": "pins" }] })),
                    calls("show", json!({ "target": "{{s}}" })),
                    calls("find", json!({ "kind": "saved_view" })),
                    calls("show", json!({ "target": "{{s}}" })),
                    says("Your pins and views are on screen."),
                ],
            ),
            (
                "216",
                vec![
                    calls("app_status", json!({ "topic": "sync" })),
                    calls("app_status", json!({ "topic": "storage" })),
                    says("One replaced copy is kept."),
                ],
            ),
            (
                "217",
                vec![
                    calls("app_status", json!({ "topic": "sync" })),
                    says("⟦app.sync.unknown⟧ records came from a newer version."),
                ],
            ),
        ];
        let mut first = true;
        for (row, mut plays) in rows {
            if first {
                plays.splice(0..0, [play("zdr"), play("models")]);
                first = false;
            }
            let t: Arc<Scripted> = Scripted::new(plays);
            let (talk, end) = room.ask(&t, None, "A question about the app.");
            assert_eq!(end, End::Answered, "row {row}");
            clean(&t);
            for result in results(&t) {
                assert_ne!(result["status"], "error", "row {row}: {result}");
            }
            let db = room.db.lock().unwrap();
            let device = room.device.lock().unwrap().clone();
            match row {
                "217" => {
                    let sync = results(&t).into_iter().find(|r| r["data"]["topic"] == "sync").unwrap();
                    assert_eq!(sync["data"]["has_unknown"], true);
                    let shown = render_token::app_token(&db, &talk, "app.sync.unknown", &device).unwrap();
                    assert_eq!(shown, render_token::Rendered::Value { text: "1".into(), source: None });
                }
                "191" => {
                    let sync = results(&t).into_iter().find(|r| r["data"]["topic"] == "sync").unwrap();
                    assert_eq!(sync["data"]["has_stuck"], true);
                    let shown = render_token::app_token(&db, &talk, "app.sync.pending", &device).unwrap();
                    assert_eq!(shown, render_token::Rendered::Value { text: "1".into(), source: None });
                }
                "197" => {
                    let shown =
                        render_token::app_token(&db, &talk, "app.passphrase.due_on", &device).unwrap();
                    assert!(
                        matches!(shown, render_token::Rendered::Value { ref text, .. } if text.contains("2027")),
                        "{shown:?}"
                    );
                }
                "189" => {
                    let shown = render_token::app_token(&db, &talk, "app.storage.free", &device).unwrap();
                    assert_eq!(shown, render_token::Rendered::Value { text: "90.0 GB".into(), source: None });
                }
                "101" => {
                    let setup = results(&t).into_iter().find(|r| r["data"]["topic"] == "setup").unwrap();
                    assert_eq!(setup["data"]["customers_added"], true);
                    assert_eq!(setup["data"]["reminders"], "done");
                }
                "185" | "187" | "188" | "214" => {
                    let rows = results(&t).into_iter().find(|r| r["data"]["rows"].is_array()).unwrap();
                    if row != "214" {
                        assert_eq!(rows["data"]["rows"].as_array().unwrap().len(), 1, "row {row}");
                    }
                }
                "215" => {
                    let found: Vec<Value> =
                        results(&t).into_iter().filter(|r| r["data"]["set"].is_string()).collect();
                    assert_eq!(found[0]["data"]["count"], "withheld");
                    assert_eq!(found[1]["data"]["count"], 1);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn a_turn_reads_the_disk_and_asks_the_system_before_it_takes_the_vault() {
        let room = room();
        let log = room.device.lock().unwrap().log.clone();
        let t: Arc<Scripted> = Scripted::new(vec![
            play("zdr"),
            play("models"),
            calls("app_status", json!({ "topic": "reminders" })),
            calls("app_status", json!({ "topic": "storage" })),
            calls("find", json!({ "kind": "snapshot" })),
            calls("app_status", json!({ "topic": "appearance" })),
            says("Done."),
        ]);
        log.lock().unwrap().clear();
        let (_, end) = room.ask(&t, None, "A question about the app.");
        assert_eq!(end, End::Answered);
        let warm = |usage, kept, reminders| format!("warm {:?}", Needs { usage, kept, reminders });
        assert_eq!(
            *log.lock().unwrap(),
            [
                warm(false, false, true),
                "reminders".to_owned(),
                warm(true, true, false),
                "usage".to_owned(),
                "kept".to_owned(),
                warm(false, true, false),
                "kept".to_owned(),
                warm(false, false, false),
            ]
        );
    }
}
