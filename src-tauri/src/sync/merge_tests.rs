//! Merge and apply, between replicas that sync through the fake cloud.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{Connection, types::Value as Sql};

use super::{
    apply::{PARK_AHEAD_MS, WARN_AHEAD_MS, apply_at},
    classes::{self, Class, Key},
    commands,
    fake_cloud::{FakeCloud, Replica, settle, shared_keys},
    hlc::{self, Hlc},
    record::Record,
};
use crate::{
    error::AppError,
    records::{self, Batch, customers, policies, settings, trash},
    row,
    vault::{crypto::Key as VaultKey, db},
};

pub(super) fn pair(cloud: &FakeCloud) -> (Replica, Replica) {
    let identity = shared_keys();
    let mut a = Replica::new("Mac", cloud, &identity);
    let mut b = Replica::new("iPhone", cloud, &identity);
    a.meet(&[&b]);
    b.meet(&[&a]);
    (a, b)
}

pub(super) fn add(db: &mut Connection, table: &str, row: records::Row) -> String {
    let batch = Batch::begin(db, "Add").unwrap();
    let id = batch.create(table, row).unwrap();
    batch.commit(None).unwrap();
    id
}

pub(super) fn edit(db: &mut Connection, table: &str, id: &str, patch: records::Row) -> String {
    let batch = Batch::begin(db, "Edit customer").unwrap();
    assert!(batch.update(table, id, &patch, None).unwrap());
    batch.commit(None).unwrap().batch
}

pub(super) fn value(db: &Connection, table: &str, id: &str, column: &str) -> serde_json::Value {
    records::image(db, table, id).unwrap()[column].clone()
}

/// Every synced value of every synced row, and the clocks, which must match on every replica.
/// Device-only columns (`version`) and derived ones that aren't pinned are each device's own.
pub(super) fn synced(db: &Connection) -> BTreeMap<String, (BTreeMap<String, Sql>, String)> {
    let mut out = BTreeMap::new();
    for table in classes::SYNCED {
        let columns: Vec<&str> = table
            .key_columns()
            .into_iter()
            .chain(table.columns.iter().filter(|(_, c)| *c == Class::Sync).map(|(c, _)| *c))
            .collect();
        let key = match table.key {
            Key::Column(c) => c.to_owned(),
            Key::Pair(a, b) => format!("{a} || '/' || {b}"),
        };
        let sql = format!(
            "SELECT {key}, coalesce((SELECT clocks FROM sync_row WHERE tbl = '{0}' AND row_id = {key}), ''), {1}
             FROM {0}",
            table.name,
            columns.join(", ")
        );
        let mut query = db.prepare(&sql).unwrap();
        let mut rows = query.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let id: String = row.get(0).unwrap();
            if !table.syncs_key(&id) {
                continue;
            }
            let values =
                columns.iter().enumerate().map(|(n, c)| ((*c).to_owned(), row.get(n + 2).unwrap())).collect();
            // Clocks compare as a map: a row whose clocks no merge rewrote keeps the triggers' key order.
            let clocks: String = row.get(1).unwrap();
            let clocks = serde_json::from_str::<BTreeMap<String, String>>(&clocks)
                .map_or(clocks, |m| serde_json::to_string(&m).unwrap());
            out.insert(format!("{}/{id}", table.name), (values, clocks));
        }
    }
    out
}

pub(super) fn assert_same(a: &Replica, b: &Replica) {
    let (left, right) = (synced(&a.db), synced(&b.db));
    for key in left.keys().chain(right.keys()) {
        assert_eq!(left.get(key), right.get(key), "{key} differs between {} and {}", a.name, b.name);
    }
}

/// A customer added as the app adds one, with the first status in the history.
pub(super) fn customer(replica: &mut Replica) -> String {
    let patch = row! { "name" => "Ada Lark", "phone" => "555 0100" };
    customers::save(&mut replica.db, None, patch, None, None).unwrap().id.unwrap()
}

#[test]
fn edits_to_different_fields_on_two_offline_devices_both_survive() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    settle(&mut [&mut a, &mut b]);
    assert_eq!(value(&b.db, "customer", &id, "name"), "Ada Lark");
    // Offline: neither hears from the other.
    edit(&mut a.db, "customer", &id, row! { "phone" => "555 0199" });
    edit(&mut b.db, "customer", &id, row! { "email" => "ada@example.com" });
    a.push().unwrap();
    // B's save is based on an older copy, so the cloud refuses it until B merges A's.
    b.push().unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        assert_eq!(value(&replica.db, "customer", &id, "phone"), "555 0199", "{}", replica.name);
        assert_eq!(value(&replica.db, "customer", &id, "email"), "ada@example.com", "{}", replica.name);
    }
    assert_same(&a, &b);
    assert!(super::dirty(&a.db).unwrap().is_empty() && super::dirty(&b.db).unwrap().is_empty());
}

#[test]
fn the_higher_clock_wins_an_edit_of_the_same_field_in_any_fetch_order() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    settle(&mut [&mut a, &mut b]);
    edit(&mut a.db, "customer", &id, row! { "notes" => "from the Mac" });
    edit(&mut b.db, "customer", &id, row! { "notes" => "from the phone" });
    let (from_a, from_b) = (a.record("customer", &id).unwrap(), b.record("customer", &id).unwrap());
    let winner =
        if from_a.clocks["notes"] > from_b.clocks["notes"] { "from the Mac" } else { "from the phone" };
    // Two more devices get the two records in opposite orders, one apply each.
    let identity = (VaultKey::random(), "x".to_owned());
    let mut first = Replica::new("first", &FakeCloud::new(), &identity);
    let mut second = Replica::new("second", &FakeCloud::new(), &identity);
    for record in [&from_a, &from_b] {
        first.apply(vec![record.clone()]).unwrap();
    }
    for record in [&from_b, &from_a] {
        second.apply(vec![record.clone()]).unwrap();
    }
    // And both in one apply, in either order.
    let mut third = Replica::new("third", &FakeCloud::new(), &identity);
    third.apply(vec![from_b.clone(), from_a.clone()]).unwrap();
    for replica in [&first, &second, &third] {
        assert_eq!(value(&replica.db, "customer", &id, "notes"), winner, "{}", replica.name);
    }
    assert_eq!(
        synced(&first.db).get(&format!("customer/{id}")),
        synced(&second.db).get(&format!("customer/{id}"))
    );
    // The two devices themselves, whichever sends first.
    if winner == "from the Mac" {
        b.push().unwrap();
        a.push().unwrap();
    } else {
        a.push().unwrap();
        b.push().unwrap();
    }
    settle(&mut [&mut a, &mut b]);
    assert_eq!(value(&a.db, "customer", &id, "notes"), winner);
    assert_eq!(value(&b.db, "customer", &id, "notes"), winner);
    assert_same(&a, &b);
}

/// Everything in the vault apart from this device's clock, which moves past every clock it sees.
pub(super) fn everything(db: &Connection) -> Vec<String> {
    let tables: Vec<String> = db
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT IN ('sync_meta') ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut out = vec![];
    for table in tables {
        let mut query = db.prepare(&format!("SELECT * FROM {table} ORDER BY 1")).unwrap();
        let width = query.column_count();
        let mut rows = query.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<Sql> = (0..width).map(|n| row.get(n).unwrap()).collect();
            out.push(format!("{table} {values:?}"));
        }
    }
    out
}

#[test]
fn applying_the_same_records_twice_changes_nothing_the_second_time() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    let policy = add(
        &mut a.db,
        "policy",
        row! { "customer_id" => id, "plan_name" => "P", "plan_type" => "T", "carrier" => "C" },
    );
    edit(&mut a.db, "customer", &id, row! { "email" => "ada@example.com" });
    let sent = vec![a.record("customer", &id).unwrap(), a.record("policy", &policy).unwrap()];
    let first = b.apply(sent.clone()).unwrap();
    assert_eq!(first.changed, 2);
    let once = everything(&b.db);
    let again = b.apply(sent.clone()).unwrap();
    assert_eq!((again.changed, again.unchanged), (0, 2));
    assert_eq!(everything(&b.db), once);
    // Its own records coming back change nothing either.
    let own = vec![b.record("customer", &id).unwrap()];
    b.apply(own).unwrap();
    assert_eq!(everything(&b.db), once);
}

#[test]
fn a_form_holding_the_old_version_gets_conflict_after_a_remote_change() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    settle(&mut [&mut a, &mut b]);
    let seen = value(&b.db, "customer", &id, "version").as_i64().unwrap();
    let earlier = edit(&mut b.db, "customer", &id, row! { "notes" => "called" });
    let seen_after_edit = value(&b.db, "customer", &id, "version").as_i64().unwrap();
    assert_eq!(seen_after_edit, seen + 1);
    edit(&mut a.db, "customer", &id, row! { "phone" => "555 0199" });
    a.push().unwrap();
    b.pull().unwrap();
    assert_eq!(value(&b.db, "customer", &id, "phone"), "555 0199");
    assert_eq!(
        value(&b.db, "customer", &id, "version").as_i64(),
        Some(seen_after_edit + 1),
        "the remote change raised it"
    );
    let batch = Batch::begin(&mut b.db, "Edit customer").unwrap();
    assert_eq!(
        batch.update("customer", &id, &row! { "email" => "x@example.com" }, Some(seen_after_edit)),
        Err(AppError::Conflict)
    );
    drop(batch);
    // Undo of the earlier local edit would overwrite the remote change, so it is refused.
    assert_eq!(records::undo(&mut b.db, &earlier), Err(AppError::Conflict));
}

/// A customer with an active policy that ends on `end`, made on A while its date was `made`.
fn insured(a: &mut Replica, effective: &str, end: &str, made: NaiveDate) -> (String, String) {
    let customer = customer(a);
    let batch = Batch::begin(&mut a.db, "Add policy").unwrap();
    let policy = batch
        .create(
            "policy",
            row! {
                "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                "status" => "active", "ever_active" => 1, "effective_date" => effective, "end_date" => end,
            },
        )
        .unwrap();
    customers::evaluate_status_on(&batch, &customer, Some(&policy), made).unwrap();
    batch.commit(None).unwrap();
    (customer, policy)
}

fn day(text: &str) -> NaiveDate {
    records::parse_date(text).unwrap()
}

/// What each device runs at unlock and when its local day changes (`app.rs`).
fn date_rules(replica: &mut Replica, on: NaiveDate) {
    replica.day = on;
    policies::end_passed_on(&mut replica.db, on).unwrap();
    customers::evaluate_all_on(&mut replica.db, on).unwrap();
}

fn history(db: &Connection, customer: &str, policy: &str) -> (Vec<(String, String)>, Vec<String>) {
    let statuses = db
        .prepare("SELECT id, new_status FROM status_history WHERE customer_id = ?1 AND deleted_at IS NULL ORDER BY new_status")
        .unwrap()
        .query_map([customer], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let endings = db
        .prepare("SELECT id FROM policy_history WHERE policy_id = ?1 AND new_status = 'ended'")
        .unwrap()
        .query_map([policy], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    (statuses, endings)
}

fn one_ending_each(a: &Replica, b: &Replica, customer: &str, policy: &str) {
    for replica in [a, b] {
        let (statuses, endings) = history(&replica.db, customer, policy);
        let news: Vec<&str> = statuses.iter().map(|(_, s)| s.as_str()).collect();
        assert_eq!(news, ["client", "inactive", "lead"], "{}: one row per change", replica.name);
        assert_eq!(endings.len(), 1, "{}: one ending", replica.name);
        assert_eq!(value(&replica.db, "customer", customer, "status"), "inactive", "{}", replica.name);
        assert_eq!(value(&replica.db, "policy", policy, "status"), "ended", "{}", replica.name);
    }
    assert_eq!(history(&a.db, customer, policy), history(&b.db, customer, policy));
    assert_same(a, b);
}

#[test]
fn two_devices_that_both_see_a_policy_end_write_one_history_row() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let (customer, policy) = insured(&mut a, "2026-01-01", "2026-12-01", day("2026-06-01"));
    a.day = day("2026-06-01");
    b.day = day("2026-06-01");
    settle(&mut [&mut a, &mut b]);
    assert_eq!(value(&b.db, "customer", &customer, "status"), "client", "B worked out the status itself");
    // The same day on both, each offline.
    date_rules(&mut a, day("2026-12-02"));
    date_rules(&mut b, day("2026-12-02"));
    settle(&mut [&mut a, &mut b]);
    one_ending_each(&a, &b, &customer, &policy);
}

#[test]
fn devices_ten_hours_apart_write_one_history_row_for_one_policy_ending() {
    // At 20:00 UTC on 1 December it is already 2 December at UTC+10 and still 1 December at UTC.
    let (east, west, next) = (day("2026-12-02"), day("2026-12-01"), day("2026-12-02"));

    // B hears from A first.
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let (customer, policy) = insured(&mut a, "2026-01-01", "2026-12-01", day("2026-06-01"));
    (a.day, b.day) = (day("2026-06-01"), day("2026-06-01"));
    settle(&mut [&mut a, &mut b]);
    date_rules(&mut a, east);
    date_rules(&mut b, west);
    assert_eq!(
        value(&b.db, "policy", &policy, "status"),
        "active",
        "1 December is still covered in the west"
    );
    settle(&mut [&mut a, &mut b]);
    assert_eq!(value(&b.db, "customer", &customer, "status"), "client", "still in force on B's date");
    date_rules(&mut b, next);
    settle(&mut [&mut a, &mut b]);
    one_ending_each(&a, &b, &customer, &policy);

    // Each works it out alone before they sync.
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let (customer, policy) = insured(&mut a, "2026-01-01", "2026-12-01", day("2026-06-01"));
    (a.day, b.day) = (day("2026-06-01"), day("2026-06-01"));
    settle(&mut [&mut a, &mut b]);
    date_rules(&mut a, east);
    date_rules(&mut b, west);
    date_rules(&mut b, next);
    settle(&mut [&mut a, &mut b]);
    one_ending_each(&a, &b, &customer, &policy);
}

#[test]
fn an_undone_automatic_change_that_happens_again_shows_again_in_history() {
    let cloud = FakeCloud::new();
    let (mut a, _) = pair(&cloud);
    let customer = customer(&mut a);
    let activate = |db: &mut Connection| {
        let batch = Batch::begin(db, "Add policy").unwrap();
        let policy = batch
            .create(
                "policy",
                row! {
                    "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                    "status" => "active", "ever_active" => 1, "effective_date" => "2026-01-01",
                },
            )
            .unwrap();
        customers::evaluate_status_on(&batch, &customer, Some(&policy), day("2026-06-01")).unwrap();
        batch.commit(None).unwrap().batch
    };
    let clients = |db: &Connection| -> Vec<(String, Option<i64>)> {
        db.prepare(
            "SELECT id, deleted_at FROM status_history WHERE customer_id = ?1 AND new_status = 'client'",
        )
        .unwrap()
        .query_map([&customer], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    let first = activate(&mut a.db);
    let id = clients(&a.db)[0].0.clone();
    records::undo(&mut a.db, &first).unwrap();
    assert!(clients(&a.db)[0].1.is_some(), "undo put the row in Trash");
    let second = activate(&mut a.db);
    assert_eq!(clients(&a.db), [(id, None)], "the same row, out of Trash");
    assert_eq!(value(&a.db, "customer", &customer, "status"), "client");
    records::undo(&mut a.db, &second).unwrap();
    assert!(clients(&a.db)[0].1.is_some());
}

#[test]
fn a_pinned_status_is_left_alone_and_an_unpinned_one_is_worked_out_after_apply() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let pinned = customer(&mut a);
    let free = customer(&mut a);
    customers::set_pinned(&mut a.db, &pinned, true).unwrap();
    settle(&mut [&mut a, &mut b]);
    for id in [&pinned, &free] {
        add(
            &mut a.db,
            "policy",
            row! {
                "customer_id" => id, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                "status" => "active", "ever_active" => 1, "effective_date" => "2026-01-01",
            },
        );
    }
    // Adding a policy row directly runs no rule on A. B's apply runs it for the customers it touched.
    a.push().unwrap();
    b.day = day("2026-06-01");
    let applied = b.pull().unwrap();
    assert_eq!(applied.changed, 2, "{applied:?} {:?}", commands::status(&b.db).unwrap());
    assert_eq!(value(&b.db, "customer", &free, "status"), "client");
    assert_eq!(value(&b.db, "customer", &free, "had_in_force"), 1);
    assert_eq!(value(&b.db, "customer", &pinned, "status"), "lead");
    assert_eq!(value(&b.db, "customer", &pinned, "had_in_force"), 0);
}

#[test]
fn receipts_name_the_sending_device_and_trash_restores_the_senders_batch() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    settle(&mut [&mut a, &mut b]);
    let batch = Batch::begin(&mut a.db, "Delete customer").unwrap();
    batch.trash("customer", &id).unwrap();
    let trashed = batch.commit(None).unwrap().batch;
    settle(&mut [&mut a, &mut b]);
    assert_eq!(value(&b.db, "customer", &id, "deleted_batch"), trashed.as_str());
    let receipts: Vec<Receipt> =
        b.db.prepare("SELECT batch, label, action, before, after FROM change WHERE row_id = ?1 ORDER BY id")
            .unwrap()
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
    assert_eq!(receipts.len(), 2, "{receipts:?}");
    assert_eq!(receipts[0].1, "From Mac: Add customer");
    assert_eq!(receipts[0].2, "create");
    assert_eq!(
        receipts[1],
        (trashed.clone(), "From Mac: Delete customer".to_owned(), "trash".to_owned(), None, None),
        "no images"
    );
    // B's Trash shows A's batch, and restores it.
    let items =
        serde_json::to_value(trash::list(&b.db, crate::vault::attempts::now() as i64).unwrap()).unwrap();
    assert!(items.as_array().unwrap().iter().any(|i| i["id"] == trashed.as_str()), "{items}");
    assert_eq!(
        records::undo(&mut b.db, &trashed),
        Err(AppError::NotFound),
        "a received batch can't be undone here"
    );
    records::restore(&mut b.db, &trashed).unwrap();
    settle(&mut [&mut a, &mut b]);
    assert!(value(&a.db, "customer", &id, "deleted_at").is_null());
    let label: String = a
        .db
        .query_row("SELECT label FROM change WHERE row_id = ?1 ORDER BY id DESC LIMIT 1", [&id], |r| r.get(0))
        .unwrap();
    assert_eq!(label, "From iPhone: Restore from Trash");
    assert_same(&a, &b);
}

/// A `change` row: batch, label, action, before and after.
type Receipt = (String, String, String, Option<String>, Option<String>);

fn shifted(record: &Record, ms: u64) -> Record {
    let mut out = record.clone();
    for at in out.clocks.values_mut() {
        *at = Hlc { ms: at.ms + ms, ..*at };
    }
    out
}

#[test]
fn a_record_two_days_ahead_is_parked_and_listed_and_one_two_hours_ahead_applies_with_a_warning() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let far = customer(&mut a);
    let near = add(&mut a.db, "customer", row! { "name" => "Bea Moss" });
    let day_ms = 24 * 60 * 60 * 1000;
    let far_record = shifted(&a.record("customer", &far).unwrap(), 2 * day_ms);
    let near_record = shifted(&a.record("customer", &near).unwrap(), 2 * 60 * 60 * 1000);
    let applied = b.apply(vec![far_record.clone(), near_record]).unwrap();
    assert_eq!((applied.parked, applied.skewed, applied.changed), (1, 1, 1));
    assert_eq!(records::image(&b.db, "customer", &far), Err(AppError::NotFound));
    assert_eq!(value(&b.db, "customer", &near, "name"), "Bea Moss");
    let status = commands::status(&b.db).unwrap();
    assert_eq!(status.parked.len(), 1);
    let parked = &status.parked[0];
    assert_eq!(
        (parked.table.as_str(), parked.row_id.as_str(), parked.reason.as_str()),
        ("customer", far.as_str(), "ahead")
    );
    assert!(parked.ahead_ms > i64::try_from(PARK_AHEAD_MS).unwrap());
    let skew = status.skew.unwrap();
    assert!(
        skew.ahead_ms > i64::try_from(WARN_AHEAD_MS).unwrap()
            && skew.ahead_ms < i64::try_from(PARK_AHEAD_MS).unwrap()
    );
    // The parked clock never reached this device's clock.
    assert!(super::last_clock(&b.db).unwrap() < far_record.clocks["name"].encode());
    // Nothing new: it stays parked and is not applied.
    assert_eq!(b.apply(vec![]).unwrap().parked, 1);
    assert_eq!(commands::status(&b.db).unwrap().parked.len(), 1);
    // Once this device's clock catches up, it applies and leaves the list.
    let later = hlc::wall_ms() + 2 * day_ms;
    let applied = apply_at(&mut b.db, vec![], &b.devices, later, b.day).unwrap();
    assert_eq!((applied.parked, applied.changed), (0, 1));
    assert_eq!(value(&b.db, "customer", &far, "name"), "Ada Lark");
    assert!(commands::status(&b.db).unwrap().parked.is_empty());
}

#[test]
fn a_child_whose_parent_has_not_arrived_waits_and_applies_when_it_does() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    let task = add(
        &mut a.db,
        "task",
        row! { "title" => "Call back", "due_date" => "2026-12-01", "customer_id" => id },
    );
    let applied = b.apply(vec![a.record("task", &task).unwrap()]).unwrap();
    assert_eq!(applied.parked, 1);
    let status = commands::status(&b.db).unwrap();
    assert_eq!(status.parked[0].reason, "waiting");
    // A record from another batch applies even so.
    let other = add(&mut a.db, "customer", row! { "name" => "Bea Moss" });
    assert_eq!(b.apply(vec![a.record("customer", &other).unwrap()]).unwrap().changed, 1);
    assert_eq!(commands::status(&b.db).unwrap().parked.len(), 1);
    let applied = b.apply(vec![a.record("customer", &id).unwrap()]).unwrap();
    assert_eq!((applied.changed, applied.parked), (2, 0));
    assert_eq!(value(&b.db, "task", &task, "title"), "Call back");
    assert!(commands::status(&b.db).unwrap().parked.is_empty());
    assert!(b.db.prepare("PRAGMA foreign_key_check").unwrap().query([]).unwrap().next().unwrap().is_none());
}

#[test]
fn settings_pins_and_protected_values_follow_the_newer_of_removal_and_creation() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    settings::set(&a.db, "theme", "dark").unwrap();
    a.db.execute("INSERT INTO draft (key, body, at) VALUES ('pins:v1', '[\"x\"]', 0)", []).unwrap();
    a.db.execute("INSERT INTO draft (key, body, at) VALUES ('view:last', 'mine', 0)", []).unwrap();
    settle(&mut [&mut a, &mut b]);
    assert_eq!(settings::get(&b.db, "theme").unwrap().as_deref(), Some("dark"));
    let pins = |db: &Connection| -> Option<String> {
        db.query_row("SELECT body FROM draft WHERE key = 'pins:v1'", [], |r| r.get(0)).ok()
    };
    assert_eq!(pins(&b.db).as_deref(), Some("[\"x\"]"));
    let device_only: i64 =
        b.db.query_row("SELECT count(*) FROM draft WHERE key = 'view:last'", [], |r| r.get(0)).unwrap();
    assert_eq!(device_only, 0);
    // A clears the pins, then B pins again later.
    a.db.execute("DELETE FROM draft WHERE key = 'pins:v1'", []).unwrap();
    settle(&mut [&mut a, &mut b]);
    assert_eq!(pins(&b.db), None);
    b.db.execute("INSERT INTO draft (key, body, at) VALUES ('pins:v1', '[\"y\"]', 0)", []).unwrap();
    settle(&mut [&mut a, &mut b]);
    assert_eq!(pins(&a.db).as_deref(), Some("[\"y\"]"));
    assert_same(&a, &b);
}

#[test]
fn records_of_unknown_tables_and_device_only_rows_are_ignored() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    let mut unknown = a.record("customer", &id).unwrap();
    unknown.table = "spaceship".into();
    let mut device_only = a.record("customer", &id).unwrap();
    device_only.table = "setting".into();
    device_only.id = "idle_minutes".into();
    let applied = super::apply::apply(&mut b.db, vec![unknown, device_only], &b.devices).unwrap();
    assert_eq!((applied.ignored, applied.changed), (2, 0));
    assert!(super::dirty(&b.db).unwrap().iter().all(|(t, _)| t != "spaceship"));
}

#[test]
fn the_parking_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let key = VaultKey::random();
    db::make_before(&path, &key, super::PARKING);
    let opened = db::open(&path, &key).unwrap();
    let name: String =
        opened.query_row("SELECT name FROM customer WHERE id = 'c'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Ada Lark");
    assert!(!super::enabled(&opened).unwrap(), "sync stays off");
    let before = everything(&opened);
    opened.execute_batch(super::PARKING).unwrap();
    assert_eq!(everything(&opened), before);
    let status = commands::status(&opened).unwrap();
    assert_eq!((status.enabled, status.pending, status.parked.len(), status.skew), (false, 0, 0, None));
    db::close(opened).unwrap();
}

/// A customer who stops being covered twice, each time because a policy went to Trash, has two rows for it.
/// Both changes are worked out from the same policy dates, so the id must also tell them apart. This holds
/// on a Mac with sync off, as before ticket 05.
#[test]
fn a_customer_who_loses_coverage_twice_through_trash_gets_two_history_rows() {
    let mut vault = db::memory();
    let on = day("2026-06-01");
    let customer =
        customers::save(&mut vault, None, row! { "name" => "Ada Lark" }, None, None).unwrap().id.unwrap();
    let sell = |db: &mut Connection, effective: &str, end: Option<&str>| {
        let batch = Batch::begin(db, "Add policy").unwrap();
        let policy = batch
            .create(
                "policy",
                row! {
                    "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                    "status" => "active", "ever_active" => 1, "effective_date" => effective, "end_date" => end,
                },
            )
            .unwrap();
        customers::evaluate_status_on(&batch, &customer, Some(&policy), on).unwrap();
        batch.commit(None).unwrap();
        policy
    };
    let remove = |db: &mut Connection, policy: &str| {
        let batch = Batch::begin(db, "Delete policy").unwrap();
        batch.trash("policy", policy).unwrap();
        customers::evaluate_status_on(&batch, &customer, Some(policy), on).unwrap();
        batch.commit(None).unwrap().batch
    };
    let news = |db: &Connection| -> Vec<String> {
        db.prepare(
            "SELECT new_status FROM status_history WHERE customer_id = ?1 AND deleted_at IS NULL
             ORDER BY entered_at, rowid",
        )
        .unwrap()
        .query_map([&customer], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    // An old policy that ended last year, so "the last end that passed" is the same both times.
    sell(&mut vault, "2025-01-01", Some("2025-12-31"));
    let first = sell(&mut vault, "2026-01-01", None);
    remove(&mut vault, &first);
    let second = sell(&mut vault, "2026-03-01", None);
    remove(&mut vault, &second);
    assert_eq!(value(&vault, "customer", &customer, "status"), "inactive");
    assert_eq!(news(&vault), ["lead", "client", "inactive", "client", "inactive"]);
}

/// A policy deleted by mistake and restored from Trash makes the customer a client again, and the history
/// shows it, as it did before ticket 05, although the policy's dates are the same as the first time.
#[test]
fn a_policy_restored_from_trash_shows_the_customer_becoming_a_client_again() {
    let mut vault = db::memory();
    let customer =
        customers::save(&mut vault, None, row! { "name" => "Ada Lark" }, None, None).unwrap().id.unwrap();
    let batch = Batch::begin(&mut vault, "Add policy").unwrap();
    let policy = batch
        .create(
            "policy",
            row! {
                "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                "status" => "active", "ever_active" => 1, "effective_date" => "2026-01-01",
            },
        )
        .unwrap();
    customers::evaluate_status(&batch, &customer, Some(&policy)).unwrap();
    batch.commit(None).unwrap();
    let deleted = policies::delete(&mut vault, &policy).unwrap().batch;
    assert_eq!(value(&vault, "customer", &customer, "status"), "inactive");
    records::restore(&mut vault, &deleted).unwrap();
    assert_eq!(value(&vault, "customer", &customer, "status"), "client");
    let news: Vec<String> = vault
        .prepare(
            "SELECT new_status FROM status_history WHERE customer_id = ?1 AND deleted_at IS NULL
             ORDER BY entered_at, rowid",
        )
        .unwrap()
        .query_map([&customer], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(news, ["lead", "client", "inactive", "client"]);
}

/// The same on two devices: the phone works out the changes from the Mac's records and writes no row of
/// its own, so both show one row per change.
#[test]
fn two_devices_agree_on_history_through_delete_and_restore_of_a_policy() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let customer = customer(&mut a);
    let policy = {
        let batch = Batch::begin(&mut a.db, "Add policy").unwrap();
        let policy = batch
            .create(
                "policy",
                row! {
                    "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                    "status" => "active", "ever_active" => 1, "effective_date" => "2026-01-01",
                },
            )
            .unwrap();
        customers::evaluate_status(&batch, &customer, Some(&policy)).unwrap();
        batch.commit(None).unwrap();
        policy
    };
    settle(&mut [&mut a, &mut b]);
    let deleted = policies::delete(&mut a.db, &policy).unwrap().batch;
    settle(&mut [&mut a, &mut b]);
    records::restore(&mut a.db, &deleted).unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        let news: Vec<String> = replica
            .db
            .prepare(
                "SELECT new_status FROM status_history WHERE customer_id = ?1 AND deleted_at IS NULL
                 ORDER BY entered_at, id",
            )
            .unwrap()
            .query_map([&customer], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut sorted = news.clone();
        sorted.sort();
        assert_eq!(sorted, ["client", "client", "inactive", "lead"], "{}", replica.name);
        assert_eq!(value(&replica.db, "customer", &customer, "status"), "client", "{}", replica.name);
    }
    assert_same(&a, &b);
}

#[test]
fn commission_figures_and_the_release_config_set_on_one_device_hold_on_the_other() {
    use crate::ai::{prefs, tools::Config};
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    assert!(Config::read(&b.db).unwrap().commission);
    prefs::set_commission(&a.db, false).unwrap();
    let answer = || prefs::Answer {
        by: prefs::Answered::OwnerAccepts,
        text: "Invented acceptance for a test.".into(),
        on: "2026-12-01".into(),
    };
    let record = prefs::Record { q1: answer(), q2: answer(), q10: answer() };
    prefs::set_release(&a.db, prefs::Release::Full, Some(record.clone())).unwrap();
    // The model and the checklist stay on the device that set them.
    prefs::set_model(&a.db, "deepseek/deepseek-v4.1-flash").unwrap();
    settle(&mut [&mut a, &mut b]);
    let config = Config::read(&b.db).unwrap();
    assert!(!config.commission, "the second device reads the same value");
    assert!(!config.restricted);
    assert_eq!(prefs::record(&b.db).unwrap(), Some(record));
    assert_eq!(prefs::model(&b.db).unwrap(), crate::ai::outbound::MODEL);
}
