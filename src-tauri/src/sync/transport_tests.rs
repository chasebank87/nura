//! The transport between devices, end to end, with a stand-in for the CloudKit sync engine that does what
//! `swift/shared/Sync.swift` does: it reads the outbox, saves to the fake cloud with each record's last
//! server tag (its system fields), and reports back through the same `Link` callbacks. Everything Rust
//! does runs as in the app: the outbox, the inbox, the worker's step, `turn_on` and the lock flush.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;

use super::{
    fake_cloud::{FakeCloud, Saved, shared_keys},
    folder::Folder,
    keys::{FIRST_GENERATION, SyncKeys, Zone},
    merge_tests::{add, edit, synced, value},
    outbox::{self, MAX_BYTES, MAX_RECORDS},
    record::{self, ZoneHeader},
    worker::{Link, event},
};
use crate::{records, row, vault::crypto::Key};

/// What the CloudKit sync engine keeps on one device: the pending saves, each record's server tag and the change token.
pub(super) struct Engine {
    cloud: FakeCloud,
    zone: String,
    pending: BTreeSet<String>,
    tags: BTreeMap<String, u64>,
    token: u64,
    online: bool,
    /// The size of each send, in records and bytes.
    sends: Vec<(usize, usize)>,
}

impl Engine {
    pub(super) fn new(cloud: &FakeCloud, keys: &SyncKeys) -> Self {
        Self {
            cloud: cloud.clone(),
            zone: keys.zone_name(Zone::Data),
            pending: BTreeSet::new(),
            tags: BTreeMap::new(),
            token: 0,
            online: true,
            sends: vec![],
        }
    }

    /// `ns_sync_queue`: every outbox record becomes a pending save.
    pub(super) fn queue(&mut self, link: &Link) {
        self.pending.extend(Folder::names(&link.folder.outbox()));
    }

    /// The data zone this engine sends to.
    pub(super) fn zone(&self) -> &str {
        &self.zone
    }

    /// A zone this device read before and that is gone now, as `Sync.swift` reports it: a send or a fetch
    /// finds it missing and the zone isn't made again.
    fn gone(&self, link: &Link) -> bool {
        let gone = self.token > 0 && self.cloud.zone_gone(&self.zone);
        if gone {
            link.on_event(event::ZONE_GONE, event::ZONE_DELETED);
        }
        gone
    }

    /// `sendChanges`: batches as `nextRecordZoneChangeBatch` builds them, saved one batch at a time.
    pub(super) fn send(&mut self, link: &Link) -> usize {
        if !self.online || self.gone(link) {
            return 0;
        }
        let mut saved = 0;
        loop {
            let mut batch: Vec<(String, Vec<u8>)> = vec![];
            let mut size = 0;
            for name in self.pending.clone() {
                let Ok(bytes) = std::fs::read(link.folder.outbox().join(&name)) else {
                    self.pending.remove(&name);
                    continue;
                };
                if !outbox::fits(batch.len(), size, bytes.len()) {
                    break;
                }
                size += bytes.len();
                batch.push((name, bytes));
            }
            if batch.is_empty() {
                return saved;
            }
            self.sends.push((batch.len(), size));
            for (name, bytes) in batch {
                self.pending.remove(&name);
                match self.cloud.save(&self.zone, &name, bytes.clone(), self.tags.get(&name).copied()) {
                    Saved::Done(tag) => {
                        self.tags.insert(name.clone(), tag);
                        link.on_sent(&name, &bytes);
                        saved += 1;
                    }
                    Saved::Conflict(server) => {
                        self.tags.insert(name.clone(), server.tag);
                        assert!(link.on_fetched(&name, &server.bytes));
                        link.on_conflict(&name);
                    }
                }
            }
            link.on_event(event::SENT, 0);
        }
    }

    /// `fetchChanges`: every change since the token goes to the inbox.
    pub(super) fn pull(&mut self, link: &Link) -> usize {
        if !self.online || self.gone(link) {
            return 0;
        }
        // After a restore, Rust asks for the whole zone again, this device's own saves included.
        let asked = link.folder.root().join(super::restore::REFETCH);
        let refetch = std::fs::read(&asked).ok();
        let since = if refetch.is_some() { 0 } else { self.token };
        let (changes, token) = self.cloud.changes_since(&self.zone, since);
        let mut got = 0;
        for (name, stored) in &changes {
            // This device's own save, coming back: Swift skips a record whose tag it saved.
            if refetch.is_none() && self.tags.get(name) == Some(&stored.tag) {
                continue;
            }
            assert!(link.on_fetched(name, &stored.bytes));
            self.tags.insert(name.clone(), stored.tag);
            got += 1;
        }
        self.token = token;
        if refetch.is_some() && std::fs::read(&asked).ok() == refetch {
            std::fs::remove_file(&asked).unwrap();
        }
        link.on_event(event::FETCHED, 0);
        got
    }
}

/// One Mac: its vault, its sync folder and its engine.
struct Mac {
    db: Connection,
    keys: SyncKeys,
    link: Link,
    engine: Engine,
    _dir: tempfile::TempDir,
}

impl Mac {
    fn new(cloud: &FakeCloud, identity: &(Key, String)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::vault::db::memory();
        let keys = SyncKeys::derive(&identity.0, &identity.1, FIRST_GENERATION);
        let link = Link::new(Folder::new(dir.path().join("sync")));
        link.turn_on(&mut db, &keys).unwrap();
        let engine = Engine::new(cloud, &keys);
        Self { db, keys, link, engine, _dir: dir }
    }

    /// One pass of the worker while the vault is unlocked, then what Swift does when told.
    fn step(&mut self) -> super::worker::Stepped {
        let stepped = self.link.step(&mut self.db, &self.keys, false).unwrap();
        self.engine.queue(&self.link);
        stepped
    }

    /// What one 60-second round does with both unlocked: seal, send, fetch, apply.
    fn round(&mut self) {
        self.step();
        self.engine.send(&self.link);
        self.engine.pull(&self.link);
        self.step();
        self.engine.send(&self.link);
    }

    fn dirty(&self) -> u64 {
        records::count(&self.db, "SELECT count(*) FROM sync_row WHERE dirty = 1", []).unwrap()
    }
}

fn two() -> (FakeCloud, Mac, Mac) {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let (a, b) = (Mac::new(&cloud, &identity), Mac::new(&cloud, &identity));
    (cloud, a, b)
}

fn customer(db: &mut Connection, name: &str) -> String {
    add(db, "customer", row! { "name" => name })
}

/// Both Macs send their first upload and fetch each other's, until nothing is left to send.
fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..6 {
        a.round();
        b.round();
    }
    for mac in [&mut *a, &mut *b] {
        mac.engine.pull(&mac.link);
        mac.step();
        assert_eq!(mac.engine.send(&mac.link), 0, "a settled Mac has nothing left to send");
        assert_eq!(mac.dirty(), 0, "every row was sent and acknowledged");
    }
    assert_eq!(synced(&a.db), synced(&b.db));
}

#[test]
fn turning_sync_on_gives_a_copied_vault_its_own_device_id_and_queues_the_header_and_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = crate::vault::db::memory();
    customer(&mut db, "Ann");
    let before = super::device_id(&db).unwrap();
    let identity = shared_keys();
    let keys = SyncKeys::derive(&identity.0, &identity.1, FIRST_GENERATION);
    let link = Link::new(Folder::new(dir.path().join("sync")));
    assert!(!link.on());
    let config = link.turn_on(&mut db, &keys).unwrap();
    assert_ne!(super::device_id(&db).unwrap(), before, "two copies of one vault must not share an id");
    assert_eq!(config.data_zone, keys.zone_name(Zone::Data));
    assert_eq!(link.folder.config(), Some(config));
    assert!(link.on() && super::enabled(&db).unwrap());
    let outbox = Folder::names(&link.folder.outbox());
    assert_eq!(outbox, [keys.header_name()], "the zone header waits; rows are sealed by the worker");
    let stepped = link.step(&mut db, &keys, true).unwrap();
    assert!(stepped.queued > 1, "the customer and the built-in types");
    assert!(Folder::names(&link.folder.outbox()).contains(&keys.record_name("customer", &value_id(&db))));
    // A second step seals nothing again.
    assert_eq!(link.step(&mut db, &keys, false).unwrap().queued, 0);
    // A vault that already synced keeps its id.
    let id = super::device_id(&db).unwrap();
    link.turn_on(&mut db, &keys).unwrap();
    assert_eq!(super::device_id(&db).unwrap(), id);
}

fn value_id(db: &Connection) -> String {
    db.query_row("SELECT id FROM customer", [], |r| r.get(0)).unwrap()
}

#[test]
fn an_edit_on_one_mac_reaches_the_other_and_back_and_the_page_hears_about_it() {
    let (_cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    assert_eq!(value(&b.db, "customer", &ann, "name"), "Ann");
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0100" });
    a.round();
    b.engine.pull(&b.link);
    let stepped = b.step();
    assert_eq!(stepped.applied.changed, 1, "the worker reports a change, so the page refreshes");
    assert_eq!(value(&b.db, "customer", &ann, "phone"), "555 0100");
    edit(&mut b.db, "customer", &ann, row! { "email" => "ann@example.org" });
    b.round();
    a.round();
    assert_eq!(value(&a.db, "customer", &ann, "email"), "ann@example.org");
    settle(&mut a, &mut b);
    let shown = a.link.transport(true);
    assert!(shown.on && shown.last_sync.is_some() && shown.problem.is_none() && shown.waiting == 0);
}

#[test]
fn an_edit_made_offline_and_locked_goes_out_after_reconnecting_and_is_marked_sent_at_unlock() {
    let (_cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    a.engine.online = false;
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0101" });
    // The write wakes the worker, which seals the change while the vault is still unlocked.
    a.step();
    assert_eq!(a.engine.send(&a.link), 0, "offline");
    assert_eq!(a.link.transport(true).waiting, 1);
    // Locked from here: only the engine and the callbacks run, and they never need the vault.
    a.engine.online = true;
    assert_eq!(a.engine.send(&a.link), 1);
    assert_eq!(a.link.transport(true).waiting, 0);
    assert_eq!(a.dirty(), 1, "the vault learns of the send at the next unlock");
    b.engine.pull(&b.link);
    b.step();
    assert_eq!(value(&b.db, "customer", &ann, "phone"), "555 0101");
    // Unlock: the worker clears the dirty flag and sends nothing twice.
    a.link.step(&mut a.db, &a.keys, true).unwrap();
    assert_eq!(a.dirty(), 0);
    a.engine.queue(&a.link);
    assert_eq!(a.engine.send(&a.link), 0);
}

#[test]
fn the_lock_flush_seals_an_edit_the_worker_had_not_seen() {
    let (_cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0102" });
    // `worker::before_lock` runs this with the open vault, before `Vault::lock` closes it.
    assert_eq!(a.link.flush(&a.db, &a.keys).unwrap(), 1);
    a.engine.queue(&a.link);
    assert_eq!(a.engine.send(&a.link), 1);
    b.engine.pull(&b.link);
    b.step();
    assert_eq!(value(&b.db, "customer", &ann, "phone"), "555 0102");
}

#[test]
fn quitting_right_after_an_edit_still_sends_it_after_reopening() {
    let (cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0103" });
    // The app quits before the worker sees the edit. The commit and its dirty flag are on disk.
    let root = a.link.folder.root().to_owned();
    a.link = Link::new(Folder::new(root));
    a.engine = Engine::new(&cloud, &a.keys);
    a.engine.tags = BTreeMap::new();
    assert!(a.link.on(), "the transport starts again at launch");
    a.link.step(&mut a.db, &a.keys, true).unwrap();
    a.engine.queue(&a.link);
    // The new engine has no system fields for the record, so its save conflicts and merges first.
    a.engine.send(&a.link);
    a.round();
    b.round();
    assert_eq!(value(&b.db, "customer", &ann, "phone"), "555 0103");
}

#[test]
fn an_outbox_file_lost_in_a_crash_is_sealed_again_at_unlock() {
    let (_cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0104" });
    a.link.step(&mut a.db, &a.keys, false).unwrap();
    Folder::clear(&a.link.folder.outbox()).unwrap();
    assert_eq!(a.link.step(&mut a.db, &a.keys, false).unwrap().queued, 0, "sync_out still lists it");
    assert_eq!(a.link.step(&mut a.db, &a.keys, true).unwrap().queued, 1, "the unlock check finds the gap");
    a.engine.queue(&a.link);
    a.engine.send(&a.link);
    b.round();
    assert_eq!(value(&b.db, "customer", &ann, "phone"), "555 0104");
}

#[test]
fn simultaneous_edits_to_different_fields_keep_both_after_a_server_record_changed() {
    let (cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0105" });
    edit(&mut b.db, "customer", &ann, row! { "email" => "ann@example.net" });
    a.step();
    b.step();
    assert_eq!(a.engine.send(&a.link), 1);
    // B's save is based on the tag before A's: CloudKit answers serverRecordChanged with A's copy.
    assert_eq!(b.engine.send(&b.link), 0);
    let name = b.keys.record_name("customer", &ann);
    assert!(b.link.folder.conflicts().join(&name).exists());
    assert!(!b.link.folder.outbox().join(&name).exists(), "the stale copy is dropped");
    // The worker merges the server copy and seals the row again on the server's tag.
    b.step();
    assert_eq!(value(&b.db, "customer", &ann, "phone"), "555 0105");
    assert_eq!(b.engine.send(&b.link), 1);
    a.round();
    for mac in [&a, &b] {
        assert_eq!(value(&mac.db, "customer", &ann, "phone"), "555 0105");
        assert_eq!(value(&mac.db, "customer", &ann, "email"), "ann@example.net");
    }
    let stored = cloud.get(&a.engine.zone, &name).unwrap();
    let in_cloud = record::open(&a.keys, &a.engine.zone, &name, &stored.bytes).unwrap();
    assert!(in_cloud.clocks.contains_key("phone") && in_cloud.clocks.contains_key("email"));
    settle(&mut a, &mut b);
}

#[test]
fn a_large_first_upload_goes_in_sends_under_both_caps() {
    let (_cloud, mut a, mut b) = two();
    let batch = records::Batch::begin(&mut a.db, "Import").unwrap();
    for n in 0..900 {
        // Long notes put some records in the 16 KiB and 64 KiB buckets.
        let notes = "x".repeat(if n % 50 == 0 { 40_000 } else { n * 7 });
        batch.create("customer", row! { "name" => format!("Customer {n}"), "notes" => notes }).unwrap();
    }
    batch.commit(None).unwrap();
    a.step();
    a.engine.send(&a.link);
    assert!(a.engine.sends.len() > 3, "{:?}", a.engine.sends);
    for (records, bytes) in &a.engine.sends {
        assert!(*records <= MAX_RECORDS, "{records} records in one send");
        assert!(*bytes <= MAX_BYTES, "{bytes} bytes in one send");
    }
    settle(&mut a, &mut b);
    assert_eq!(records::count(&b.db, "SELECT count(*) FROM customer", []).unwrap(), 900);
}

#[test]
fn a_zone_that_needs_a_newer_reader_stops_this_build_from_sending() {
    let (cloud, mut a, mut b) = two();
    customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    // A newer build raised `min_reader`.
    let newer = ZoneHeader { min_reader: record::MIN_READER + 1, ..ZoneHeader::current() };
    let sealed = record::seal_header(&a.keys, &newer).unwrap();
    let tag = cloud.get(&sealed.zone, &sealed.name).map(|s| s.tag);
    assert!(matches!(cloud.save(&sealed.zone, &sealed.name, sealed.bytes, tag), Saved::Done(_)));
    let ann = value_id(&a.db);
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0106" });
    a.engine.pull(&a.link);
    a.step();
    assert_eq!(a.link.transport(true).problem.as_deref(), Some("update_needed"));
    assert_eq!(a.link.transport(true).waiting, 0);
    assert_eq!(a.engine.send(&a.link), 0);
    assert_eq!(a.dirty(), 1, "the change waits for a build that may send it");
}

#[test]
fn an_account_change_or_a_deleted_zone_sends_every_row_again() {
    let (cloud, mut a, mut b) = two();
    customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    let rows = records::count(&a.db, "SELECT count(*) FROM sync_row", []).unwrap();
    a.link.on_event(event::RESET, 0);
    let stepped = a.step();
    assert_eq!(stepped.queued as u64, rows);
    a.engine.send(&a.link);
    a.engine.tags.clear();
    a.engine.send(&a.link);
    a.link.on_event(event::ZONE_GONE, event::ZONE_RESET);
    assert_eq!(a.step().queued as u64, rows);
    // Deleted by another device: that is a key reset, and the worker looks for where the keys went
    // (`rekey_tests`) instead of sending every row again.
    a.engine.send(&a.link);
    a.link.on_event(event::ZONE_GONE, event::ZONE_DELETED);
    assert!(super::rekey::due(&a.link.folder, 0));
    assert!(a.link.on() && a.link.folder.config().is_some());
    // The user deleted Nura's iCloud data: nothing goes up until sync is turned on again.
    b.link.on_event(event::ZONE_GONE, event::ZONE_PURGED);
    assert!(!b.link.on() && b.link.folder.config().is_none());
    assert!(b.link.take_stop());
    assert_eq!(b.link.transport(true).problem.as_deref(), Some("deleted"));
    assert_eq!(b.step().queued, 0);
    b.link.turn_on(&mut b.db, &b.keys).unwrap();
    assert!(b.link.on() && b.link.transport(true).problem.is_none());
    assert_eq!(b.step().queued as u64, rows);
    let _ = cloud;
}

#[test]
fn damaged_records_and_names_that_are_not_ours_are_dropped_and_counted() {
    let (_cloud, mut a, _b) = two();
    let name = a.keys.record_name("customer", "x");
    assert!(a.link.on_fetched(&name, &[0; 256]));
    assert!(!a.link.on_fetched("../outside", b"x"));
    a.step();
    assert_eq!(a.link.transport(true).damaged, 1);
    assert_eq!(std::fs::read_dir(a.link.folder.inbox()).unwrap().count(), 0);
}

#[test]
fn ckerror_codes_become_plain_problem_kinds() {
    use super::worker::problem_of;
    assert_eq!(problem_of(3), Some("offline"));
    assert_eq!(problem_of(4), Some("offline"));
    assert_eq!(problem_of(25), Some("full"));
    assert_eq!(problem_of(9), Some("no_account"));
    assert_eq!(problem_of(14), None, "serverRecordChanged is merged, not shown");
    assert_eq!(problem_of(-1), Some("failed"));
    let (_cloud, a, _b) = two();
    a.link.on_event(event::ERROR, 4);
    assert_eq!(a.link.transport(true).problem.as_deref(), Some("offline"));
    a.link.on_event(event::FETCHED, 0);
    assert_eq!(a.link.transport(true).problem, None);
    a.link.on_event(event::ACCOUNT, 3);
    assert_eq!(a.link.transport(true).problem.as_deref(), Some("no_account"));
    a.link.on_event(event::ACCOUNT, 1);
    assert_eq!(a.link.transport(true).problem, None);
    // The status survives a restart.
    let again = Link::new(Folder::new(a.link.folder.root().to_owned()));
    assert!(again.transport(true).last_sync.is_some());
}

#[test]
fn a_fetched_copy_stops_a_queued_older_copy_from_going_over_it() {
    let (cloud, mut a, mut b) = two();
    let ann = customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    let name = a.keys.record_name("customer", &ann);
    // A seals a phone edit, then locks before CloudKit sends it.
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0107" });
    a.step();
    a.engine.online = false;
    assert_eq!(a.engine.send(&a.link), 0);
    // B changes the email and sends it first.
    edit(&mut b.db, "customer", &ann, row! { "email" => "ann@example.com" });
    b.round();
    // Still locked, A fetches B's copy, which brings the server's newest tag, then reconnects.
    a.engine.online = true;
    a.engine.pull(&a.link);
    a.engine.send(&a.link);
    // The cloud must still hold B's email: A's queued copy never saw it.
    let stored = cloud.get(&a.engine.zone, &name).unwrap();
    let in_cloud = record::open(&a.keys, &a.engine.zone, &name, &stored.bytes).unwrap();
    // A field prints only its kind and length: "ann@example.com" is 15 bytes.
    let email = in_cloud.values.get("email").map(|v| format!("{v:?}"));
    assert_eq!(email.as_deref(), Some("Text(15 bytes)"), "B's email was overwritten");
    // At unlock A merges and sends both.
    a.link.step(&mut a.db, &a.keys, true).unwrap();
    a.engine.queue(&a.link);
    a.engine.send(&a.link);
    b.round();
    for mac in [&a, &b] {
        assert_eq!(value(&mac.db, "customer", &ann, "phone"), "555 0107");
        assert_eq!(value(&mac.db, "customer", &ann, "email"), "ann@example.com");
    }
    settle(&mut a, &mut b);
}

#[test]
fn updating_this_build_lifts_the_newer_reader_block() {
    let (cloud, mut a, mut b) = two();
    customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    let newer = ZoneHeader { min_reader: record::SYNC_FORMAT + 1, ..ZoneHeader::current() };
    let sealed = record::seal_header(&a.keys, &newer).unwrap();
    let tag = cloud.get(&sealed.zone, &sealed.name).map(|s| s.tag);
    assert!(matches!(cloud.save(&sealed.zone, &sealed.name, sealed.bytes, tag), Saved::Done(_)));
    a.engine.pull(&a.link);
    a.step();
    assert_eq!(a.link.transport(true).problem.as_deref(), Some("update_needed"));
    // The header is fetched once. A build that reads the newer format must not stay blocked by what
    // an older build remembered. Here the zone's header is lowered again, as for a build that reads it.
    let status = a.link.folder.status_path();
    let text = std::fs::read_to_string(&status).unwrap();
    let mut saved: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(saved["min_reader"], serde_json::json!(record::SYNC_FORMAT + 1), "{text}");
    saved["min_reader"] = serde_json::json!(record::SYNC_FORMAT);
    std::fs::write(&status, saved.to_string()).unwrap();
    a.link = Link::new(Folder::new(a.link.folder.root().to_owned()));
    let ann = value_id(&a.db);
    edit(&mut a.db, "customer", &ann, row! { "phone" => "555 0108" });
    assert_eq!(a.step().queued, 1);
    assert_eq!(a.link.transport(true).problem, None);
}

#[test]
fn sending_every_row_again_puts_the_zone_header_back() {
    let (cloud, mut a, mut b) = two();
    customer(&mut a.db, "Ann");
    settle(&mut a, &mut b);
    let header = a.keys.header_name();
    // The account's encrypted data was reset: the zone was made again and holds nothing.
    let fresh = FakeCloud::new();
    a.engine = Engine::new(&fresh, &a.keys);
    a.link.on_event(event::ZONE_GONE, event::ZONE_RESET);
    a.step();
    assert!(Folder::names(&a.link.folder.outbox()).contains(&header), "the header goes up with the rows");
    a.engine.send(&a.link);
    assert!(fresh.get(&a.engine.zone, &header).is_some());
    let _ = cloud;
}

/// Drives a real vault folder for the two-Mac check with the development build (ticket 09 comments).
/// The app must be closed while this runs, since it takes the folder. Results go to `<dir>/live.json`.
/// `NURA_LIVE_DIR=<data folder> NURA_LIVE_PASS=<passphrase> NURA_LIVE_ACTION=create|turn_on|edit:<phone>|email:<email>|show
/// cargo test live_vault -- --ignored`
#[test]
#[ignore = "drives a real vault folder for the manual two-Mac check"]
fn live_vault() {
    use crate::vault::Vault;
    let root = std::path::PathBuf::from(std::env::var("NURA_LIVE_DIR").expect("NURA_LIVE_DIR"));
    let pass = std::env::var("NURA_LIVE_PASS").expect("NURA_LIVE_PASS");
    let action = std::env::var("NURA_LIVE_ACTION").expect("NURA_LIVE_ACTION");
    let mut vault = Vault::new(root.clone()).unwrap();
    if action == "create" {
        vault.create(&pass).unwrap();
        customer(vault.require_open_mut().unwrap(), "Live Check");
        vault.lock();
        return;
    }
    vault.unlock_passphrase(&pass).unwrap();
    let keys = vault.sync_keys(FIRST_GENERATION).unwrap();
    let link = Link::new(Folder::new(root.join("sync")));
    let db = vault.require_open_mut().unwrap();
    if action == "turn_on" {
        link.turn_on(db, &keys).unwrap();
    }
    let id = value_id(db);
    if let Some(phone) = action.strip_prefix("edit:") {
        edit(db, "customer", &id, row! { "phone" => phone });
    }
    if let Some(email) = action.strip_prefix("email:") {
        edit(db, "customer", &id, row! { "email" => email });
    }
    let stepped = link.step(db, &keys, true).unwrap();
    let report = serde_json::json!({
        "action": action,
        "phone": value(db, "customer", &id, "phone"),
        "email": value(db, "customer", &id, "email"),
        "applied": stepped.applied.changed,
        "queued": stepped.queued,
        "dirty": records::count(db, "SELECT count(*) FROM sync_row WHERE dirty = 1", []).unwrap(),
        "device": format!("{:016x}", super::device_id(db).unwrap()),
        "transport": format!("{:?}", link.transport(true)),
    });
    std::fs::write(root.join("live.json"), report.to_string()).unwrap();
    vault.lock();
}

/// Ticket 13, with the fake cloud: an iPad edits a customer and leaves for another app. The lifecycle
/// locks the vault (`lifecycle.rs`), whose lock flush seals the edit, and the engine sends it while the
/// vault stays locked in the background. Then the Mac's edit arrives while the iPad is still locked: it
/// waits in the inbox, untouched, and applies at the next unlock.
#[test]
fn an_ipad_edit_made_just_before_leaving_goes_out_locked_and_a_mac_edit_waits_for_the_unlock() {
    let (_cloud, mut ipad, mut mac) = two();
    let ann = customer(&mut ipad.db, "Ann");
    settle(&mut ipad, &mut mac);

    edit(&mut ipad.db, "customer", &ann, row! { "phone" => "555 0131" });
    // Leaving: `Vault::lock` runs the lock flush with the open vault, and from here the iPad is locked.
    assert_eq!(ipad.link.flush(&ipad.db, &ipad.keys).unwrap(), 1);
    ipad.engine.queue(&ipad.link);
    assert_eq!(ipad.engine.send(&ipad.link), 1, "sent from the background with no keys in memory");
    mac.round();
    assert_eq!(value(&mac.db, "customer", &ann, "phone"), "555 0131");

    edit(&mut mac.db, "customer", &ann, row! { "email" => "ann@example.org" });
    mac.round();
    // Still locked: a push or a pull fills the inbox, and nothing touches the vault.
    assert_eq!(ipad.engine.pull(&ipad.link), 1);
    assert_eq!(std::fs::read_dir(ipad.link.folder.inbox()).unwrap().count(), 1, "one record waits");
    assert_eq!(value(&ipad.db, "customer", &ann, "email"), serde_json::Value::Null);
    // Unlock: the worker's first pass marks the send and applies the Mac's edit.
    let stepped = ipad.link.step(&mut ipad.db, &ipad.keys, true).unwrap();
    assert!(stepped.applied.changed > 0, "the page hears about it");
    assert_eq!(value(&ipad.db, "customer", &ann, "email"), "ann@example.org");
    assert_eq!(value(&ipad.db, "customer", &ann, "phone"), "555 0131");
    ipad.engine.queue(&ipad.link);
    ipad.engine.send(&ipad.link);
    mac.round();
    assert_eq!(synced(&ipad.db), synced(&mac.db));
}

#[test]
fn a_reminder_set_on_the_mac_reaches_the_iphone_schedule_at_its_next_unlock() {
    let (_cloud, mut iphone, mut mac) = two();
    customer(&mut mac.db, "Ann");
    settle(&mut iphone, &mut mac);
    let heard = || crate::reminders::HEARD.with(|h| h.borrow().clone().unwrap_or_default());
    crate::reminders::HEARD.with(|h| *h.borrow_mut() = Some(vec![]));

    // On the Mac: reminders for timed tasks, and a task due tomorrow at 10:00.
    let tomorrow = crate::records::tasks::local_now().date() + chrono::Days::new(1);
    mac.db
        .execute(
            "INSERT INTO setting VALUES ('reminders', ?1) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            [r#"{"tasks":true,"task_lead":15,"events":false,"event_lead":60,"daily":false,"daily_time":"09:00"}"#],
        )
        .unwrap();
    crate::records::tasks::save(
        &mut mac.db,
        None,
        row! { "title" => "Call Ann", "due_date" => tomorrow.to_string(), "due_time" => "10:00" },
        None,
    )
    .unwrap();
    mac.round();
    crate::reminders::HEARD.with(|h| *h.borrow_mut() = Some(vec![]));

    // The iPhone is locked: the records wait in its inbox and its schedule stays as it was.
    assert!(iphone.engine.pull(&iphone.link) >= 2);
    assert!(heard().is_empty(), "nothing is applied or scheduled while locked");

    // The unlock applies them and rebuilds the schedule with the Mac's reminder, 15 minutes early.
    let stepped = iphone.link.step(&mut iphone.db, &iphone.keys, true).unwrap();
    assert!(stepped.applied.changed > 0);
    let plans = heard();
    let last = plans.last().expect("the apply rebuilt the schedule");
    assert!(last.contains(&format!("{tomorrow}T09:45")), "{last}");
    assert!(!last.contains("Call Ann"), "a notice never holds the task's title");
    crate::reminders::HEARD.with(|h| *h.borrow_mut() = None);
}

/// The schema-skew drill (ticket 20): a newer build adds a synced column and later raises `min_reader`,
/// while an older build edits the same rows. The older build keeps what the newer one wrote, then stops
/// sending and asks for an update, and an update lets its waiting edits go.
#[test]
fn the_schema_skew_drill() {
    use super::{hlc::Hlc, record::Field, skew_tests::from_newer_build};

    let (cloud, mut newer, mut older) = two();
    // Format 2 adds a column. Format 1 readers may still send, so `min_reader` stays at 1.
    newer.link.pretend_build(record::SYNC_FORMAT + 1, record::MIN_READER);
    // Updated in place: the first step after the unlock raises the zone's header.
    newer.link.step(&mut newer.db, &newer.keys, true).unwrap();
    let ann = customer(&mut newer.db, "Ann");
    settle(&mut newer, &mut older);
    let zone = newer.engine.zone().to_owned();
    let header_name = newer.keys.header_name();
    let header = |cloud: &FakeCloud, keys: &SyncKeys| {
        let stored = cloud.get(&zone, &header_name).unwrap();
        record::open_header(keys, &zone, &header_name, &stored.bytes).unwrap()
    };
    assert_eq!(
        header(&cloud, &newer.keys).sync_format,
        record::SYNC_FORMAT + 1,
        "the newer build raised the format"
    );
    assert_eq!(header(&cloud, &newer.keys).min_reader, record::MIN_READER);

    // The newer build writes its new column, as that build would seal the row.
    let name = newer.keys.record_name("customer", &ann);
    let base = record::Record::read(&newer.db, "customer", &ann).unwrap().unwrap();
    let at =
        Hlc { ms: super::hlc::wall_ms() + 1000, counter: 0, device: super::device_id(&newer.db).unwrap() };
    let written = from_newer_build(&base, at, "Annie");
    let sealed = record::seal(&newer.keys, &written).unwrap();
    let tag = cloud.get(&zone, &name).map(|s| s.tag);
    assert!(matches!(cloud.save(&zone, &name, sealed.bytes, tag), Saved::Done(_)));

    // The older build fetches it and edits another field of the same row.
    older.engine.pull(&older.link);
    older.step();
    edit(&mut older.db, "customer", &ann, row! { "phone" => "555 0120" });
    older.round();
    let in_cloud = |cloud: &FakeCloud, keys: &SyncKeys| {
        let stored = cloud.get(&zone, &name).unwrap();
        record::open(keys, &zone, &name, &stored.bytes).unwrap()
    };
    let after = in_cloud(&cloud, &newer.keys);
    assert_eq!(after.values.get("phone"), Some(&Field::Text("555 0120".into())), "the older edit went out");
    assert_eq!(after.values.get("nickname"), Some(&Field::Text("Annie".into())), "no field was lost");
    assert_eq!(after.clocks.get("nickname"), Some(&at));
    assert_eq!(after.values.get("notes"), written.values.get("notes"));
    assert_eq!(after.extra, written.extra);
    assert_eq!(after.format, record::SYNC_FORMAT + 1);

    // A later release of the newer build needs format 2 readers. It raises `min_reader` at its next unlock.
    newer.link.pretend_build(record::SYNC_FORMAT + 1, record::SYNC_FORMAT + 1);
    newer.link.step(&mut newer.db, &newer.keys, true).unwrap();
    newer.engine.queue(&newer.link);
    newer.engine.send(&newer.link);
    assert_eq!(header(&cloud, &newer.keys).min_reader, record::SYNC_FORMAT + 1);
    assert_eq!(header(&cloud, &newer.keys).extra, vec![], "nothing else in the header changed");

    // The older build stops sending and shows "Update Nura on this device".
    older.engine.pull(&older.link);
    older.step();
    assert_eq!(older.link.transport(true).problem.as_deref(), Some("update_needed"));
    edit(&mut older.db, "customer", &ann, row! { "email" => "ann@example.net" });
    older.step();
    assert_eq!(older.engine.send(&older.link), 0, "an older build sends nothing");
    assert_eq!(older.link.transport(true).waiting, 0);
    assert_eq!(older.dirty(), 1, "the edit waits on this device");
    assert_eq!(in_cloud(&cloud, &newer.keys), after, "the cloud copy is untouched");
    // Even a full resend (an account change) can't lower the zone's header from the older build.
    older.link.on_event(event::RESET, 0);
    older.step();
    older.engine.send(&older.link);
    assert_eq!(header(&cloud, &newer.keys).min_reader, record::SYNC_FORMAT + 1);
    assert_eq!(in_cloud(&cloud, &newer.keys), after);

    // Updating the older build lets the waiting edit go, with the newer build's fields still there.
    older.link.pretend_build(record::SYNC_FORMAT + 1, record::SYNC_FORMAT + 1);
    older.round();
    assert_eq!(older.link.transport(true).problem, None);
    let last = in_cloud(&cloud, &newer.keys);
    assert_eq!(last.values.get("email"), Some(&Field::Text("ann@example.net".into())));
    assert_eq!(last.values.get("nickname"), Some(&Field::Text("Annie".into())));
    newer.round();
    assert_eq!(value(&newer.db, "customer", &ann, "email"), "ann@example.net");
}

/// Fill in missing info on the iPhone: a printed list fills the ZIP and county of a customer that came from
/// the Mac without them, and the Mac gets both as an ordinary edit, with nothing to repair.
#[test]
fn a_fill_on_the_iphone_reaches_the_mac() {
    let (_cloud, mut iphone, mut mac) = two();
    let ruth = add(
        &mut mac.db,
        "customer",
        row! { "name" => "Ruth Alvarez", "first_name" => "Ruth", "last_name" => "Alvarez", "birth_date" => "1958-04-12" },
    );
    settle(&mut iphone, &mut mac);
    let plan = crate::scan::tests::fill_typed(
        &mut iphone.db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"]],
    );
    assert_eq!(plan.summary.customers, 1);
    let done = crate::scan::tests::fill_typed_apply(&mut iphone.db, 1);
    assert!(done.receipt.is_some());
    iphone.round();
    mac.round();
    assert_eq!(value(&mac.db, "customer", &ruth, "zip"), "45040");
    assert_eq!(value(&mac.db, "customer", &ruth, "county_fips"), "39165");
    assert_eq!(value(&mac.db, "customer", &ruth, "phone"), "(555) 555-0142");
    settle(&mut iphone, &mut mac);
    let repairs = records::count(&mac.db, "SELECT count(*) FROM sync_notice", []).unwrap();
    assert_eq!(repairs, 0, "nothing to repair");
}
