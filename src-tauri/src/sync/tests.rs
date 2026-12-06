//! Capture rules, one write path at a time. `coverage.rs` runs every command.

use std::{path::Path, process::Command};

use rusqlite::Connection;

use super::{hlc::Hlc, *};
use crate::{
    records::{self, Batch, allowance, protected, settings},
    row,
    vault::{crypto::Key, db, db::memory, seal::test_sealer},
};

fn on() -> Connection {
    let mut db = memory();
    enable(&mut db).unwrap();
    db
}

fn clocks(db: &Connection, table: &str, id: &str) -> serde_json::Map<String, serde_json::Value> {
    stamps(db, table, id).unwrap().unwrap_or_else(|| panic!("{table} {id} has no stamp")).clocks
}

fn clock(db: &Connection, table: &str, id: &str, name: &str) -> String {
    clocks(db, table, id).get(name).and_then(|v| v.as_str()).map(str::to_owned).unwrap_or_default()
}

fn add(db: &mut Connection, table: &str, row: records::Row) -> String {
    let batch = Batch::begin(db, "Add").unwrap();
    let id = batch.create(table, row).unwrap();
    batch.commit(None).unwrap();
    id
}

fn customer(db: &mut Connection) -> String {
    add(db, "customer", row! { "name" => "Ada Lark" })
}

fn triggers(db: &Connection) -> i64 {
    db.query_row(
        "SELECT count(*) FROM temp.sqlite_schema WHERE type = 'trigger' AND name LIKE 'sync!_%' ESCAPE '!'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn sync_is_off_until_enabled_and_off_means_no_triggers_and_no_stamps() {
    let mut db = memory();
    assert!(!enabled(&db).unwrap());
    assert_eq!(triggers(&db), 0);
    let id = customer(&mut db);
    settings::set(&db, "theme", "dark").unwrap();
    let rows: i64 = db.query_row("SELECT count(*) FROM sync_row", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 0);
    assert_eq!(last_clock(&db).unwrap(), "");
    // Turning it on stamps what is there, as the first upload.
    enable(&mut db).unwrap();
    assert!(enabled(&db).unwrap());
    assert_eq!(triggers(&db), 3 * classes::SYNCED.len() as i64 - 1, "document_version has no update trigger");
    let stamps = stamps(&db, "customer", &id).unwrap().unwrap();
    assert!(stamps.dirty);
    assert!(stamps.clocks.contains_key("name") && stamps.clocks.contains_key("trash"));
    assert!(!stamps.clocks.contains_key("version") && !stamps.clocks.contains_key("status"));
    assert!(clocks(&db, "setting", "theme").contains_key("value"));
    assert!(super::stamps(&db, "setting", "cms_download").unwrap().is_none(), "device-only setting");
    let seeded: i64 =
        db.query_row("SELECT count(*) FROM sync_row WHERE tbl = 'plan_type'", [], |r| r.get(0)).unwrap();
    assert_eq!(seeded, 4, "the built-in plan types");
    assert!(!last_clock(&db).unwrap().is_empty());
}

#[test]
fn an_update_stamps_only_the_changed_columns_with_the_batch() {
    let mut db = on();
    let id = customer(&mut db);
    let first = clocks(&db, "customer", &id);
    let mark = last_clock(&db).unwrap();
    let batch = Batch::begin(&mut db, "Edit customer").unwrap();
    batch.update("customer", &id, &row! { "phone" => "555 0100" }, None).unwrap();
    let batch_id = batch.id.clone();
    batch.commit(None).unwrap();
    let after = stamps(&db, "customer", &id).unwrap().unwrap();
    for (name, value) in &after.clocks {
        let newer = value.as_str().unwrap() > mark.as_str();
        // `updated_at` counts seconds, so it changes only when the second did.
        assert!(newer == (name == "phone") || name == "updated_at", "{name}");
        if !newer {
            assert_eq!(Some(value), first.get(name));
        }
    }
    assert_eq!(
        (after.last_batch.as_deref(), after.last_label.as_deref()),
        (Some(&*batch_id), Some("Edit customer"))
    );
    assert!(after.dirty);
    // Writes outside a batch carry no batch.
    db.execute("UPDATE customer SET notes = 'x' WHERE id = ?1", [&id]).unwrap();
    assert_eq!(stamps(&db, "customer", &id).unwrap().unwrap().last_batch, None);
    // An update that changes nothing stamps nothing.
    let mark = last_clock(&db).unwrap();
    db.execute("UPDATE customer SET notes = 'x', version = version + 1 WHERE id = ?1", [&id]).unwrap();
    assert_eq!(last_clock(&db).unwrap(), mark);
}

#[test]
fn a_failed_batch_leaves_no_stamp() {
    let mut db = on();
    let mark = last_clock(&db).unwrap();
    {
        let batch = Batch::begin(&mut db, "Add").unwrap();
        batch.create("customer", row! { "name" => "Ann" }).unwrap();
    }
    let rows: i64 =
        db.query_row("SELECT count(*) FROM sync_row WHERE tbl = 'customer'", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 0);
    assert_eq!(last_clock(&db).unwrap(), mark);
    let ctx: Option<String> = db.query_row("SELECT batch FROM temp.sync_ctx", [], |r| r.get(0)).unwrap();
    assert_eq!(ctx, None, "the rolled back batch is gone from the context");
}

#[test]
fn derived_status_columns_sync_only_while_pinned() {
    let mut db = on();
    let id = customer(&mut db);
    assert!(!clocks(&db, "customer", &id).contains_key("status"));
    let mark = last_clock(&db).unwrap();
    db.execute("UPDATE customer SET status = 'client', was_client = 1 WHERE id = ?1", [&id]).unwrap();
    assert!(!clocks(&db, "customer", &id).contains_key("status"));
    assert_eq!(last_clock(&db).unwrap(), mark, "nothing to stamp, so no clock was used");
    records::customers::set_pinned(&mut db, &id, true).unwrap();
    let pinned = clocks(&db, "customer", &id);
    for name in ["status", "was_client", "had_in_force", "status_pinned"] {
        assert!(pinned[name].as_str().unwrap() > mark.as_str(), "{name}");
    }
    let mark = last_clock(&db).unwrap();
    db.execute("UPDATE customer SET status = 'inactive' WHERE id = ?1", [&id]).unwrap();
    let after = clocks(&db, "customer", &id);
    assert!(after["status"].as_str().unwrap() > mark.as_str());
    assert_eq!(after["was_client"], pinned["was_client"]);
}

#[test]
fn undo_stamps_what_it_puts_back() {
    let mut db = on();
    let id = customer(&mut db);
    let batch = Batch::begin(&mut db, "Edit").unwrap();
    batch.update("customer", &id, &row! { "email" => "a@example.com" }, None).unwrap();
    let edit = batch.commit(None).unwrap().batch;
    let mark = last_clock(&db).unwrap();
    records::undo(&mut db, &edit).unwrap();
    assert!(clock(&db, "customer", &id, "email") > mark);
    assert_eq!(stamps(&db, "customer", &id).unwrap().unwrap().last_label.as_deref(), Some("Undo"));
}

#[test]
fn protected_values_allowance_documents_settings_and_cascades_are_stamped() {
    let mut db = on();
    let id = customer(&mut db);
    let (sealer, _) = test_sealer();
    // A protected value, which skips the change log.
    let mark = last_clock(&db).unwrap();
    let batch = Batch::begin(&mut db, "Save SSN").unwrap();
    protected::put(&batch, &sealer, &id, protected::Field::Ssn, Some("123-45-6789")).unwrap();
    batch.commit(None).unwrap();
    let row = format!("{id}/ssn");
    for name in ["sealed", "last4", "match_tag"] {
        assert!(clock(&db, "protected", &row, name) > mark, "{name}");
    }
    // Clearing it removes the row, which leaves a purge stamp.
    let mark = last_clock(&db).unwrap();
    let batch = Batch::begin(&mut db, "Clear SSN").unwrap();
    protected::put(&batch, &sealer, &id, protected::Field::Ssn, None).unwrap();
    batch.commit(None).unwrap();
    assert!(clock(&db, "protected", &row, classes::PURGED) > mark);
    // The allowance, which is never part of a change image.
    let policy = add(
        &mut db,
        "policy",
        row! { "customer_id" => id, "plan_name" => "P", "plan_type" => "T", "carrier" => "C" },
    );
    let mark = last_clock(&db).unwrap();
    let batch = Batch::begin(&mut db, "Allowance").unwrap();
    allowance::set(&batch, &policy, Some("qualified"), Some("2026-01-01")).unwrap();
    batch.commit(None).unwrap();
    for name in ["allowance", "allowance_on"] {
        assert!(clock(&db, "policy", &policy, name) > mark, "{name}");
    }
    // A document version, which is only ever inserted.
    let document = add(&mut db, "document", row! { "name" => "Letter" });
    let mark = last_clock(&db).unwrap();
    db.execute(
        "INSERT INTO document_version VALUES ('v1', ?1, 'f1', x'00', 1, 'h', 'text/plain', 0)",
        [&document],
    )
    .unwrap();
    assert!(clock(&db, "document_version", "v1", "wrapped_key") > mark);
    // A synced setting and a device-only one.
    let mark = last_clock(&db).unwrap();
    settings::set(&db, "motion", "reduce").unwrap();
    settings::set(&db, "idle_minutes", "5").unwrap();
    assert!(clock(&db, "setting", "motion", "value") > mark);
    assert!(stamps(&db, "setting", "idle_minutes").unwrap().is_none());
    // Synced drafts and device-only ones.
    db.execute("INSERT INTO draft VALUES ('views:customers', '{}', 0), ('view:last', '/', 0)", []).unwrap();
    assert!(clock(&db, "draft", "views:customers", "body") > mark);
    assert!(!clocks(&db, "draft", "views:customers").contains_key("at"));
    assert!(stamps(&db, "draft", "view:last").unwrap().is_none());
    // An FK SET NULL cascade, which no code in Nura writes.
    let activity = add(
        &mut db,
        "activity",
        row! { "type_id" => "at-call", "date" => "2026-01-01", "customer_id" => id },
    );
    let mark = last_clock(&db).unwrap();
    db.execute("DELETE FROM customer_interest WHERE customer_id = ?1", [&id]).unwrap();
    db.execute("DELETE FROM policy WHERE customer_id = ?1", [&id]).unwrap();
    db.execute("DELETE FROM customer WHERE id = ?1", [&id]).unwrap();
    assert!(clock(&db, "activity", &activity, "customer_id") > mark);
    assert!(clock(&db, "customer", &id, classes::PURGED) > mark);
    assert!(clock(&db, "policy", &policy, classes::PURGED) > mark);
}

#[test]
fn remote_apply_records_the_remote_clocks_and_stays_clean() {
    let mut db = on();
    let id = customer(&mut db);
    db.execute("UPDATE sync_row SET dirty = 0", []).unwrap();
    let remote = Hlc { ms: hlc::wall_ms() + 1_000, counter: 0, device: 7 }.encode();
    let clocks_json = format!("{{\"phone\":\"{remote}\"}}");
    let tx = db.transaction().unwrap();
    let applied = apply_remote(&tx, &Remote { table: "customer", row_id: &id, clocks: &clocks_json }, || {
        tx.execute("UPDATE customer SET phone = '1' WHERE id = ?1", [&id])?;
        Ok(())
    });
    applied.unwrap();
    tx.commit().unwrap();
    let after = stamps(&db, "customer", &id).unwrap().unwrap();
    assert_eq!(after.clocks["phone"], remote.as_str());
    assert!(!after.dirty);
    // Afterwards local writes are stamped again.
    db.execute("UPDATE customer SET phone = '2' WHERE id = ?1", [&id]).unwrap();
    let after = stamps(&db, "customer", &id).unwrap().unwrap();
    assert!(after.dirty && after.clocks["phone"].as_str().unwrap() > remote.as_str());
    // Clocks that are not clocks are refused before anything is written.
    let tx = db.transaction().unwrap();
    let bad = Remote { table: "customer", row_id: &id, clocks: "{\"phone\":\"soon\"}" };
    assert!(apply_remote(&tx, &bad, || Ok(())).is_err());
    let unknown = Remote { table: "change", row_id: "1", clocks: "{}" };
    assert!(apply_remote(&tx, &unknown, || Ok(())).is_err());
}

/// Review finding: remote apply recorded clocks only when the write changed a value, overwrote newer local
/// clocks with older remote ones, and never moved the local clock past the remote one.
#[test]
fn remote_apply_keeps_the_newest_clocks_whatever_the_order_and_even_when_nothing_changes() {
    let mut db = on();
    let id = customer(&mut db);
    let apply = |db: &mut Connection, clocks: &str, sql: &str| {
        let tx = db.transaction().unwrap();
        apply_remote(&tx, &Remote { table: "customer", row_id: &id, clocks }, || {
            tx.execute(sql, [&id])?;
            Ok(())
        })
        .unwrap();
        tx.commit().unwrap();
    };
    let local_name = clock(&db, "customer", &id, "name");
    let wall = hlc::wall_ms();
    let older = Hlc { ms: 1, counter: 0, device: 7 }.encode();
    let ahead = Hlc { ms: wall + 600_000, counter: 2, device: 7 }.encode();
    // The value it brings is the one this device already has, so no trigger fires.
    apply(
        &mut db,
        &format!("{{\"name\":\"{older}\",\"email\":\"{ahead}\"}}"),
        "UPDATE customer SET name = name WHERE id = ?1",
    );
    assert_eq!(clock(&db, "customer", &id, "email"), ahead, "a remote clock for an unchanged value is kept");
    assert_eq!(
        clock(&db, "customer", &id, "name"),
        local_name,
        "an older remote clock never replaces a newer one"
    );
    // The same row applied in the other order ends the same.
    apply(
        &mut db,
        &format!("{{\"email\":\"{older}\"}}"),
        "UPDATE customer SET email = 'a@example.com' WHERE id = ?1",
    );
    assert_eq!(clock(&db, "customer", &id, "email"), ahead);
    // The next local stamp comes after every clock seen, and the saved clock moved with it.
    assert!(last_clock(&db).unwrap() > ahead);
    db.execute("UPDATE customer SET email = 'b@example.com' WHERE id = ?1", [&id]).unwrap();
    assert!(clock(&db, "customer", &id, "email") > ahead);
    // A row that doesn't sync is refused.
    let tx = db.transaction().unwrap();
    let device_only = Remote { table: "setting", row_id: "idle_minutes", clocks: "{}" };
    assert!(apply_remote(&tx, &device_only, || Ok(())).is_err());
}

#[test]
fn nura_hlc_never_goes_back_even_after_reopening_with_a_later_clock_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let key = Key::random();
    let mut db = db::create(&path, &key).unwrap();
    enable(&mut db).unwrap();
    let mut last = String::new();
    for _ in 0..2_000 {
        let next: String = db.query_row("SELECT nura_hlc()", [], |r| r.get(0)).unwrap();
        assert!(next > last);
        last = next;
    }
    // A stamp an hour ahead, as if the wall clock went back by an hour since it was issued.
    let device = u64::from_str_radix(
        &db.query_row::<String, _, _>("SELECT device_id FROM sync_meta", [], |r| r.get(0)).unwrap(),
        16,
    )
    .unwrap();
    let ahead = Hlc { ms: hlc::wall_ms() + 3_600_000, counter: 5, device }.encode();
    db.execute("UPDATE sync_meta SET hlc_last = ?1", [&ahead]).unwrap();
    db::close(db).unwrap();
    let db = db::open(&path, &key).unwrap();
    let next: String = db.query_row("SELECT nura_hlc()", [], |r| r.get(0)).unwrap();
    assert!(next > ahead, "{next} after {ahead}");
}

#[test]
fn the_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let key = Key::random();
    db::make_previous(&path, &key);
    let db = db::open(&path, &key).unwrap();
    let names: String = db.query_row("SELECT name FROM customer", [], |r| r.get(0)).unwrap();
    assert_eq!(names, "Ada Lark");
    assert!(!enabled(&db).unwrap());
    assert_eq!(triggers(&db), 0);
    let device: String = db.query_row("SELECT device_id FROM sync_meta", [], |r| r.get(0)).unwrap();
    assert_eq!(device.len(), 16);
    // Running it again changes nothing.
    db.execute_batch(MIGRATION).unwrap();
    let again: (String, i64) = db
        .query_row("SELECT device_id, count(*) FROM sync_meta", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(again, (device, 1));
    db::close(db).unwrap();
    assert_eq!(db::snapshots(dir.path()).len(), 1, "the update kept a snapshot first");
}

/// The child half of the crash test. It writes one batch and dies without closing anything.
#[test]
#[ignore = "run by a_batch_committed_just_before_a_crash_stays_dirty"]
fn crash_child() {
    let Ok(dir) = std::env::var("NURA_SYNC_CRASH_DIR") else { return };
    let key = Key::from_bytes(&std::fs::read(Path::new(&dir).join("key")).unwrap().try_into().unwrap());
    let mut db = db::open(&Path::new(&dir).join("records.db"), &key).unwrap();
    let batch = Batch::begin(&mut db, "Add").unwrap();
    let id = batch.create("customer", row! { "name" => "Ada Lark" }).unwrap();
    batch.commit(None).unwrap();
    std::fs::write(Path::new(&dir).join("id"), id).unwrap();
    std::process::abort();
}

#[test]
fn a_batch_committed_just_before_a_crash_stays_dirty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let key = Key::random();
    let mut db = db::create(&path, &key).unwrap();
    enable(&mut db).unwrap();
    db.execute("UPDATE sync_row SET dirty = 0", []).unwrap();
    db::close(db).unwrap();
    std::fs::write(dir.path().join("key"), key.bytes()).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "sync::tests::crash_child", "--test-threads=1"])
        .env("NURA_SYNC_CRASH_DIR", dir.path())
        .output()
        .unwrap()
        .status;
    assert!(!status.success(), "the child should have died");
    let id = std::fs::read_to_string(dir.path().join("id")).unwrap();
    let db = db::open(&path, &key).unwrap();
    let stamps = stamps(&db, "customer", &id).unwrap().unwrap();
    assert!(stamps.dirty);
    assert!(stamps.clocks.contains_key("name"));
}

/// The CPU time this thread has spent in its own code, in microseconds. Tests that run beside this one
/// don't count in it, as they do in wall-clock time. On macOS it leaves out time in the kernel, which the
/// rest of the suite inflates by contending for the same process's locks and memory.
#[cfg(target_os = "macos")]
fn cpu_us() -> u128 {
    let mut info = std::mem::MaybeUninit::<libc::thread_basic_info>::zeroed();
    let mut count = libc::THREAD_BASIC_INFO_COUNT;
    // SAFETY: `pthread_mach_thread_np` borrows this thread's port without taking a reference, and `info`
    // is a writable `thread_basic_info`, `count` words long, for the length of the call.
    let done = unsafe {
        libc::thread_info(
            libc::pthread_mach_thread_np(libc::pthread_self()),
            libc::THREAD_BASIC_INFO as libc::thread_flavor_t,
            info.as_mut_ptr().cast(),
            &mut count,
        )
    };
    assert_eq!(done, libc::KERN_SUCCESS, "no thread CPU time");
    // SAFETY: the call succeeded, so it filled `info`.
    let user = unsafe { info.assume_init() }.user_time;
    u128::try_from(user.seconds).unwrap() * 1_000_000 + u128::try_from(user.microseconds).unwrap()
}

/// This thread's CPU time in microseconds, user and kernel together.
#[cfg(not(target_os = "macos"))]
fn cpu_us() -> u128 {
    let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `at` is a valid, writable timespec for the length of the call.
    let done = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
    assert_eq!(done, 0, "no thread CPU clock");
    u128::try_from(at.tv_sec).unwrap() * 1_000_000 + u128::try_from(at.tv_nsec).unwrap() / 1_000
}

/// Adds `count` customers and then edits each, every write its own batch: the CPU microseconds the adds
/// took, and the edits.
fn timed_writes(db: &mut Connection, round: usize, count: usize) -> (u128, u128) {
    let start = cpu_us();
    let mut ids = vec![];
    for n in 0..count {
        let batch = Batch::begin(db, "Add").unwrap();
        ids.push(batch.create("customer", row! { "name" => format!("Person {round} {n}") }).unwrap());
        batch.commit(None).unwrap();
    }
    let created = cpu_us() - start;
    let start = cpu_us();
    for id in &ids {
        let batch = Batch::begin(db, "Edit").unwrap();
        batch.update("customer", id, &row! { "phone" => "555" }, None).unwrap();
        batch.commit(None).unwrap();
    }
    (created, cpu_us() - start)
}

fn median(mut ratios: Vec<f64>) -> f64 {
    ratios.sort_by(f64::total_cmp);
    ratios[ratios.len() / 2]
}

/// With sync off a write does one more statement than before, on an in-memory table. The before and
/// after numbers are in ticket 03. This keeps the cost of capture itself in bounds: writes with sync on
/// may cost up to three times what they cost with it off (about 1.3 times today).
///
/// It compares the two vaults, not either one against a fixed time, and does so in many short, paired
/// rounds. A round writes 100 customers to one vault and then 100 to the other, swapping which goes
/// first, and gives one ratio. The verdict is the median ratio. Inside the full suite the same writes
/// take tens of times the CPU they take alone, mostly in the kernel, and the factor changes from one
/// second to the next. The two halves of a pair run back to back, so they share whatever the rest of the
/// suite is doing at the time, and the few rounds it hits unevenly fall outside the median. Times are
/// this thread's CPU time, so time spent waiting for a core doesn't count at all.
#[test]
fn capture_keeps_writes_fast() {
    let (mut plain, mut syncing) = (memory(), on());
    let (mut adds, mut edits) = (vec![], vec![]);
    for round in 0..31 {
        let (off, on) = if round % 2 == 0 {
            let off = timed_writes(&mut plain, round, 100);
            (off, timed_writes(&mut syncing, round, 100))
        } else {
            let on = timed_writes(&mut syncing, round, 100);
            (timed_writes(&mut plain, round, 100), on)
        };
        adds.push(on.0 as f64 / off.0.max(1) as f64);
        edits.push(on.1 as f64 / off.1.max(1) as f64);
    }
    let (add, edit) = (median(adds.clone()), median(edits.clone()));
    assert!(
        add < 3.0 && edit < 3.0,
        "sync on / sync off, median of 31: adds {add:.2}, edits {edit:.2}\nadds {adds:.2?}\nedits {edits:.2?}"
    );
}
