//! Trash, purge tombstones and restore across devices (ticket 06), between replicas that sync through the
//! fake cloud.

use rusqlite::Connection;

use super::{
    commands,
    fake_cloud::{FakeCloud, Replica, settle},
    keys::Zone,
    merge_tests::{add, assert_same, customer, edit, everything, pair, value},
    record::{self, Record},
    repair,
};
use crate::{
    error::AppError,
    records::{self, customers, trash},
    row,
    vault::{Vault, attempts::now, db},
};

const DAY: i64 = 24 * 60 * 60;

/// `PRAGMA foreign_key_check` finds nothing.
pub(super) fn keys_hold(db: &Connection) {
    let broken = db.prepare("PRAGMA foreign_key_check").unwrap().query([]).unwrap().next().unwrap().is_some();
    assert!(!broken, "a foreign key is broken");
}

fn trashed(db: &Connection, table: &str, id: &str) -> Option<String> {
    records::image(db, table, id).unwrap()["deleted_batch"].as_str().map(str::to_owned)
}

fn gone(db: &Connection, table: &str, id: &str) -> bool {
    records::image(db, table, id) == Err(AppError::NotFound)
}

fn policy(db: &mut Connection, customer: &str) -> String {
    add(
        db,
        "policy",
        row! { "customer_id" => customer, "plan_name" => "Gold", "plan_type" => "MA", "carrier" => "Acme" },
    )
}

fn trash_one(db: &mut Connection, table: &str, id: &str) -> String {
    let batch = records::Batch::begin(db, "Delete").unwrap();
    batch.trash(table, id).unwrap();
    batch.commit(None).unwrap().batch
}

/// Sends A first and B second, or the other way round, then lets both settle.
fn meet(a: &mut Replica, b: &mut Replica, a_first: bool) {
    if a_first {
        a.push().unwrap();
        b.push().unwrap();
    } else {
        b.push().unwrap();
        a.push().unwrap();
    }
    settle(&mut [a, b]);
}

/// The record the cloud holds for a row, opened.
fn in_cloud(replica: &Replica, table: &str, id: &str) -> Record {
    let zone = replica.keys.zone_name(Zone::Data);
    let name = replica.keys.record_name(table, id);
    let stored = replica.cloud.get(&zone, &name).unwrap();
    record::open(&replica.keys, &zone, &name, &stored.bytes).unwrap()
}

#[test]
fn a_customer_trashed_on_one_device_and_renamed_offline_on_the_other_stays_in_trash_with_the_new_name() {
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let id = customer(&mut a);
        settle(&mut [&mut a, &mut b]);
        let batch = customers::delete(&mut a.db, &id).unwrap().batch;
        edit(&mut b.db, "customer", &id, row! { "name" => "Ada Fenn" });
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            assert_eq!(
                trashed(&replica.db, "customer", &id).as_deref(),
                Some(batch.as_str()),
                "{}",
                replica.name
            );
            assert_eq!(value(&replica.db, "customer", &id, "name"), "Ada Fenn", "{}", replica.name);
            keys_hold(&replica.db);
        }
        assert_same(&a, &b);
    }
}

#[test]
fn a_policy_added_offline_to_a_customer_trashed_elsewhere_joins_its_batch_and_comes_back_with_it() {
    for (a_first, restore_on_a) in [(true, true), (true, false), (false, true), (false, false)] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let id = customer(&mut a);
        settle(&mut [&mut a, &mut b]);
        let batch = customers::delete(&mut a.db, &id).unwrap().batch;
        let sold = policy(&mut b.db, &id);
        // Both send before either hears from the other, so each device finds the policy under a trashed owner.
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            let name = &replica.name;
            assert_eq!(trashed(&replica.db, "policy", &sold).as_deref(), Some(batch.as_str()), "{name}");
            assert_eq!(
                value(&replica.db, "policy", &sold, "deleted_at"),
                value(&replica.db, "customer", &id, "deleted_at"),
                "{name}: the policy takes its owner's time in Trash"
            );
            let notices = commands::status(&replica.db).unwrap().notices;
            assert!(
                notices.iter().any(|n| n.kind == repair::kinds::TRASHED_WITH_OWNER
                    && n.table == "policy"
                    && n.row_id == sold
                    && n.other.as_deref() == Some(format!("customer/{id}").as_str())),
                "{name}: {notices:?}"
            );
            // Trash shows one entry for the batch, with the policy among its parts.
            let items = serde_json::to_value(trash::list(&replica.db, now() as i64).unwrap()).unwrap();
            let items = items.as_array().unwrap();
            assert_eq!(items.len(), 1, "{name}: {items:?}");
            assert_eq!(items[0]["id"], batch.as_str());
        }
        assert_same(&a, &b);
        let restorer = if restore_on_a { &mut a } else { &mut b };
        records::restore(&mut restorer.db, &batch).unwrap();
        settle(&mut [&mut a, &mut b]);
        for replica in [&a, &b] {
            assert!(trashed(&replica.db, "customer", &id).is_none(), "{}", replica.name);
            assert!(trashed(&replica.db, "policy", &sold).is_none(), "{}", replica.name);
            keys_hold(&replica.db);
        }
        assert_same(&a, &b);
    }
}

#[test]
fn an_expiry_purge_loses_to_a_restore_made_offline_on_another_device() {
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let id = customer(&mut a);
        let sold = policy(&mut a.db, &id);
        settle(&mut [&mut a, &mut b]);
        let batch = customers::delete(&mut a.db, &id).unwrap().batch;
        settle(&mut [&mut a, &mut b]);
        // Offline: B restores, and A's 30 days run out.
        records::restore(&mut b.db, &batch).unwrap();
        trash::purge_expired(&mut a.db, now() as i64 + 31 * DAY).unwrap();
        assert!(gone(&a.db, "customer", &id) && gone(&a.db, "policy", &sold));
        let stone = super::tombstone(&a.db, "customer", &id).unwrap().unwrap();
        assert!(!stone.passphrase);
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            let name = &replica.name;
            assert!(trashed(&replica.db, "customer", &id).is_none(), "{name}, A first: {a_first}");
            assert!(trashed(&replica.db, "policy", &sold).is_none(), "{name}, A first: {a_first}");
            assert_eq!(value(&replica.db, "customer", &id, "name"), "Ada Lark");
            keys_hold(&replica.db);
        }
        assert_same(&a, &b);
        assert!(in_cloud(&a, "customer", &id).tombstone.is_none(), "the cloud holds the row again");
    }
}

#[test]
fn two_devices_that_both_expire_a_batch_keep_it_purged() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    settle(&mut [&mut a, &mut b]);
    customers::delete(&mut a.db, &id).unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&mut a, &mut b] {
        trash::purge_expired(&mut replica.db, now() as i64 + 31 * DAY).unwrap();
    }
    settle(&mut [&mut a, &mut b]);
    assert!(gone(&a.db, "customer", &id) && gone(&b.db, "customer", &id));
    assert!(in_cloud(&a, "customer", &id).tombstone.is_some());
    assert_same(&a, &b);
}

#[test]
fn a_passphrase_purge_wins_over_an_offline_restore_and_edit_and_no_change_image_keeps_the_data() {
    const SECRET: &str = "Zebulon Quarry";
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let id = customer(&mut a);
        let sold = policy(&mut a.db, &id);
        settle(&mut [&mut a, &mut b]);
        let batch = customers::delete(&mut a.db, &id).unwrap().batch;
        settle(&mut [&mut a, &mut b]);
        // Offline: B brings it back and renames it; A purges it with the passphrase.
        records::restore(&mut b.db, &batch).unwrap();
        edit(&mut b.db, "customer", &id, row! { "name" => SECRET });
        records::purge_as(&mut a.db, &batch, true).unwrap();
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            let name = &replica.name;
            assert!(
                gone(&replica.db, "customer", &id) && gone(&replica.db, "policy", &sold),
                "{name}, A first: {a_first}"
            );
            assert!(super::tombstone(&replica.db, "customer", &id).unwrap().unwrap().passphrase, "{name}");
            let kept = records::count(
                &replica.db,
                "SELECT count(*) FROM change WHERE before IS NOT NULL AND row_id IN (?1, ?2)
                    OR instr(coalesce(before, '') || coalesce(after, '') || label, ?3) > 0",
                [&id, &sold, SECRET],
            )
            .unwrap();
            assert_eq!(kept, 0, "{name}: a change row still holds the purged data");
            assert!(super::dirty(&replica.db).unwrap().is_empty(), "{name}");
            keys_hold(&replica.db);
        }
        assert_same(&a, &b);
        let stone = in_cloud(&a, "customer", &id).tombstone.unwrap();
        assert!(stone.passphrase);
    }
}

#[test]
fn a_passphrase_purge_also_removes_a_child_added_offline_elsewhere() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    settle(&mut [&mut a, &mut b]);
    let batch = customers::delete(&mut a.db, &id).unwrap().batch;
    records::purge_as(&mut a.db, &batch, true).unwrap();
    let task =
        add(&mut b.db, "task", row! { "title" => "Call", "due_date" => "2026-12-01", "customer_id" => id });
    let sold = policy(&mut b.db, &id);
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        assert!(gone(&replica.db, "customer", &id) && gone(&replica.db, "policy", &sold), "{}", replica.name);
        assert!(
            value(&replica.db, "task", &task, "customer_id").is_null(),
            "{}: the task stays, unlinked",
            replica.name
        );
        keys_hold(&replica.db);
    }
    assert!(commands::status(&a.db).unwrap().parked.is_empty());
    assert_same(&a, &b);
}

#[test]
fn a_purged_document_notes_its_file_for_removal_on_every_device() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let document = add(&mut a.db, "document", row! { "name" => "scan" });
    a.db.execute(
        "INSERT INTO document_version VALUES ('v1', ?1, 'file-one', x'00', 1, 'h', 'm', 0)",
        [&document],
    )
    .unwrap();
    settle(&mut [&mut a, &mut b]);
    assert_eq!(value(&b.db, "document", &document, "name"), "scan");
    let batch = trash_one(&mut a.db, "document", &document);
    records::purge_as(&mut a.db, &batch, true).unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        assert!(gone(&replica.db, "document", &document), "{}", replica.name);
        let noted = records::count(
            &replica.db,
            "SELECT count(*) FROM setting WHERE name = 'purged_file:file-one'",
            [],
        )
        .unwrap();
        assert_eq!(noted, 1, "{}", replica.name);
    }
}

#[test]
fn a_tombstone_for_a_row_this_device_never_had_changes_nothing() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    let batch = customers::delete(&mut a.db, &id).unwrap().batch;
    records::purge_as(&mut a.db, &batch, true).unwrap();
    let stone = a.record("customer", &id).unwrap();
    assert!(stone.tombstone.as_ref().is_some_and(|t| t.passphrase));
    let before = everything(&b.db);
    let applied = b.apply(vec![stone.clone()]).unwrap();
    assert_eq!((applied.changed, applied.purged, applied.parked), (0, 0, 0));
    assert_eq!(everything(&b.db), before);
    // Expiry tombstones too.
    let other = customer(&mut a);
    let batch = customers::delete(&mut a.db, &other).unwrap().batch;
    trash::purge_expired(&mut a.db, now() as i64 + 31 * DAY).unwrap();
    assert!(a.record("customer", &other).unwrap().tombstone.is_some_and(|t| !t.passphrase), "{batch}");
    b.apply(vec![a.record("customer", &other).unwrap()]).unwrap();
    assert_eq!(everything(&b.db), before);
}

#[test]
fn the_passphrase_purge_of_the_app_leaves_a_passphrase_tombstone_and_expiry_does_not() {
    const PHRASE: &str = "orchard teacup sunday";
    let dir = tempfile::tempdir().unwrap();
    let mut vault = Vault::new(dir.path().to_owned()).unwrap();
    vault.create(PHRASE).unwrap();
    let db = vault.require_open_mut().unwrap();
    super::enable(db).unwrap();
    let first = add(db, "customer", row! { "name" => "Ann" });
    let second = add(db, "customer", row! { "name" => "Bea" });
    let early = trash_one(db, "customer", &first);
    trash_one(db, "customer", &second);
    assert_eq!(vault.purge(vec![early], PHRASE), Ok(0));
    let db = vault.require_open_mut().unwrap();
    trash::purge_expired(db, now() as i64 + 31 * DAY).unwrap();
    let flag = |id: &str| Record::read(db, "customer", id).unwrap().unwrap().tombstone.unwrap().passphrase;
    assert!(flag(&first));
    assert!(!flag(&second));
}

#[test]
fn with_sync_off_a_purge_keeps_no_tombstone() {
    let mut vault = db::memory();
    let id = add(&mut vault, "customer", row! { "name" => "Ann" });
    let batch = trash_one(&mut vault, "customer", &id);
    records::purge_as(&mut vault, &batch, true).unwrap();
    assert_eq!(records::count(&vault, "SELECT count(*) FROM sync_tombstone", []).unwrap(), 0);
    assert_eq!(records::count(&vault, "SELECT count(*) FROM sync_row", []).unwrap(), 0);
}

#[test]
fn the_trash_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let key = crate::vault::crypto::Key::random();
    db::make_before(&path, &key, super::TRASH);
    let opened = db::open(&path, &key).unwrap();
    let name: String =
        opened.query_row("SELECT name FROM customer WHERE id = 'c'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Ada Lark");
    assert!(!super::enabled(&opened).unwrap(), "sync stays off");
    let before = everything(&opened);
    opened.execute_batch(super::TRASH).unwrap();
    assert_eq!(everything(&opened), before);
    assert!(commands::status(&opened).unwrap().notices.is_empty());
    db::close(opened).unwrap();
}
