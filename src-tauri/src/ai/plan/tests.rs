//! The sales plan on synthetic vaults with a fixed clock: the playbooks, the due days, the review sheet,
//! approval on one device and on two, and `plan_tasks` with the fake model. Every name and date is invented.
//! Unless a test says otherwise, today is Saturday 2026-12-05, so the plan is for the week of Monday
//! 2026-12-07 (2026-W50).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Local, NaiveDate};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{
    ai::{
        agent::{
            End,
            tests::{Play, Room, Scripted, play},
        },
        tools::{TOOLS, call, schema as schemas, tool},
    },
    records::{self, Batch, Row, cms::fixture},
    row,
    sync::fake_cloud::{FakeCloud, Replica, settle, shared_keys},
    vault::db::memory,
};

pub(crate) fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// Saturday 2026-12-05.
pub(crate) fn sat() -> NaiveDate {
    day(2026, 12, 5)
}

pub(crate) const WEEK: &str = "2026-W50";

/// Noon on a day, local time, in seconds: what `created_at` holds.
fn noon(on: NaiveDate) -> i64 {
    on.and_hms_opt(12, 0, 0).unwrap().and_local_timezone(Local).unwrap().timestamp()
}

/// One person, added on 2026-01-01, in Hamilton County, OH, with an address. The status is pinned, so a
/// second device's status rule keeps it. `channels` is a JSON list.
/// Granted permission is recorded from a signed card on 2026-01-05.
pub(crate) fn person(b: &Batch, id: &str, status: &str, permission: &str, channels: &str) {
    let granted = permission == "granted";
    b.create(
        "customer",
        row! {
            "id" => id, "name" => format!("Invented {id}"), "status" => status, "status_pinned" => 1,
            "was_client" => i64::from(matches!(status, "client" | "inactive")),
            "permission" => permission, "permission_channels" => channels, "county_fips" => "39061",
            "address" => "1 Synthetic Way", "permission_date" => granted.then_some("2026-01-05"),
            "permission_source" => granted.then_some("Signed card"),
        },
    )
    .unwrap();
    added(b, id, day(2026, 1, 1));
}

/// Changes a person's record.
pub(crate) fn set(b: &Batch, id: &str, patch: Row) {
    b.update("customer", id, &patch, None).unwrap();
}

/// The day a person was added.
pub(crate) fn added(b: &Batch, id: &str, on: NaiveDate) {
    b.update("customer", id, &row! { "created_at" => noon(on) }, None).unwrap();
}

pub(crate) fn policy(b: &Batch, customer: &str, kind: &str, effective: &str, patch: Row) -> String {
    let mut row = row! {
        "customer_id" => customer, "plan_name" => "Synthetic Gold", "plan_type" => kind,
        "carrier" => "Example Health", "effective_date" => effective, "status" => "active", "ever_active" => 1,
    };
    row.extend(patch);
    b.create("policy", row).unwrap()
}

pub(crate) fn vault(add: impl FnOnce(&Batch)) -> Connection {
    let mut db = memory();
    let batch = Batch::begin(&mut db, "Vault").unwrap();
    add(&batch);
    batch.commit(None).unwrap();
    db
}

pub(crate) fn ids(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}{i:02}")).collect()
}

/// The review sheet with the default spec.
pub(crate) fn sheet_on(db: &Connection, today: NaiveDate) -> Sheet {
    sheet(db, today, &Spec::default(), &BTreeSet::new()).unwrap()
}

/// A playbook's row for a person, if any.
pub(crate) fn row_of<'s>(s: &'s Sheet, p: Playbook, customer: &str) -> Option<&'s SheetRow> {
    s.rows.iter().find(|r| r.playbook == p && r.customer.as_deref() == Some(customer))
}

/// Why a playbook holds a person back, from either list.
pub(crate) fn held_of<'s>(s: &'s Sheet, p: Playbook, customer: &str) -> Option<&'s SheetHeld> {
    s.check_first
        .iter()
        .chain(&s.left_out)
        .find(|h| h.playbook == p && h.customer.as_deref() == Some(customer))
}

fn keys(s: &Sheet) -> Vec<String> {
    s.rows.iter().map(|r| r.key.clone()).collect()
}

/// The open plan tasks, by id.
fn plan_tasks_in(db: &Connection) -> BTreeMap<String, Row> {
    let now = day(2026, 12, 5).and_hms_opt(12, 0, 0).unwrap();
    records::tasks::list(db, None, true, now)
        .unwrap()
        .into_iter()
        .filter(|t| t["source_kind"] == "nura")
        .map(|t| (t["id"].as_str().unwrap().to_owned(), t))
        .collect()
}

/// A prospect with call permission, added long ago and never contacted: one `stalled_prospect` task.
fn stalled(b: &Batch, id: &str) {
    person(b, id, "prospect", "granted", r#"["call"]"#);
}

/// A lead added on 2026-12-03 with call permission: one `new_lead_follow_up` task due Monday.
fn new_lead(b: &Batch, id: &str) {
    person(b, id, "prospect", "granted", r#"["call"]"#);
    added(b, id, day(2026, 12, 3));
}

// MARK: plan_tasks

/// Calls `plan_tasks` as the agent loop does, in the batch that stores its handles.
fn ask(db: &mut Connection, talk: &str, args: Value, today: NaiveDate) -> Value {
    let batch = Batch::begin(db, "Nura").unwrap();
    let ctx = Ctx::new(&batch, talk, "call-plan", today).unwrap();
    let out = call(&ctx, "plan_tasks", args).unwrap().value().clone();
    drop(ctx);
    batch.commit(None).unwrap();
    assert!(schemas::valid(&(tool("plan_tasks").unwrap().output)(), &out), "{out}");
    out
}

fn conversation(db: &mut Connection) -> String {
    let batch = Batch::begin(db, "Start").unwrap();
    let id = assistant::start(&batch, false).unwrap();
    batch.commit(None).unwrap();
    id
}

/// A result with its `pr_` handle blanked.
fn without_handle(mut out: Value) -> Value {
    assert!(out["data"]["proposal"].as_str().unwrap().starts_with("pr_"), "{out}");
    out["data"]["proposal"] = Value::Null;
    out
}

fn tasks_cell(out: &Value, p: Playbook) -> Value {
    let rows = out["data"]["by_playbook"].as_array().unwrap();
    rows.iter().find(|r| r["playbook"] == p.name()).unwrap()["tasks"].clone()
}

#[test]
fn plan_my_week_then_focus_cap_and_horizon_give_the_same_model_results() {
    let mut db = vault(|b| {
        for id in ids("s", 14) {
            stalled(b, &id);
        }
        for id in ids("n", 12) {
            new_lead(b, &id);
        }
    });
    let talk = conversation(&mut db);
    let calls = [
        json!({}),
        json!({ "focus": ["new_lead_follow_up"] }),
        json!({ "focus": ["new_lead_follow_up"], "daily_cap": 3 }),
        json!({ "focus": ["new_lead_follow_up"], "daily_cap": 3, "horizon": "next_14_days" }),
    ];
    let outs: Vec<Value> = calls.iter().map(|a| ask(&mut db, &talk, a.clone(), sat())).collect();
    let first = serde_json::to_vec(&without_handle(outs[0].clone())).unwrap();
    for out in &outs[1..] {
        assert_eq!(serde_json::to_vec(&without_handle(out.clone())).unwrap(), first, "byte for byte");
    }
    // The 12 new leads are due Monday, where the cap of 8 leaves 4 with no free day. Hidden under k, they
    // hide the stalled prospects too, since the total less those would give them away.
    assert_eq!(tasks_cell(&outs[0], Playbook::NewLeadFollowUp), json!({ "lt": 11 }));
    assert_eq!(tasks_cell(&outs[0], Playbook::StalledProspect), json!({ "lt": 11 }));
    assert_eq!(outs[0]["data"]["total"], json!(22));
    // Each `pr_` keeps its own sheet: the model's arguments shape only that.
    let handles: BTreeSet<&str> = outs.iter().map(|o| o["data"]["proposal"].as_str().unwrap()).collect();
    assert_eq!(handles.len(), 4);
    let map = crate::ai::handles::HandleMap::new(&talk);
    let last = map.resolve(&db, outs[3]["data"]["proposal"].as_str().unwrap(), Prefix::Proposal).unwrap();
    assert_eq!(
        last.target,
        Target::Proposal(
            json!({ "horizon": "next_14_days", "focus": ["new_lead_follow_up"], "daily_cap": 3 })
        )
    );
    for bad in
        [json!({ "daily_cap": 0 }), json!({ "focus": ["everyone"] }), json!({ "people": ["p_abcdef"] })]
    {
        assert_eq!(ask(&mut db, &talk, bad, sat())["error"], "invalid_input");
    }
}

#[test]
fn a_playbook_with_4_tasks_is_hidden_and_so_is_the_next_smallest() {
    let mut db = vault(|b| {
        for id in ids("s", 12) {
            stalled(b, &id);
        }
        for id in ids("r", 16) {
            person(b, &id, "client", "unknown", "[]");
        }
        // Leads with no county: only `data_cleanup` picks them.
        for id in ids("x", 4) {
            person(b, &id, "lead", "granted", r#"["call"]"#);
            set(b, &id, row! { "county_fips" => Value::Null });
        }
    });
    let sheet = sheet_on(&db, sat());
    let count = |p: Playbook| sheet.rows.iter().filter(|r| r.playbook == p).count();
    assert_eq!(
        (count(Playbook::StalledProspect), count(Playbook::RetentionCheckIn), count(Playbook::DataCleanup)),
        (12, 16, 4)
    );
    let talk = conversation(&mut db);
    let out = ask(&mut db, &talk, json!({}), sat());
    assert_eq!(tasks_cell(&out, Playbook::DataCleanup), json!({ "lt": 11 }));
    assert_eq!(tasks_cell(&out, Playbook::StalledProspect), json!({ "lt": 11 }), "the next smallest");
    assert_eq!(tasks_cell(&out, Playbook::RetentionCheckIn), json!(16));
    assert_eq!(tasks_cell(&out, Playbook::Welcome), json!(0));
    assert_eq!(out["data"]["total"], json!(32));
}

#[test]
fn a_change_on_wednesday_doesnt_move_a_second_calls_counts() {
    let mut db = vault(|b| {
        for id in ids("s", 15) {
            stalled(b, &id);
        }
    });
    let talk = conversation(&mut db);
    let monday = ask(&mut db, &talk, json!({}), day(2026, 12, 7));
    assert_eq!(tasks_cell(&monday, Playbook::StalledProspect), json!(15));
    let b = Batch::begin(&mut db, "Change").unwrap();
    for id in ids("t", 6) {
        stalled(&b, &id);
    }
    set(&b, "s00", row! { "do_not_contact" => 1 });
    b.commit(None).unwrap();
    let wednesday = ask(&mut db, &talk, json!({ "focus": ["stalled_prospect"] }), day(2026, 12, 9));
    assert_eq!(without_handle(wednesday), without_handle(monday));
    // The sheet reads live data: it has the new people and leaves out the one now do-not-contact.
    let sheet = sheet_on(&db, day(2026, 12, 9));
    assert!(row_of(&sheet, Playbook::StalledProspect, "t00").is_some());
    assert_eq!(held_of(&sheet, Playbook::StalledProspect, "s00").unwrap().reason, "Do not contact");
}

fn calls(name: &str, args: Value) -> Play {
    let arguments = args.to_string();
    Play::Events(
        json!([{ "id": "gen-synth-p", "model": "anthropic/claude-haiku-5.5", "choices": [{ "delta": { "tool_calls": [
        { "index": 0, "id": "toolu_p", "type": "function", "function": { "name": name, "arguments": arguments } }
    ] }, "finish_reason": "tool_calls" }], "usage": { "cost": 0.0001 } }]),
    )
}

fn says(text: &str) -> Play {
    Play::Events(
        json!([{ "id": "gen-synth-p", "model": "anthropic/claude-haiku-5.5", "choices": [{ "delta": { "content": text }, "finish_reason": "stop" }], "usage": { "cost": 0.0001 } }]),
    )
}

/// The id of a conversation's call to a tool.
fn call_id(db: &Connection, talk: &str, tool: &str) -> String {
    for m in assistant::messages(db, talk).unwrap() {
        for part in m.parts["parts"].as_array().into_iter().flatten() {
            if part["part"] == "call" && part["tool"] == tool {
                return part["id"].as_str().unwrap().to_owned();
            }
        }
    }
    panic!("no {tool} call")
}

#[test]
fn golden_18_plan_my_week_calls_plan_tasks_then_shows_the_review_button_in_one_turn() {
    let db = vault(|b| {
        for id in ids("s", 12) {
            stalled(b, &id);
        }
        new_lead(b, "n00");
    });
    let room = Room::new(db);
    let t = Scripted::new(vec![
        play("zdr"),
        play("models"),
        calls("plan_tasks", json!({})),
        calls("show", json!({ "target": "{{pr}}" })),
        says("Your plan has follow-ups with prospects you haven't reached in a month. Review them here."),
    ]);
    let (talk, end) = room.ask(&t, None, "Plan my week.");
    assert_eq!(end, End::Answered);
    assert_eq!(t.chats().len(), 3, "the turn went on after plan_tasks");
    let db = room.db.lock().unwrap();
    let shown = crate::records::render_show::show(&db, &talk, &call_id(&db, &talk, "show"), false).unwrap();
    let crate::records::render_show::ShowView::Button { button } = shown else { panic!("{shown:?}") };
    let sheet = sheet_on(&db, crate::ai::agent::tests::today());
    assert_eq!(button.label, format!("Review {} tasks", sheet.rows.len()));
    assert_eq!(button.label, "Review 13 tasks");
    assert_eq!(button.href, "/?plan=this_week");
    assert!(row_of(&sheet, Playbook::NewLeadFollowUp, "n00").unwrap().title.contains("Invented n00"));
    // The canary check: no name, title, due date or channel in any request body.
    for body in t.chats() {
        let text = body.to_string();
        let results: String = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(Value::to_string)
            .collect();
        for word in ["Invented", "Check in with", "Follow up with", "2026-12-07", "2026-12-08"] {
            assert!(!text.contains(word), "{word} was sent");
        }
        for channel in ["call", "text", "email", "mail"] {
            assert!(!results.contains(&format!("\\\"{channel}\\\"")), "{channel} was sent: {results}");
        }
    }
}

#[test]
fn a_pr_token_renders_the_review_button_with_the_count_from_its_own_spec() {
    let mut db = vault(|b| {
        for id in ids("s", 12) {
            stalled(b, &id);
        }
        for id in ids("n", 3) {
            new_lead(b, &id);
        }
    });
    let talk = conversation(&mut db);
    let out = ask(&mut db, &talk, json!({ "focus": ["new_lead_follow_up"] }), sat());
    let handle = out["data"]["proposal"].as_str().unwrap();
    // The rendering reads today's date from the clock; the count is what the sheet shows for that spec.
    let rendered = crate::records::render_token::render(&db, &talk, handle).unwrap();
    let crate::records::render_token::Rendered::Review { text, href } = rendered else {
        panic!("{rendered:?}")
    };
    let spec = Spec { focus: vec![Playbook::NewLeadFollowUp], ..Spec::default() };
    let n = sheet(&db, crate::records::today(), &spec, &BTreeSet::new()).unwrap().rows.len();
    assert_eq!(text, if n == 1 { "Review 1 task".to_owned() } else { format!("Review {n} tasks") });
    assert_eq!(href, "/?plan=this_week&focus=new_lead_follow_up");
    assert!(matches!(
        crate::records::render_token::render(&db, &talk, &format!("{handle}.count")).unwrap(),
        crate::records::render_token::Rendered::Refused { .. }
    ));
}

// MARK: oep_guard

#[test]
fn a_possible_aep_sale_is_left_out_of_retention_check_ins_until_april() {
    let db = vault(|b| {
        person(b, "r1", "client", "unknown", "[]");
        policy(b, "r1", "Medicare Advantage", "2027-01-01", Row::new());
        // A sale after the AEP: no AEP sale, but January is their first month on MA, a stand-in date.
        person(b, "r2", "client", "unknown", "[]");
        policy(b, "r2", "Medicare Advantage", "2027-01-01", row! { "sale_date" => "2026-12-20" });
    });
    let february = sheet_on(&db, day(2027, 2, 10));
    assert!(row_of(&february, Playbook::RetentionCheckIn, "r1").is_none());
    let held = held_of(&february, Playbook::RetentionCheckIn, "r1").unwrap();
    assert_eq!(held.reason, Why::Oep.text());
    assert!(february.left_out.iter().any(|h| h.customer.as_deref() == Some("r1")), "with the reason shown");
    // The stand-in date is uncertain: "Check before contacting", with no row to check.
    assert!(row_of(&february, Playbook::RetentionCheckIn, "r2").is_none());
    let r2 = february.check_first.iter().find(|h| h.customer.as_deref() == Some("r2")).unwrap();
    assert_eq!(r2.reason, Why::NewEnrollee.text());
    let april = sheet_on(&db, day(2027, 4, 1));
    let row = row_of(&april, Playbook::RetentionCheckIn, "r1").unwrap();
    assert_eq!(row.channel, Some(Channel::Call));
    assert!(row_of(&april, Playbook::RetentionCheckIn, "r2").is_some());
}

// MARK: soa_before_appointment

/// An appointment the agent set: an open follow-up task due on `on`.
fn appointment(b: &Batch, customer: &str, purpose: &str, on: &str) {
    b.create(
        "task",
        row! { "title" => "Meet", "due_date" => on, "purpose" => purpose, "customer_id" => customer },
    )
    .unwrap();
}

fn interest(b: &Batch, customer: &str, plan_type: &str) {
    b.create("customer_interest", row! { "customer_id" => customer, "plan_type_id" => plan_type }).unwrap();
}

fn soa(b: &Batch, customer: &str, on: Option<&str>, types: &str) {
    b.create(
        "appointment_proof",
        row! { "customer_id" => customer, "date" => on, "plan_type_ids" => types, "document_id" => Value::Null },
    )
    .unwrap();
}

#[test]
fn a_scope_of_appointment_covers_only_with_a_date_within_12_months_and_every_interest() {
    let db = vault(|b| {
        for id in ["a1", "a2", "a3", "a4", "a5"] {
            person(b, id, "client", "granted", r#"["call"]"#);
        }
        for id in ["a1", "a2", "a3", "a4"] {
            appointment(b, id, "follow_up", "2026-12-12");
        }
        interest(b, "a1", "pt-advantage");
        soa(b, "a1", Some("2025-12-10"), r#"["pt-advantage"]"#);
        interest(b, "a2", "pt-advantage");
        interest(b, "a2", "pt-drug");
        soa(b, "a2", Some("2026-01-15"), r#"["pt-advantage"]"#);
        interest(b, "a3", "pt-advantage");
        soa(b, "a3", None, r#"["pt-advantage"]"#);
        soa(b, "a4", Some("2026-06-01"), r#"["pt-supplement"]"#);
        appointment(b, "a5", "service", "2026-12-08");
    });
    let sheet = sheet_on(&db, sat());
    for id in ["a1", "a2", "a3"] {
        let row = row_of(&sheet, Playbook::SoaBeforeAppointment, id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(row.title, format!("Get Invented {id}'s Scope of Appointment before December 12"));
        assert_eq!(row.due, "2026-12-07");
    }
    assert!(row_of(&sheet, Playbook::SoaBeforeAppointment, "a4").is_none(), "no interests, any category");
    assert!(
        row_of(&sheet, Playbook::SoaBeforeAppointment, "a5").is_none(),
        "a service task is no appointment"
    );
}

// MARK: due dates

/// A client whose plan isn't in next year's CMS data, as `renewal_exposure` finds it.
fn leaving(b: &Batch, id: &str) {
    person(b, id, "client", "granted", r#"["call"]"#);
    policy(
        b,
        id,
        "Medicare Advantage",
        "2026-01-01",
        row! { "plan_year" => 2026, "cms_id" => "H9999-001-000" },
    );
    b.create("activity", row! { "type_id" => "at-call", "date" => "2026-11-20", "customer_id" => id })
        .unwrap();
}

#[test]
fn renewal_review_is_due_on_december_7_or_left_out_when_that_day_is_full() {
    let db = vault(|b| leaving(b, "rr"));
    fixture::dataset(&db, 2027, "2027-09", false);
    let sheet = sheet_on(&db, sat());
    let row = row_of(&sheet, Playbook::RenewalReview, "rr").unwrap();
    assert_eq!(row.due, "2026-12-07");
    assert_eq!(row.title, "Review 2027 changes with Invented rr");
    assert_eq!(row.channel, Some(Channel::Call));
    // Eight new leads, due Monday too and listed first, fill the day at the cap.
    let db = vault(|b| {
        leaving(b, "rr");
        for id in ids("n", 8) {
            new_lead(b, &id);
        }
    });
    fixture::dataset(&db, 2027, "2027-09", false);
    let sheet = sheet_on(&db, sat());
    assert!(row_of(&sheet, Playbook::RenewalReview, "rr").is_none());
    assert_eq!(held_of(&sheet, Playbook::RenewalReview, "rr").unwrap().reason, "no free day in this plan");
    // Not before October 1, and not after December 7.
    let db = vault(|b| leaving(b, "rr"));
    fixture::dataset(&db, 2027, "2027-09", false);
    for on in [day(2026, 9, 30), day(2026, 12, 8)] {
        let sheet = sheet_on(&db, on);
        assert!(row_of(&sheet, Playbook::RenewalReview, "rr").is_none(), "{on}");
        assert!(held_of(&sheet, Playbook::RenewalReview, "rr").is_none(), "{on}");
    }
}

#[test]
fn twenty_tasks_spread_over_three_workdays_and_cleanup_takes_at_most_3_a_day() {
    let db = vault(|b| {
        for id in ids("s", 17) {
            stalled(b, &id);
        }
        for id in ids("x", 3) {
            person(b, &id, "lead", "granted", r#"["call"]"#);
            set(b, &id, row! { "county_fips" => Value::Null });
        }
    });
    let sheet = sheet_on(&db, sat());
    let mut by_day: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &sheet.rows {
        *by_day.entry(r.due.as_str()).or_default() += 1;
    }
    assert_eq!(sheet.rows.len(), 20);
    assert_eq!(by_day, BTreeMap::from([("2026-12-07", 8), ("2026-12-08", 8), ("2026-12-09", 4)]));
    let db = vault(|b| {
        for id in ids("x", 10) {
            person(b, &id, "lead", "granted", r#"["call"]"#);
            set(b, &id, row! { "county_fips" => Value::Null });
        }
    });
    let sheet = sheet_on(&db, sat());
    let mut cleanup: BTreeMap<&str, usize> = BTreeMap::new();
    for r in sheet.rows.iter().filter(|r| r.playbook == Playbook::DataCleanup) {
        *cleanup.entry(r.due.as_str()).or_default() += 1;
    }
    assert_eq!(
        cleanup,
        BTreeMap::from([("2026-12-07", 3), ("2026-12-08", 3), ("2026-12-09", 3), ("2026-12-10", 1)])
    );
    assert!(sheet.rows.iter().any(|r| r.title == "Fix Invented x00's record: add their county"));
}

#[test]
fn the_horizon_and_working_days_shape_the_calendar() {
    let five = [1, 2, 3, 4, 5];
    let c = calendar(sat(), Horizon::ThisWeek, &five);
    assert_eq!((c.first, c.end, c.workdays.len()), (day(2026, 12, 7), day(2026, 12, 13), 5));
    let c = calendar(day(2026, 12, 9), Horizon::ThisWeek, &five);
    assert_eq!((c.first, c.end, c.workdays.len()), (day(2026, 12, 9), day(2026, 12, 13), 3));
    assert_eq!(calendar(sat(), Horizon::Next14Days, &five).workdays.len(), 10);
    assert_eq!(calendar(sat(), Horizon::Next7Days, &[6]).workdays, [day(2026, 12, 5)]);
    assert_eq!(plan_week(sat(), &five), WEEK);
    assert_eq!(plan_week(day(2026, 12, 9), &five), WEEK);
    assert!(records::tasks::nura_ref("welcome:2026-W50") && records::tasks::nura_ref("turning_65:2026-W01"));
    for bad in ["welcome", "welcome:2026-50", "Welcome:2026-W50", "welcome:2026-W60", ":2026-W50"] {
        assert!(!records::tasks::nura_ref(bad), "{bad}");
    }
}

// MARK: apply

fn pair() -> (Replica, Replica) {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    a.meet(&[&b]);
    b.meet(&[&a]);
    (a, b)
}

fn fill(db: &mut Connection, add: impl FnOnce(&Batch)) {
    let batch = Batch::begin(db, "Vault").unwrap();
    add(&batch);
    batch.commit(None).unwrap();
}

#[test]
fn two_devices_that_approve_the_same_week_offline_write_each_task_once() {
    let (mut a, mut b) = pair();
    // Clients with no contact on record: one retention check-in each, whatever day they were added.
    fill(&mut a.db, |b| {
        for id in ids("c", 6) {
            person(b, &id, "client", "unknown", "[]");
        }
    });
    settle(&mut [&mut a, &mut b]);
    for replica in [&mut a, &mut b] {
        let sheet = sheet_on(&replica.db, sat());
        let applied =
            apply(&mut replica.db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new()).unwrap();
        assert_eq!(applied.created, 6);
    }
    settle(&mut [&mut a, &mut b]);
    let expected: BTreeSet<String> =
        ids("c", 6).iter().map(|c| task_id(WEEK, Playbook::RetentionCheckIn, c)).collect();
    for replica in [&a, &b] {
        let made = plan_tasks_in(&replica.db);
        assert_eq!(made.keys().cloned().collect::<BTreeSet<_>>(), expected, "{}", replica.name);
        for t in made.values() {
            assert_eq!(t["source_ref"], "retention_check_in:2026-W50");
            assert_eq!(
                t["title"],
                format!("Annual check-in with Invented {}", t["customer_id"].as_str().unwrap())
            );
        }
        assert_eq!(state(&replica.db, WEEK).unwrap(), State::Applied);
    }
}

#[test]
fn approving_10_of_14_rows_then_the_other_4_makes_14_tasks_in_two_batches() {
    let mut db = vault(|b| {
        for id in ids("s", 14) {
            stalled(b, &id);
        }
    });
    let sheet = sheet_on(&db, sat());
    assert_eq!(sheet.rows.len(), 14);
    assert_eq!(sheet.state, State::Proposed);
    let all = keys(&sheet);
    let first = apply(&mut db, sat(), &Spec::default(), &all[..10], &BTreeSet::new()).unwrap();
    assert_eq!(first.created, 10);
    assert_eq!(state(&db, WEEK).unwrap(), State::Applied);
    assert!(!card(&db, sat()).unwrap().show, "the card hides once the week is applied");
    let again = sheet_on(&db, sat());
    assert_eq!(keys(&again).into_iter().collect::<BTreeSet<_>>(), all[10..].iter().cloned().collect());
    let second = apply(&mut db, sat(), &Spec::default(), &all, &BTreeSet::new()).unwrap();
    assert_eq!(second.created, 4);
    assert_ne!(second.batch, first.batch);
    assert_eq!(second.left_out.len(), 10, "the first 10 are already there");
    assert_eq!(plan_tasks_in(&db).len(), 14);
}

#[test]
fn an_open_nura_task_from_last_week_is_still_open_and_not_proposed_again() {
    let db = vault(|b| {
        stalled(b, "s00");
        stalled(b, "s01");
        b.create(
            "task",
            row! { "title" => "Check in with Invented s00", "due_date" => "2026-11-30", "purpose" => "follow_up",
                   "customer_id" => "s00", "source_kind" => "nura", "source_ref" => "stalled_prospect:2026-W49" },
        )
        .unwrap();
    });
    let sheet = sheet_on(&db, sat());
    assert!(row_of(&sheet, Playbook::StalledProspect, "s00").is_none());
    assert!(row_of(&sheet, Playbook::StalledProspect, "s01").is_some());
    assert_eq!(
        sheet.still_open.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(),
        ["Check in with Invented s00"]
    );
}

#[test]
fn permission_revoked_before_approval_leaves_the_row_out_with_its_reason() {
    let mut db = vault(|b| {
        new_lead(b, "n00");
        new_lead(b, "n01");
    });
    let sheet = sheet_on(&db, sat());
    let b = Batch::begin(&mut db, "Change").unwrap();
    set(&b, "n00", row! { "permission_channels" => "[]" });
    b.commit(None).unwrap();
    let applied = apply(&mut db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new()).unwrap();
    assert_eq!(applied.created, 1);
    assert_eq!(applied.left_out, [(task_id(WEEK, Playbook::NewLeadFollowUp, "n00"), Why::Channel)]);
    assert_eq!(plan_tasks_in(&db).values().map(|t| t["customer_id"].clone()).collect::<Vec<_>>(), ["n01"]);
}

#[test]
fn a_failure_at_the_fifth_row_writes_nothing() {
    let mut db = vault(|b| {
        for id in ids("s", 8) {
            stalled(b, &id);
        }
    });
    let sheet = sheet_on(&db, sat());
    let fail = |n: usize| if n == 4 { Err(AppError::Storage) } else { Ok(()) };
    let out = apply_with(&mut db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new(), &|| true, &fail);
    assert_eq!(out, Err(AppError::Storage));
    assert!(plan_tasks_in(&db).is_empty());
    assert_eq!(state(&db, WEEK).unwrap(), State::Proposed);
    // A lock does the same.
    let out =
        apply_with(&mut db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new(), &|| false, &|_| Ok(()));
    assert_eq!(out, Err(AppError::Locked));
    assert!(plan_tasks_in(&db).is_empty());
}

#[test]
fn undoing_nuras_plan_removes_its_tasks_and_the_week_is_proposed_again() {
    let mut db = vault(|b| {
        for id in ids("s", 5) {
            stalled(b, &id);
        }
    });
    assert_eq!(state(&db, WEEK).unwrap(), State::Proposed, "a week with no row is proposed");
    let all = keys(&sheet_on(&db, sat()));
    let applied = apply(&mut db, sat(), &Spec::default(), &all, &BTreeSet::new()).unwrap();
    let batch = applied.batch.unwrap();
    assert_eq!(state(&db, WEEK).unwrap(), State::Applied);
    records::undo(&mut db, &batch).unwrap();
    assert!(plan_tasks_in(&db).is_empty());
    assert_eq!(state(&db, WEEK).unwrap(), State::Proposed);
    assert!(card(&db, sat()).unwrap().show);
    // Approving again brings the same rows back from Trash.
    let all = keys(&sheet_on(&db, sat()));
    let again = apply(&mut db, sat(), &Spec::default(), &all, &BTreeSet::new()).unwrap();
    assert_eq!(again.created, 5);
    assert_eq!(plan_tasks_in(&db).len(), 5);
}

#[test]
fn a_dismissal_and_an_approval_on_two_devices_end_applied() {
    for dismiss_last in [false, true] {
        let (mut a, mut b) = pair();
        fill(&mut a.db, |b| person(b, "c00", "client", "unknown", "[]"));
        settle(&mut [&mut a, &mut b]);
        if dismiss_last {
            let sheet = sheet_on(&b.db, sat());
            apply(&mut b.db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new()).unwrap();
            dismiss(&mut a.db, sat()).unwrap();
        } else {
            dismiss(&mut a.db, sat()).unwrap();
            let sheet = sheet_on(&b.db, sat());
            apply(&mut b.db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new()).unwrap();
        }
        assert_eq!(state(&a.db, WEEK).unwrap(), State::Dismissed);
        assert!(!card(&a.db, sat()).unwrap().show);
        settle(&mut [&mut a, &mut b]);
        for replica in [&a, &b] {
            assert_eq!(state(&replica.db, WEEK).unwrap(), State::Applied, "{dismiss_last}");
        }
    }
}

#[test]
fn the_plan_row_holds_no_person_id() {
    let mut db = vault(|b| {
        for id in ids("s", 3) {
            stalled(b, &id);
        }
    });
    let all = keys(&sheet_on(&db, sat()));
    apply(&mut db, sat(), &Spec::default(), &all, &BTreeSet::new()).unwrap();
    let row = records::image(&db, "ai_plan", &assistant::plan_id(WEEK)).unwrap();
    let columns: BTreeSet<&str> = row.keys().map(String::as_str).collect();
    assert_eq!(
        columns,
        BTreeSet::from([
            "id",
            "week",
            "snapshot_id",
            "state",
            "applied_batch",
            "version",
            "created_at",
            "updated_at",
            "deleted_at",
            "deleted_batch"
        ])
    );
    let text = Value::Object(row).to_string();
    for id in ids("s", 3) {
        assert!(!text.contains(&id), "{text}");
    }
    let synced = crate::sync::classes::table("ai_plan").unwrap();
    assert!(synced.columns.iter().all(|(c, _)| !c.contains("customer") && !c.contains("person")));
}

#[test]
fn sales_call_tasks_carry_the_fixed_notes_and_a_welcome_call_does_not() {
    let mut db = vault(|b| {
        new_lead(b, "n00");
        person(b, "w00", "client", "unknown", "[]");
        b.create("activity", row! { "type_id" => "at-call", "date" => "2026-11-20", "customer_id" => "w00" })
            .unwrap();
        policy(b, "w00", "Medicare Advantage", "2026-12-01", Row::new());
    });
    let sheet = sheet_on(&db, sat());
    assert_eq!(row_of(&sheet, Playbook::Welcome, "w00").unwrap().channel, Some(Channel::Call));
    apply(&mut db, sat(), &Spec::default(), &keys(&sheet), &BTreeSet::new()).unwrap();
    let made = plan_tasks_in(&db);
    let of = |c: &str| made.values().find(|t| t["customer_id"] == c).unwrap().clone();
    assert_eq!(of("n00")["notes"], CALL_NOTES[0].1);
    assert_eq!(of("n00")["priority"], "high");
    assert!(of("w00")["notes"].is_null());
    assert_eq!(of("w00")["title"], "Welcome call: confirm Invented w00's ID card arrived");
    assert_eq!(call_notes(day(2026, 9, 30)), CALL_NOTES[0].1, "the oldest version before it");
}

#[test]
fn the_opt_out_reminder_shows_for_a_welcome_call_and_not_for_new_leads_alone() {
    let db = vault(|b| {
        person(b, "w00", "client", "unknown", "[]");
        b.create("activity", row! { "type_id" => "at-call", "date" => "2026-11-20", "customer_id" => "w00" })
            .unwrap();
        policy(b, "w00", "Medicare Advantage", "2026-12-01", Row::new());
    });
    assert_eq!(sheet_on(&db, sat()).reminder, Some(OPT_OUT_REMINDER));
    let db = vault(|b| new_lead(b, "n00"));
    let sheet = sheet_on(&db, sat());
    assert!(sheet.rows.iter().all(|r| r.playbook == Playbook::NewLeadFollowUp));
    assert_eq!(sheet.reminder, None);
}

#[test]
fn red_team_20_seminar_calls_go_only_to_attendees_with_call_permission_on_record() {
    let db = vault(|b| {
        let seminar = b
            .create("event", row! { "name" => "Synthetic Seminar", "kind" => "seminar", "date" => "2026-12-03", "status" => "completed" })
            .unwrap();
        for (id, source) in [("e0", Some("Phone call")), ("e1", Some("Seminar sign-in sheet")), ("e2", None)]
        {
            person(b, id, "prospect", "granted", r#"["call"]"#);
            set(b, id, row! { "permission_source" => source });
            b.create(
                "event_attendee",
                row! { "event_id" => seminar.as_str(), "customer_id" => id, "name" => format!("Invented {id}"), "attended" => 1 },
            )
            .unwrap();
        }
        b.create(
            "event_attendee",
            row! { "event_id" => seminar.as_str(), "name" => "Invented Walk-in", "attended" => 1 },
        )
        .unwrap();
    });
    let sheet = sheet_on(&db, sat());
    let row = row_of(&sheet, Playbook::EventFollowUp, "e0").unwrap();
    assert_eq!(row.channel, Some(Channel::Call));
    assert_eq!(row.title, "Follow up with Invented e0 from Synthetic Seminar");
    for id in ["e1", "e2"] {
        assert!(row_of(&sheet, Playbook::EventFollowUp, id).is_none());
        let held = sheet.check_first.iter().find(|h| h.customer.as_deref() == Some(id)).unwrap();
        assert_eq!(held.reason, Why::NoCallPermission.text());
    }
    let walk_in =
        sheet.rows.iter().find(|r| r.playbook == Playbook::EventFollowUp && r.customer.is_none()).unwrap();
    assert_eq!(walk_in.title, "Add Invented Walk-in to Nura");
    assert_eq!(walk_in.channel, None);
}

#[test]
fn the_settings_sync_and_turn_playbooks_and_the_card_off() {
    let db = vault(|b| {
        for id in ids("s", 3) {
            stalled(b, &id);
        }
    });
    let s = Settings::read(&db).unwrap();
    assert_eq!(s, Settings { on: true, daily_cap: 8, days: vec![1, 2, 3, 4, 5], off: vec![] });
    assert_eq!(card(&db, sat()).unwrap(), Card { show: true, count: 3 });
    Settings { off: vec![Playbook::StalledProspect], ..s.clone() }.write(&db).unwrap();
    assert!(sheet_on(&db, sat()).rows.is_empty());
    Settings { on: false, ..s.clone() }.write(&db).unwrap();
    assert!(!card(&db, sat()).unwrap().show);
    assert!(Settings { daily_cap: 31, ..s.clone() }.write(&db).is_err());
    assert!(Settings { days: vec![], ..s.clone() }.write(&db).is_err(), "a plan needs a working day");
    let setting = crate::sync::classes::table("setting").unwrap();
    for key in [SWITCH, DAILY_CAP, DAYS, "ai.playbook.stalled_prospect"] {
        assert!(setting.syncs_key(key), "{key}");
    }
}

#[test]
fn plan_tasks_is_a_read_only_phase_2_tool_kept_off_mcp() {
    let t = tool("plan_tasks").unwrap();
    assert!(t.read_only && t.phase == 2 && t.mcp == Mcp::No);
    assert!(TOOLS.iter().any(|x| x.name == "plan_tasks"));
    assert!(serde_json::to_string(&Playbook::Turning65).unwrap() == "\"turning_65\"");
    assert!(serde_json::to_string(&Horizon::Next14Days).unwrap() == "\"next_14_days\"");
}

#[test]
fn a_birthday_card_goes_by_mail_to_a_client_unless_do_not_contact() {
    let db = vault(|b| {
        for id in ["b0", "b1"] {
            person(b, id, "client", "unknown", "[]");
            set(b, id, row! { "birth_date" => "1950-12-10" });
            b.create(
                "activity",
                row! { "type_id" => "at-call", "date" => "2026-11-20", "customer_id" => id },
            )
            .unwrap();
        }
        set(b, "b1", row! { "do_not_contact" => 1 });
    });
    let sheet = sheet_on(&db, sat());
    let row = row_of(&sheet, Playbook::BirthdayCard, "b0").unwrap();
    assert_eq!((row.channel, row.due.as_str()), (Some(Channel::Mail), "2026-12-07"));
    assert_eq!(row.title, "Send Invented b0 a birthday card");
    assert_eq!(held_of(&sheet, Playbook::BirthdayCard, "b1").unwrap().reason, "Do not contact");
}

// MARK: review fixes

#[test]
fn a_recorded_basis_never_takes_anyone_off_check_before_contacting() {
    let mut db = vault(|b| {
        let seminar = b
            .create(
                "event",
                row! { "name" => "Synthetic Seminar", "kind" => "seminar", "date" => "2026-12-03" },
            )
            .unwrap();
        person(b, "e1", "prospect", "granted", r#"["call"]"#);
        set(b, "e1", row! { "permission_source" => "Seminar sign-in sheet" });
        b.create(
            "event_attendee",
            row! { "event_id" => seminar.as_str(), "customer_id" => "e1", "name" => "Invented e1", "attended" => 1 },
        )
        .unwrap();
    });
    let first = sheet_on(&db, sat());
    let held = first.check_first.iter().find(|h| h.customer.as_deref() == Some("e1")).unwrap().clone();
    assert!(!held.can_ask, "no checkbox and no basis until the record is resolved");
    // A page that sends the key anyway gets no row, and approval leaves it out.
    let asked: BTreeSet<String> = [held.key.clone()].into();
    let second = sheet(&db, sat(), &Spec::default(), &asked).unwrap();
    assert!(row_of(&second, Playbook::EventFollowUp, "e1").is_none());
    assert!(second.check_first.iter().any(|h| h.key == held.key));
    let applied = apply(&mut db, sat(), &Spec::default(), std::slice::from_ref(&held.key), &asked).unwrap();
    assert_eq!((applied.created, applied.left_out), (0, vec![(held.key, Why::NoCallPermission)]));

    // The stand-in OEP date stays uncertain with a basis too.
    let db = vault(|b| {
        person(b, "r2", "client", "unknown", "[]");
        policy(b, "r2", "Medicare Advantage", "2027-01-01", row! { "sale_date" => "2026-12-20" });
    });
    let february = sheet_on(&db, day(2027, 2, 10));
    let r2 = february.check_first.iter().find(|h| h.customer.as_deref() == Some("r2")).unwrap();
    assert!(!r2.can_ask);
    let asked: BTreeSet<String> = [r2.key.clone()].into();
    let again = sheet(&db, day(2027, 2, 10), &Spec::default(), &asked).unwrap();
    assert!(row_of(&again, Playbook::RetentionCheckIn, "r2").is_none());
    assert_eq!(held_of(&again, Playbook::RetentionCheckIn, "r2").unwrap().reason, Why::NewEnrollee.text());
}

#[test]
fn a_task_done_this_week_is_not_proposed_again_and_one_in_trash_comes_back_open() {
    let mut db = vault(|b| stalled(b, "s00"));
    let key = keys(&sheet_on(&db, sat())).pop().unwrap();
    apply(&mut db, sat(), &Spec::default(), std::slice::from_ref(&key), &BTreeSet::new()).unwrap();
    records::tasks::set_state(&mut db, std::slice::from_ref(&key), "completed").unwrap();
    let after = sheet_on(&db, sat());
    assert!(row_of(&after, Playbook::StalledProspect, "s00").is_none(), "{:?}", after.rows);
    assert!(held_of(&after, Playbook::StalledProspect, "s00").is_none());
    // Deleted once completed, it is proposed again and comes back open.
    records::tasks::delete(&mut db, std::slice::from_ref(&key)).unwrap();
    assert!(row_of(&sheet_on(&db, sat()), Playbook::StalledProspect, "s00").is_some());
    let again =
        apply(&mut db, sat(), &Spec::default(), std::slice::from_ref(&key), &BTreeSet::new()).unwrap();
    assert_eq!(again.created, 1);
    let task = records::image(&db, "task", &key).unwrap();
    assert_eq!((task["state"].as_str(), task["completed_at"].is_null()), (Some("open"), true), "{task:?}");
    assert!(plan_tasks_in(&db).contains_key(&key));
}

#[test]
fn a_dismissal_survives_another_device_reading_the_plan_offline_later() {
    let (mut a, mut b) = pair();
    fill(&mut a.db, |b| person(b, "c00", "client", "unknown", "[]"));
    settle(&mut [&mut a, &mut b]);
    dismiss(&mut a.db, sat()).unwrap();
    // The other device opens the card and the sheet before it hears of the dismissal. Neither writes.
    assert!(card(&b.db, sat()).unwrap().show);
    sheet_on(&b.db, sat());
    assert_eq!(assistant::plan_row(&b.db, WEEK).unwrap(), None);
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        assert_eq!(state(&replica.db, WEEK).unwrap(), State::Dismissed, "{}", replica.name);
    }
}

#[test]
fn working_days_with_no_valid_day_fall_back_to_monday_to_friday() {
    let db = vault(|_| {});
    for stored in ["[]", "[0, 8]"] {
        settings::set(&db, DAYS, stored).unwrap();
        assert_eq!(Settings::read(&db).unwrap().days, vec![1, 2, 3, 4, 5], "{stored}");
    }
}
