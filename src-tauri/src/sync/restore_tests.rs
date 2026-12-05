//! Restoring a backup, a replaced vault or a copy from an update with sync on (ticket 12): two Macs with
//! real vault folders, the fake cloud and the stand-in engine from `transport_tests`. The restore runs as in
//! the app: `Vault::finish_restore` swaps and locks, the unlock opens the restored vault, and the worker's
//! step takes in the whole zone that the stand-in engine fetches again.

use std::{fs, path::PathBuf};

use rusqlite::Connection;

use super::{
    fake_cloud::FakeCloud,
    folder::Folder,
    keyring::{self, Me},
    keys::FIRST_GENERATION,
    merge_tests::{add, edit, synced, value},
    restore,
    transport_tests::Engine,
    worker::{Link, Stepped},
};
use crate::{
    records, row,
    vault::{
        Vault,
        backup::{
            Kind,
            tests::{backed_up, quiet},
        },
    },
};

const GOOD: &str = "orchard teacup sunday";

struct Mac {
    vault: Vault,
    link: Link,
    engine: Engine,
    dir: tempfile::TempDir,
}

impl Mac {
    fn new(cloud: &FakeCloud, dir: tempfile::TempDir, name: &str) -> Self {
        let root = dir.path().join("app");
        let mut vault = Vault::new(root.clone()).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        let keys = vault.sync_keys(FIRST_GENERATION).unwrap();
        let link = Link::new(Folder::new(root.join("sync")));
        let db = vault.require_open_mut().unwrap();
        link.turn_on(db, &keys).unwrap();
        keyring::enter(db, || Me { name: name.into(), platform: "mac".into() }).unwrap();
        let engine = Engine::new(cloud, &keys);
        Self { vault, link, engine, dir }
    }

    fn db(&mut self) -> &mut Connection {
        self.vault.require_open_mut().unwrap()
    }

    fn step(&mut self) -> Stepped {
        let keys = self.vault.sync_keys(FIRST_GENERATION).unwrap();
        let stepped = self.link.step(self.vault.require_open_mut().unwrap(), &keys, false).unwrap();
        self.engine.queue(&self.link);
        stepped
    }

    fn round(&mut self) -> bool {
        let mut restored = self.step().restored;
        self.engine.send(&self.link);
        self.engine.pull(&self.link);
        restored |= self.step().restored;
        self.engine.send(&self.link);
        restored
    }

    fn customer(&mut self, name: &str) -> String {
        add(self.db(), "customer", row! { "name" => name })
    }

    fn names(&mut self) -> Vec<String> {
        let mut query =
            self.db().prepare("SELECT name FROM customer WHERE deleted_at IS NULL ORDER BY name").unwrap();
        query.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    fn backup(&self) -> PathBuf {
        backed_up(self.dir.path(), &self.vault, Kind::Manual, crate::vault::attempts::now()).path
    }

    /// Restores a backup file as the Restore page does, then unlocks the restored vault.
    fn restore(&mut self, path: &std::path::Path) {
        let (ready, _) = self.vault.open_backup(path, GOOD).unwrap().prepare(&quiet()).unwrap();
        self.vault.finish_restore(ready).unwrap();
        assert!(self.vault.require_open().is_err(), "a restore locks the vault");
        self.vault.unlock_passphrase(GOOD).unwrap();
    }

    fn dirty(&mut self) -> u64 {
        records::count(self.db(), "SELECT count(*) FROM sync_row WHERE dirty = 1", []).unwrap()
    }
}

/// Two Macs that hold one vault: B's folder is a copy of A's from before sync was turned on.
fn two(made: impl FnOnce(&mut Vault)) -> (FakeCloud, Mac, Mac) {
    let cloud = FakeCloud::new();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    {
        let mut vault = Vault::new(dir_a.path().join("app")).unwrap();
        vault.create(GOOD).unwrap();
        made(&mut vault);
        vault.lock();
    }
    copy_dir(&dir_a.path().join("app"), &dir_b.path().join("app"));
    (cloud.clone(), Mac::new(&cloud, dir_a, "Studio"), Mac::new(&cloud, dir_b, "Laptop"))
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..4 {
        a.round();
        b.round();
    }
    for mac in [&mut *a, &mut *b] {
        assert_eq!(mac.dirty(), 0, "every row was sent and acknowledged");
    }
    assert_eq!(synced(a.db()), synced(b.db()));
}

#[test]
fn a_restored_backup_keeps_a_customer_added_on_the_other_mac_and_undoes_as_one_batch() {
    let (_cloud, mut a, mut b) = two(|_| {});
    let ann = a.customer("Ann");
    edit(a.db(), "customer", &ann, row! { "phone" => "555 0100" });
    settle(&mut a, &mut b);
    // Three days ago: the backup.
    let backup = a.backup();
    // Since then: A changed Ann's phone, and B added Bo yesterday and changed Ann's email.
    edit(a.db(), "customer", &ann, row! { "phone" => "555 0200" });
    settle(&mut a, &mut b);
    let bo = b.customer("Bo");
    edit(b.db(), "customer", &ann, row! { "email" => "ann@example.org" });
    settle(&mut a, &mut b);

    a.restore(&backup);
    assert!(a.link.transport(true).restoring);
    // Before the whole zone is in, nothing goes out: the restored vault's old copies wait.
    assert!(!a.step().restored);
    assert_eq!(a.engine.send(&a.link), 0);
    assert!(a.round(), "the stand-in engine fetches the whole zone, and the restore finishes");
    assert!(!a.link.transport(true).restoring);
    settle(&mut a, &mut b);

    // Both Macs have the customer B added, and Ann as the backup had her.
    for mac in [&mut a, &mut b] {
        assert_eq!(mac.names(), ["Ann", "Bo"]);
        assert_eq!(value(mac.db(), "customer", &ann, "phone"), "555 0100");
        assert_eq!(value(mac.db(), "customer", &ann, "email"), serde_json::Value::Null);
    }
    let shown = restore::take(a.db()).unwrap().expect("the page hears about the restore once");
    assert_eq!(
        (shown.label.as_str(), shown.kept, shown.restamped, shown.undoable),
        (restore::BACKUP, 1, 1, true)
    );
    assert_eq!(restore::take(a.db()).unwrap(), None);

    // One undo puts back what the restore went back over, on both Macs, and keeps Bo.
    records::undo(a.db(), &shown.batch).unwrap();
    settle(&mut a, &mut b);
    for mac in [&mut a, &mut b] {
        assert_eq!(mac.names(), ["Ann", "Bo"]);
        assert_eq!(value(mac.db(), "customer", &ann, "phone"), "555 0200");
        assert_eq!(value(mac.db(), "customer", &ann, "email"), "ann@example.org");
    }
    assert_eq!(value(a.db(), "customer", &bo, "name"), "Bo");
}

#[test]
fn going_back_to_the_replaced_vault_brings_its_values_back_and_keeps_later_rows() {
    let (_cloud, mut a, mut b) = two(|_| {});
    let ann = a.customer("Ann");
    settle(&mut a, &mut b);
    let backup = a.backup();
    edit(a.db(), "customer", &ann, row! { "phone" => "555 0300" });
    settle(&mut a, &mut b);
    a.restore(&backup);
    a.round();
    settle(&mut a, &mut b);
    assert_eq!(value(b.db(), "customer", &ann, "phone"), serde_json::Value::Null);
    let _ = restore::take(a.db()).unwrap();
    // B adds a customer while A holds the restored vault.
    b.customer("Cy");
    settle(&mut a, &mut b);

    let id = a.vault.replaced().unwrap()[0].id().to_owned();
    a.vault.return_replaced(&id, GOOD).unwrap();
    a.vault.unlock_passphrase(GOOD).unwrap();
    assert!(a.round());
    settle(&mut a, &mut b);
    for mac in [&mut a, &mut b] {
        assert_eq!(mac.names(), ["Ann", "Cy"]);
        assert_eq!(value(mac.db(), "customer", &ann, "phone"), "555 0300");
    }
    assert_eq!(restore::take(a.db()).unwrap().map(|r| r.label), Some(restore::REPLACED.to_owned()));
}

#[test]
fn a_backup_from_before_sync_was_on_takes_new_clocks_and_sends_rows_icloud_never_had() {
    let mut backup = None;
    let mut dee = String::new();
    let (_cloud, mut a, mut b) = two(|vault| {
        let db = vault.require_open_mut().unwrap();
        add(db, "customer", row! { "name" => "Ann" });
        dee = add(db, "customer", row! { "name" => "Dee" });
        let out = tempfile::tempdir().unwrap().keep();
        backup = Some(backed_up(&out, vault, Kind::Manual, 1).path);
        // Removed for good before sync was on: iCloud never hears of Dee.
        let batch = records::Batch::begin(vault.require_open_mut().unwrap(), "Delete").unwrap();
        batch.trash("customer", &dee).unwrap();
        let deleted = batch.id.clone();
        batch.commit(None).unwrap();
        records::purge(vault.require_open_mut().unwrap(), &deleted).unwrap();
    });
    settle(&mut a, &mut b);
    let bo = b.customer("Bo");
    settle(&mut a, &mut b);
    let device = super::device_id(a.db()).unwrap();

    a.restore(backup.as_ref().unwrap());
    assert!(!super::enabled(a.db()).unwrap(), "the backup is from before sync was on");
    a.round();
    assert!(super::enabled(a.db()).unwrap());
    assert_ne!(super::device_id(a.db()).unwrap(), device, "a restored copy takes its own device id");
    settle(&mut a, &mut b);
    for mac in [&mut a, &mut b] {
        assert_eq!(mac.names(), ["Ann", "Bo", "Dee"]);
    }
    assert_eq!(value(a.db(), "customer", &bo, "name"), "Bo");
    assert_eq!(value(b.db(), "customer", &dee, "name"), "Dee");
}

#[test]
fn a_backup_of_another_vault_stops_sync_here_and_sends_nothing() {
    let (_cloud, mut a, mut b) = two(|_| {});
    a.customer("Ann");
    settle(&mut a, &mut b);
    let other = {
        let dir = tempfile::tempdir().unwrap().keep();
        let mut vault = Vault::new(dir.join("app")).unwrap();
        vault.create(GOOD).unwrap();
        add(vault.require_open_mut().unwrap(), "customer", row! { "name" => "Zed" });
        backed_up(&dir, &vault, Kind::Manual, 1).path
    };
    a.restore(&other);
    a.step();
    assert_eq!(a.engine.send(&a.link), 0);
    assert!(!a.link.on());
    assert_eq!(a.link.folder.config(), None);
    assert_eq!(a.link.transport(true).problem.as_deref(), Some("other_vault"));
    assert!(!restore::pending(&a.link.folder));
    b.round();
    assert_eq!(b.names(), ["Ann"]);
}

#[test]
fn a_swap_on_a_mac_with_sync_off_leaves_no_trace() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = Vault::new(dir.path().join("app")).unwrap();
    vault.create(GOOD).unwrap();
    add(vault.require_open_mut().unwrap(), "customer", row! { "name" => "Ann" });
    let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
    let (ready, _) = vault.open_backup(&made.path, GOOD).unwrap().prepare(&quiet()).unwrap();
    vault.finish_restore(ready).unwrap();
    assert!(!dir.path().join("app").join("sync").exists(), "nothing is written for sync");
}

#[test]
fn the_customer_history_names_the_mac_a_change_came_from() {
    let (_cloud, mut a, mut b) = two(|_| {});
    let ann = a.customer("Ann");
    settle(&mut a, &mut b);
    edit(a.db(), "customer", &ann, row! { "phone" => "555 0400" });
    settle(&mut a, &mut b);
    let timeline = serde_json::to_value(records::timeline::timeline(b.db(), &ann).unwrap()).unwrap();
    let changes: Vec<&str> = timeline
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "changes")
        .map(|e| e["title"].as_str().unwrap())
        .collect();
    assert_eq!(changes, ["From Studio: Edit customer"]);
    let label: String = b
        .db()
        .query_row("SELECT label FROM change WHERE row_id = ?1 AND action = 'update'", [&ann], |r| r.get(0))
        .unwrap();
    assert_eq!(label, "From Studio: Edit customer");
}

#[test]
fn the_restore_migration_is_additive_and_idempotent() {
    let db = crate::vault::db::memory();
    db.execute_batch(restore::MIGRATION).unwrap();
    db.execute_batch(restore::MIGRATION).unwrap();
    assert_eq!(restore::active(&db).unwrap(), None);
    assert_eq!(restore::take(&db).unwrap(), None);
}

#[test]
fn a_crash_in_the_middle_of_the_restore_loses_nothing_and_still_undoes_as_one_batch() {
    for commits in 0..4 {
        let (_cloud, mut a, mut b) = two(|_| {});
        let ann = a.customer("Ann");
        let cy = a.customer("Cy");
        settle(&mut a, &mut b);
        let backup = a.backup();
        edit(a.db(), "customer", &ann, row! { "phone" => "555 0500" });
        edit(a.db(), "customer", &cy, row! { "phone" => "555 0600" });
        b.customer("Bo");
        settle(&mut a, &mut b);
        a.restore(&backup);
        a.engine.pull(&a.link);
        super::apply::crash::arm(Some(commits));
        let keys = a.vault.sync_keys(FIRST_GENERATION).unwrap();
        let crashed = a.link.step(a.vault.require_open_mut().unwrap(), &keys, false);
        super::apply::crash::arm(None);
        assert!(crashed.is_err() || commits > 0, "{commits}");
        // The app starts again: the vault opens, and the worker carries on with the same restore.
        a.vault.lock();
        a.vault.unlock_passphrase(GOOD).unwrap();
        a.round();
        settle(&mut a, &mut b);
        for mac in [&mut a, &mut b] {
            assert_eq!(mac.names(), ["Ann", "Bo", "Cy"], "{commits}");
            assert_eq!(value(mac.db(), "customer", &ann, "phone"), serde_json::Value::Null, "{commits}");
        }
        let shown = restore::take(a.db()).unwrap().unwrap();
        assert_eq!((shown.kept, shown.restamped), (1, 2), "{commits}");
        // The restore finished after the restart, so one undo still takes all of it back.
        records::undo(a.db(), &shown.batch).unwrap();
        assert_eq!(value(a.db(), "customer", &ann, "phone"), "555 0500", "{commits}");
        assert_eq!(value(a.db(), "customer", &cy, "phone"), "555 0600", "{commits}");
    }
}

/// An SSN changed on another Mac after the backup goes back to the backup's value, like any field, and the
/// undo of the restore puts the newer one back on both Macs. Protected values sit outside the history's
/// images, so the restore keeps their sealed bytes for the undo, as a protected save does.
#[test]
fn undoing_a_restore_brings_back_an_ssn_changed_on_the_other_mac() {
    use crate::records::protected::{self, Field};
    const OLD: &str = "234-56-7890";
    const NEW: &str = "345-67-8901";
    let ssn = |mac: &mut Mac, customer: &str| -> String {
        let key = mac.vault.field_from_passphrase(GOOD).unwrap();
        let sealer = mac.vault.sealer().unwrap();
        protected::open(mac.db(), &sealer, &key, customer, Field::Ssn).unwrap().to_string()
    };
    let (_cloud, mut a, mut b) = two(|_| {});
    let ann = a.customer("Ann");
    let sealer = a.vault.sealer().unwrap();
    protected::save(a.db(), &sealer, &ann, Field::Ssn, Some(OLD)).unwrap();
    settle(&mut a, &mut b);
    let sealer = b.vault.sealer().unwrap();
    // Bo's SSN changes alone. Ann's changes with her phone, in either order, so her customer row is kept by
    // the restore too and undo meets both.
    let bo = b.customer("Bo");
    protected::save(b.db(), &sealer, &bo, Field::Ssn, Some(OLD)).unwrap();
    settle(&mut a, &mut b);
    let backup = a.backup();
    edit(b.db(), "customer", &ann, row! { "phone" => "555 0700" });
    protected::save(b.db(), &sealer, &ann, Field::Ssn, Some(NEW)).unwrap();
    protected::save(b.db(), &sealer, &bo, Field::Ssn, Some(NEW)).unwrap();
    settle(&mut a, &mut b);
    assert_eq!(ssn(&mut a, &ann), NEW.replace('-', ""));

    a.restore(&backup);
    assert!(a.round());
    settle(&mut a, &mut b);
    for mac in [&mut a, &mut b] {
        assert_eq!(ssn(mac, &ann), OLD.replace('-', ""), "the restore went back to the backup's SSN");
        assert_eq!(ssn(mac, &bo), OLD.replace('-', ""));
        assert_eq!(value(mac.db(), "customer", &ann, "phone"), serde_json::Value::Null);
    }
    let shown = restore::take(a.db()).unwrap().unwrap();
    assert!(shown.undoable);
    // One history row per customer: Ann's names the phone she got back, Bo's names his SSN.
    let rows: Vec<(String, String)> = {
        let db = a.db();
        let mut query = db
            .prepare(
                "SELECT row_id, fields FROM change WHERE batch = ?1 AND tbl = 'customer' ORDER BY row_id",
            )
            .unwrap();
        query
            .query_map([&shown.batch], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let mut expected = vec![(ann.clone(), r#"["phone"]"#.to_owned()), (bo.clone(), r#"["ssn"]"#.to_owned())];
    expected.sort();
    assert_eq!(rows, expected);
    records::undo(a.db(), &shown.batch).unwrap();
    settle(&mut a, &mut b);
    for mac in [&mut a, &mut b] {
        assert_eq!(ssn(mac, &ann), NEW.replace('-', ""), "undo brings back the SSN from the other Mac");
        assert_eq!(ssn(mac, &bo), NEW.replace('-', ""));
        assert_eq!(value(mac.db(), "customer", &ann, "phone"), "555 0700");
    }
}
