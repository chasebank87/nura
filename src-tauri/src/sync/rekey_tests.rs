//! Resetting the encryption keys and the recovery record (ticket 19), end to end: Macs with real vault
//! folders, the fake cloud for the data and blob zones (the stand-ins from `transport_tests` and
//! `blob_tests`) and an in-memory keys zone. Everything else runs as in the app: the vault's staging and
//! swap, the worker's step and its key-reset pass, joining, and the recovery record.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::Read,
    rc::Rc,
};

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::{
    blob_tests::Pieces,
    blobs::Policy,
    commands::join_finish,
    fake_cloud::{FakeCloud, Saved},
    folder::Folder,
    keyring::{self, Me},
    keys::{SyncKeys, Zone},
    merge_tests::{add, edit, value},
    record, recovery,
    rekey::{self, KeyCloud, LIFETIME_MS, Passed},
    transport_tests::Engine,
    worker::Link,
};
use crate::{
    error::{AppError, Result},
    records::{Batch, documents, protected},
    row,
    vault::{State, Vault},
};

const GOOD: &str = "orchard teacup sunday";
const NEXT: &str = "marble lantern tuesday";
const SSN: &str = "123-45-6789";
const SSN_KEPT: &str = "123456789";

fn me() -> Me {
    Me { name: "Studio".into(), platform: "mac".into() }
}

fn now() -> u64 {
    super::hlc::wall_ms()
}

/// The keys zone in memory, with the data and blob zones' cloud for zone deletion.
#[derive(Clone)]
struct Keys {
    cloud: FakeCloud,
    records: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
    online: Rc<Cell<bool>>,
}

impl Keys {
    fn new(cloud: &FakeCloud) -> Self {
        Self { cloud: cloud.clone(), records: Rc::default(), online: Rc::new(Cell::new(true)) }
    }

    fn reach(&self) -> Result<()> {
        if self.online.get() { Ok(()) } else { Err(AppError::Cloud { problem: "offline" }) }
    }
}

impl KeyCloud for Keys {
    fn put(&self, name: &str, bytes: &[u8]) -> Result<bool> {
        self.reach()?;
        let mut records = self.records.borrow_mut();
        if records.contains_key(name) {
            return Ok(false);
        }
        records.insert(name.to_owned(), bytes.to_vec());
        Ok(true)
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.reach()?;
        Ok(self.records.borrow().get(name).cloned())
    }

    fn set(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.reach()?;
        self.records.borrow_mut().insert(name.to_owned(), bytes.to_vec());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<()> {
        self.reach()?;
        self.records.borrow_mut().remove(name);
        Ok(())
    }

    fn delete_zone(&self, zone: &str) -> Result<()> {
        self.reach()?;
        self.cloud.delete_zone(zone);
        Ok(())
    }

    fn zone_exists(&self, zone: &str) -> Result<bool> {
        self.reach()?;
        Ok(self.cloud.zone_exists(zone))
    }
}

/// One Mac with a vault folder, sync on, and both halves of the transport.
struct Mac {
    vault: Vault,
    link: Link,
    engine: Engine,
    pieces: Pieces,
    cloud: FakeCloud,
    online: bool,
    policy: Policy,
    _dir: tempfile::TempDir,
}

impl Mac {
    fn empty(cloud: &FakeCloud) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::new(dir.path().join("app")).unwrap();
        let link = Link::new(Folder::new(dir.path().join("app/sync")));
        // Placeholders until the vault has keys: the first round makes the real ones.
        let keys = SyncKeys::derive(&crate::vault::crypto::Key::random(), "none", 1);
        let (engine, pieces) = (Engine::new(cloud, &keys), Pieces::new(cloud, &keys));
        Self {
            vault,
            link,
            engine,
            pieces,
            cloud: cloud.clone(),
            online: true,
            policy: Policy::Eager,
            _dir: dir,
        }
    }

    /// A Mac with a new vault and sync on, as Settings > Sync > Turn on sync leaves it.
    fn member(cloud: &FakeCloud) -> Self {
        let mut mac = Self::empty(cloud);
        mac.vault.create(GOOD).unwrap();
        let keys = mac.vault.current_sync_keys().unwrap();
        let db = mac.vault.require_open_mut().unwrap();
        mac.link.turn_on(db, &keys).unwrap();
        keyring::enter(db, me).unwrap();
        mac.engines();
        mac
    }

    /// A Mac that joins `member`'s vault by pairing.
    fn joined(member: &Mac, cloud: &FakeCloud) -> Self {
        let mut mac = Self::empty(cloud);
        mac.join(member);
        mac
    }

    fn join(&mut self, member: &Mac) {
        let identity = member.vault.identity_for_pairing().unwrap().to_string();
        join_finish(&mut self.vault, &self.link, &identity, GOOD, me).unwrap();
        self.engines();
    }

    /// New stand-ins when the transport moved to other zones, as `ns_sync_start` makes a new transport.
    fn engines(&mut self) {
        let keys = self.vault.current_sync_keys().unwrap();
        if self.engine.zone() != keys.zone_name(Zone::Data) {
            self.engine = Engine::new(&self.cloud, &keys);
            self.pieces = Pieces::new(&self.cloud, &keys);
        }
    }

    fn db(&mut self) -> &mut Connection {
        self.vault.require_open_mut().unwrap()
    }

    /// One worker round, as `worker::run` makes it: the key-reset pass when due, then records and files,
    /// then what Swift does when told.
    fn round(&mut self, keys: &Keys, at: u64) -> Passed {
        let mut passed = Passed::default();
        if !self.online {
            return passed;
        }
        if rekey::due(&self.link.folder, at) {
            passed = rekey::pass(&mut self.vault, &self.link, keys, at).unwrap();
        }
        if !self.link.on() {
            return passed;
        }
        self.engines();
        for _ in 0..2 {
            let sync = self.vault.current_sync_keys().unwrap();
            let (db, store, _) = self.vault.workspace().unwrap();
            let stepped = self.link.step(db, &sync, false).unwrap();
            if stepped.applied.purged > 0 {
                store.finish_purges(db).unwrap();
            }
            self.link.blobs(db, store, &sync, self.policy, &|| true).unwrap();
            if let Some(wrap) = stepped.wrap {
                self.vault.adopt_wrap(&wrap.value).unwrap();
            }
            self.engine.queue(&self.link);
            self.engine.send(&self.link);
            self.engine.pull(&self.link);
            self.pieces.run(&self.link);
        }
        passed
    }

    fn ssn(&self, customer: &str, passphrase: &str) -> Result<String> {
        let key = self.vault.field_from_passphrase(passphrase)?;
        let db = self.vault.require_open().unwrap();
        protected::open(db, &self.vault.sealer()?, &key, customer, protected::Field::Ssn)
            .map(|s| s.to_string())
    }

    /// Adds a document from `content` and returns its id.
    fn document(&mut self, name: &str, content: impl Read) -> String {
        let (db, store, _) = self.vault.workspace().unwrap();
        let staged = store.stage_from(content, &|| true).unwrap();
        let batch = Batch::begin(db, "Add").unwrap();
        let id = documents::add_in(&batch, store, vec![(&staged, row! { "name" => name }, true)], &[])
            .unwrap()
            .unwrap();
        batch.commit(None).unwrap();
        id
    }

    /// The sha256 of every document's content as this device reads it, by document id.
    fn documents(&mut self) -> BTreeMap<String, Result<String>> {
        let rows: Vec<(String, String, Vec<u8>, i64)> = {
            let db = self.db();
            let mut query = db
                .prepare(
                    "SELECT d.id, v.file, v.wrapped_key, v.size FROM document d
                     JOIN document_version v ON v.id = d.current_version_id ORDER BY d.id",
                )
                .unwrap();
            query
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        let store = self.vault.files().unwrap();
        rows.into_iter()
            .map(|(id, file, wrapped, size)| {
                let mut hash = Sha256::new();
                let read = store.stream(&file, &wrapped, size as u64, &|| true, |bytes| {
                    hash.update(bytes);
                    Ok(())
                });
                (id, read.map(|()| hex::encode(hash.finalize())))
            })
            .collect()
    }

    fn generation(&self) -> u32 {
        self.vault.generation().unwrap()
    }

    fn problem(&self) -> Option<String> {
        self.link.transport(true).problem
    }
}

/// A run of rounds for every Mac given, at `at`.
fn rounds(macs: &mut [&mut Mac], keys: &Keys, at: u64, times: usize) {
    for _ in 0..times {
        for mac in macs.iter_mut() {
            mac.round(keys, at);
        }
    }
}

/// A Mac with Ann (with an SSN), Bo and a document, and two more Macs that joined and hold them too.
fn three() -> (FakeCloud, Keys, Mac, Mac, Mac, String, String) {
    let cloud = FakeCloud::new();
    let keys = Keys::new(&cloud);
    let mut a = Mac::member(&cloud);
    let ann = add(a.db(), "customer", row! { "name" => "Ann Lee" });
    let sealer = a.vault.sealer().unwrap();
    protected::save(a.db(), &sealer, &ann, protected::Field::Ssn, Some(SSN)).unwrap();
    add(a.db(), "customer", row! { "name" => "Bo Park" });
    let doc = a.document("Plan letter.pdf", &b"%PDF synthetic letter"[..]);
    rounds(&mut [&mut a], &keys, now(), 2);
    let mut b = Mac::joined(&a, &cloud);
    let mut c = Mac::joined(&a, &cloud);
    rounds(&mut [&mut a, &mut b, &mut c], &keys, now(), 4);
    for mac in [&b, &c] {
        assert_eq!(mac.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    }
    (cloud, keys, a, b, c, ann, doc)
}

#[test]
fn an_online_mac_follows_a_key_reset_and_one_that_was_offline_pairs_again() {
    let (cloud, keys, mut a, mut b, mut c, ann, doc) = three();
    let old = a.vault.current_sync_keys().unwrap();
    let (old_data, old_blob) = (old.zone_name(Zone::Data), old.zone_name(Zone::Blobs));
    let old_ann = cloud.get(&old_data, &old.record_name("customer", &ann)).unwrap().bytes;
    let before = a.documents();
    assert!(before[&doc].is_ok());
    c.online = false;
    let at = now();

    let config = rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).unwrap();
    assert_eq!(a.generation(), 2);
    assert_ne!(config.data_zone, old_data);
    assert_eq!(a.link.folder.config().unwrap(), config);
    assert_eq!(a.link.transport(true).rekeying, Some("upload"));
    assert!(keys.records.borrow().contains_key(&old.rekey_name()), "the reset is claimed before it commits");
    // Every SSN and every document opens on A under the new keys, with the same passphrase.
    assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert_eq!(a.documents(), before);

    // A sends everything to the new zones, then deletes the old ones. B still syncs meanwhile.
    rounds(&mut [&mut a], &keys, at, 3);
    assert!(cloud.zone_gone(&old_data) && cloud.zone_gone(&old_blob), "the old zones are gone");
    assert_eq!(a.link.transport(true).rekeying, None);
    let new = a.vault.current_sync_keys().unwrap();
    assert!(cloud.get(&new.zone_name(Zone::Data), &new.record_name("customer", &ann)).is_some());
    assert!(cloud.len(&new.zone_name(Zone::Blobs)) > 0, "the document's pieces are in the new blob zone");
    // A record of the old generation doesn't open with the new keys, even under its new name.
    let new_name = new.record_name("customer", &ann);
    assert_eq!(
        record::open(&new, &new.zone_name(Zone::Data), &new_name, &old_ann).err(),
        Some(AppError::Damaged)
    );
    let renamed = old.record_name("customer", &ann);
    assert_eq!(record::open(&new, &old_data, &renamed, &old_ann).err(), Some(AppError::Damaged));
    assert_eq!(record::generation_of(&old_ann), Some(1));

    // B was online: it sees its zone go, takes the new keys and keeps syncing with no action.
    let passed = {
        b.round(&keys, at);
        b.round(&keys, at)
    };
    assert!(passed.followed.is_some() || b.generation() == 2);
    assert_eq!(b.generation(), 2);
    assert!(b.link.on() && b.problem().is_none());
    rounds(&mut [&mut a, &mut b], &keys, at, 4);
    assert_eq!(b.ssn(&ann, GOOD).unwrap(), SSN_KEPT, "B opens the SSN A sealed to the new field key");
    assert_eq!(b.documents(), before, "B opens the document under the new file key");
    edit(b.db(), "customer", &ann, row! { "phone" => "555-0101" });
    let bo = add(a.db(), "customer", row! { "name" => "Cy Diaz" });
    rounds(&mut [&mut a, &mut b], &keys, at, 3);
    assert_eq!(value(a.db(), "customer", &ann, "phone"), "555-0101");
    assert_eq!(value(b.db(), "customer", &bo, "name"), "Cy Diaz");
    assert!(
        !cloud.zone_gone(&new.zone_name(Zone::Data)) && cloud.zone_gone(&old_data),
        "nobody made an old zone again"
    );

    // A day later the re-key record goes.
    let later = at + LIFETIME_MS + 1;
    a.round(&keys, later);
    assert!(!keys.records.borrow().contains_key(&old.rekey_name()));

    // C was offline the whole time: it finds its zone gone and no record, and must pair again.
    c.online = true;
    c.round(&keys, later);
    let passed = c.round(&keys, later);
    assert!(passed.lost);
    assert!(!c.link.on());
    assert_eq!(c.problem().as_deref(), Some("pair_again"));
    assert_eq!(c.generation(), 1);
    // Pairing again: C's copy goes aside, and it joins the vault under the new keys.
    c.vault.set_aside(GOOD).unwrap();
    assert_eq!(c.vault.status().state, State::New);
    assert_eq!(c.vault.replaced().unwrap().len(), 1, "C's own copy is kept");
    c.link.folder.reset().unwrap();
    c.link.switched();
    c.join(&a);
    rounds(&mut [&mut a, &mut c], &keys, later, 4);
    assert_eq!(c.generation(), 2);
    assert_eq!(c.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert_eq!(value(c.db(), "customer", &ann, "phone"), "555-0101");
    assert_eq!(c.documents(), before);
}

#[test]
fn a_device_that_comes_back_within_the_day_still_follows() {
    let (_cloud, keys, mut a, mut b, mut c, ann, _doc) = three();
    c.online = false;
    let at = now();
    rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).unwrap();
    rounds(&mut [&mut a, &mut b], &keys, at, 4);
    // C edited Ann while it was away. The edit was never sent anywhere before the reset.
    edit(c.db(), "customer", &ann, row! { "email" => "ann@example.com" });
    c.online = true;
    rounds(&mut [&mut c, &mut a, &mut b], &keys, at + LIFETIME_MS / 2, 4);
    assert_eq!(c.generation(), 2);
    assert_eq!(c.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert_eq!(value(a.db(), "customer", &ann, "email"), "ann@example.com", "C's edit reached A");
    assert_eq!(value(b.db(), "customer", &ann, "email"), "ann@example.com");
}

#[test]
fn a_reset_needs_the_passphrase_icloud_and_every_document_here_and_one_device_wins() {
    let (cloud, keys, mut a, mut b, _c, ann, _doc) = three();
    let at = now();
    assert!(matches!(
        rekey::reset(&mut a.vault, &a.link, &keys, NEXT, at),
        Err(AppError::WrongPassphrase { .. })
    ));
    keys.online.set(false);
    assert_eq!(
        rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).err(),
        Some(AppError::Cloud { problem: "offline" })
    );
    keys.online.set(true);
    assert_eq!(a.generation(), 1, "nothing changed");
    assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);

    // An iPhone that never downloaded a document can't reset: the old blob zone would take it.
    let mut phone = Mac::empty(&cloud);
    phone.policy = Policy::OnDemand;
    phone.join(&a);
    rounds(&mut [&mut phone], &keys, at, 3);
    assert_eq!(super::blobs::not_here(phone.db()).unwrap(), 1);
    assert_eq!(
        rekey::reset(&mut phone.vault, &phone.link, &keys, GOOD, at).err(),
        Some(AppError::KeyReset { problem: "files" })
    );
    assert_eq!(super::blobs::want_all(phone.db()).unwrap(), 1);
    phone.round(&keys, at);
    assert_eq!(super::blobs::not_here(phone.db()).unwrap(), 0, "downloading them all lets it go ahead");

    // A claims the reset first. B can't start a second one for the same keys; it follows A's.
    rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).unwrap();
    assert_eq!(
        rekey::reset(&mut b.vault, &b.link, &keys, GOOD, at).err(),
        Some(AppError::KeyReset { problem: "taken" })
    );
    assert_eq!(b.generation(), 1);
    assert_eq!(b.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert!(!b.vault.dir().with_file_name("vault.rekey").exists());
    assert_eq!(
        rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).err(),
        Some(AppError::KeyReset { problem: "busy" }),
        "one reset at a time"
    );
    rounds(&mut [&mut a, &mut b], &keys, at, 4);
    assert_eq!(b.generation(), 2);
}

/// A crash at any point of a reset leaves the old keys or the new, never a mix.
#[test]
fn a_device_that_must_update_cant_reset_the_keys() {
    // A reset writes this build's zone header into new zones, so an older build could leave a zone whose
    // `min_reader` a newer build raised and send into the new one. It is asked to update first.
    let (cloud, keys, mut a, _b, _c, ann, _doc) = three();
    let data = a.vault.current_sync_keys().unwrap();
    let newer = record::ZoneHeader { min_reader: record::MIN_READER + 1, ..record::ZoneHeader::current() };
    let sealed = record::seal_header(&data, &newer).unwrap();
    let tag = cloud.get(&sealed.zone, &sealed.name).map(|s| s.tag);
    assert!(matches!(cloud.save(&sealed.zone, &sealed.name, sealed.bytes, tag), Saved::Done(_)));
    rounds(&mut [&mut a], &keys, now(), 2);
    assert_eq!(a.problem().as_deref(), Some("update_needed"));
    assert_eq!(
        rekey::reset(&mut a.vault, &a.link, &keys, GOOD, now()).err(),
        Some(AppError::KeyReset { problem: "update" })
    );
    assert_eq!(a.generation(), 1, "nothing changed");
    assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
}

#[test]
fn a_reset_cut_short_anywhere_finishes_or_rolls_back() {
    // Before the commit point: the staged folder goes, and the vault is as it was.
    let cloud = FakeCloud::new();
    let mut a = Mac::member(&cloud);
    let ann = add(a.db(), "customer", row! { "name" => "Ann Lee" });
    let sealer = a.vault.sealer().unwrap();
    protected::save(a.db(), &sealer, &ann, protected::Field::Ssn, Some(SSN)).unwrap();
    let doc = a.document("Letter.pdf", &b"%PDF synthetic"[..]);
    let before = a.documents();
    let staged = a.vault.stage_rekey(GOOD).unwrap();
    drop(staged);
    let root = a.vault.dir().parent().unwrap().to_owned();
    assert!(root.join("vault.rekey").exists());
    a.vault.lock();
    drop(a.vault);
    a.vault = Vault::new(root.clone()).unwrap();
    assert!(!root.join("vault.rekey").exists());
    a.vault.unlock_passphrase(GOOD).unwrap();
    assert_eq!(a.generation(), 1);
    assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert_eq!(a.documents(), before);

    // After it: every crash point between the moves finishes the reset at the next launch.
    for limit in 0..4 {
        let staged = a.vault.stage_rekey(GOOD).unwrap();
        let generation = staged.generation();
        let new = staged.sync_keys();
        let header = record::seal_header(&new, &record::ZoneHeader::current()).unwrap();
        let config = super::folder::Config {
            data_zone: new.zone_name(Zone::Data),
            blob_zone: new.zone_name(Zone::Blobs),
        };
        let switch = rekey::Switch {
            config: config.clone(),
            header_name: header.name,
            header: header.bytes,
            retire: None,
        };
        a.vault.commit_point(staged, switch, limit).unwrap();
        drop(a.vault);
        a.vault = Vault::new(root.clone()).unwrap();
        assert!(!root.join("vault.rekey").exists(), "crash after {limit} moves");
        a.vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(a.generation(), generation);
        assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
        assert_eq!(a.documents(), before);
        assert_eq!(a.link.folder.config().unwrap(), config);
        assert!(Folder::names(&a.link.folder.outbox()).contains(&new.header_name()));
    }
    assert!(before.contains_key(&doc));
}

#[test]
fn the_recovery_record_restores_the_vault_on_a_new_device_with_the_passphrase_alone() {
    let (cloud, keys, mut a, mut b, _c, ann, doc) = three();
    let at = now();
    assert!(!recovery::on(&a.vault).unwrap(), "off by default (owner decision 1)");
    assert!(!recovery::exists(&keys).unwrap());
    assert!(matches!(recovery::turn_on(&a.vault, &keys, NEXT), Err(AppError::WrongPassphrase { .. })));
    recovery::turn_on(&a.vault, &keys, GOOD).unwrap();
    assert!(recovery::exists(&keys).unwrap());
    let stored = keys.records.borrow()[&recovery::name()].clone();
    let vault_id = a.vault.identity_for_pairing().unwrap()["vault_id"].as_str().unwrap().to_owned();
    assert!(!String::from_utf8_lossy(&stored).contains(&vault_id), "iCloud sees no identity");
    rounds(&mut [&mut a, &mut b], &keys, at, 2);
    assert!(recovery::on(&b.vault).unwrap(), "every member knows it is on");

    // A new device with no other member: the passphrase alone.
    let mut fresh = Mac::empty(&cloud);
    assert!(matches!(
        recovery::restore(&mut fresh.vault, &fresh.link, &keys, NEXT, me),
        Err(AppError::WrongPassphrase { .. })
    ));
    assert_eq!(fresh.vault.status().state, State::New);
    recovery::restore(&mut fresh.vault, &fresh.link, &keys, GOOD, me).unwrap();
    fresh.engines();
    rounds(&mut [&mut fresh, &mut a], &keys, at, 4);
    assert_eq!(fresh.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert!(fresh.documents()[&doc].is_ok());

    // A key reset writes it again under the new keys, so a later restore gets the new generation.
    rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).unwrap();
    recovery::write(&a.vault, &keys, GOOD).unwrap();
    rounds(&mut [&mut a, &mut b, &mut fresh], &keys, at, 4);
    let mut later = Mac::empty(&cloud);
    recovery::restore(&mut later.vault, &later.link, &keys, GOOD, me).unwrap();
    assert_eq!(later.generation(), 2);
    later.engines();
    rounds(&mut [&mut later, &mut a], &keys, at, 4);
    assert_eq!(later.ssn(&ann, GOOD).unwrap(), SSN_KEPT);

    // A passphrase change with the record on writes it again with the new passphrase.
    a.vault.change_passphrase(GOOD, NEXT).unwrap();
    recovery::write(&a.vault, &keys, NEXT).unwrap();
    let mut third = Mac::empty(&cloud);
    assert!(matches!(
        recovery::restore(&mut third.vault, &third.link, &keys, GOOD, me),
        Err(AppError::WrongPassphrase { .. })
    ));
    recovery::restore(&mut third.vault, &third.link, &keys, NEXT, me).unwrap();

    // Off deletes it from iCloud.
    recovery::turn_off(&a.vault, &keys).unwrap();
    assert!(!recovery::exists(&keys).unwrap());
    let mut none = Mac::empty(&cloud);
    assert_eq!(
        recovery::restore(&mut none.vault, &none.link, &keys, NEXT, me).err(),
        Some(AppError::KeyReset { problem: "none" })
    );
}

#[test]
fn a_weak_passphrase_cannot_turn_the_recovery_record_on() {
    let cloud = FakeCloud::new();
    let keys = Keys::new(&cloud);
    let mut a = Mac::empty(&cloud);
    a.vault.create("abcdefghijklmnopq").unwrap();
    let sync = a.vault.current_sync_keys().unwrap();
    a.link.turn_on(a.vault.require_open_mut().unwrap(), &sync).unwrap();
    assert_eq!(
        recovery::turn_on(&a.vault, &keys, "abcdefghijklmnopq").err(),
        Some(AppError::KeyReset { problem: "weak" })
    );
    assert!(!recovery::exists(&keys).unwrap());
}

// Review of tickets 13 and 19.

/// A transport that still worked on the old zones while a device followed a reset can report them gone
/// after the switch, into the new folder. That note is about zones the device left: it keeps syncing.
#[test]
fn a_late_zone_note_from_the_old_transport_never_makes_a_follower_pair_again() {
    let (_cloud, keys, mut a, mut b, mut c, ann, _doc) = three();
    c.online = false;
    let at = now();
    rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).unwrap();
    rounds(&mut [&mut a], &keys, at, 3);
    b.round(&keys, at);
    b.round(&keys, at);
    assert_eq!(b.generation(), 2);

    // The old transport's last pull and blob pass end after the follow.
    b.link.on_event(super::worker::event::ZONE_GONE, super::worker::event::ZONE_DELETED);
    b.link.on_event(super::worker::event::ZONE_GONE, super::worker::event::ZONE_BLOB_DELETED);
    rounds(&mut [&mut a, &mut b], &keys, at, 3);
    assert_eq!(b.problem(), None);
    assert!(b.link.on());
    edit(a.db(), "customer", &ann, row! { "phone" => "555-0199" });
    rounds(&mut [&mut a, &mut b], &keys, at, 3);
    assert_eq!(value(b.db(), "customer", &ann, "phone"), "555-0199");
}

/// The keyring carries the last passphrase wrap. After a reset it must wrap the new keys, or a device that
/// takes it (a member that joins later) can't unlock with the passphrase.
#[test]
fn after_a_reset_every_device_still_unlocks_with_the_passphrase() {
    let (cloud, keys, mut a, mut b, mut c, ann, _doc) = three();
    // A passphrase change puts a wrap of the first keys in the keyring, and it reaches every member.
    a.vault.change_passphrase(GOOD, NEXT).unwrap();
    rounds(&mut [&mut a, &mut b, &mut c], &keys, now(), 3);
    c.online = false;
    let at = now();
    rekey::reset(&mut a.vault, &a.link, &keys, NEXT, at).unwrap();
    rounds(&mut [&mut a], &keys, at, 3);
    rounds(&mut [&mut b], &keys, at, 2);
    assert_eq!(b.generation(), 2);

    let mut d = Mac::empty(&cloud);
    let identity = a.vault.identity_for_pairing().unwrap().to_string();
    join_finish(&mut d.vault, &d.link, &identity, NEXT, me).unwrap();
    d.engines();
    rounds(&mut [&mut a, &mut b, &mut d], &keys, at, 4);
    for mac in [&mut a, &mut b, &mut d] {
        mac.vault.lock();
        mac.vault.unlock_passphrase(NEXT).unwrap();
        assert_eq!(mac.ssn(&ann, NEXT).unwrap(), SSN_KEPT);
    }
}

/// A device that follows a reset can't seal to the new field key without the passphrase. A value it saved
/// that the resetting device never had stays unreadable there, and must not reach the others.
#[test]
fn a_follower_never_sends_a_value_sealed_to_the_old_field_key() {
    let (_cloud, keys, mut a, mut b, mut c, ann, _doc) = three();
    c.online = false;
    b.online = false;
    let at = now();
    rekey::reset(&mut a.vault, &a.link, &keys, GOOD, at).unwrap();
    rounds(&mut [&mut a], &keys, at, 3);
    // Offline, B adds a customer with an SSN under the keys it still has.
    let dee = add(b.db(), "customer", row! { "name" => "Dee Ruiz" });
    let sealer = b.vault.sealer().unwrap();
    protected::save(b.db(), &sealer, &dee, protected::Field::Ssn, Some("234-56-7890")).unwrap();
    b.online = true;
    rounds(&mut [&mut b], &keys, at, 2);
    assert_eq!(b.generation(), 2);
    rounds(&mut [&mut a, &mut b], &keys, at, 4);
    assert_eq!(value(a.db(), "customer", &dee, "name"), "Dee Ruiz", "the customer itself syncs");
    let stored: u64 =
        crate::records::count(a.db(), "SELECT count(*) FROM protected WHERE customer_id = ?1", [&dee])
            .unwrap();
    assert_eq!(stored, 0, "no value A can't open");
    assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
    assert_eq!(b.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
}

/// While an iPhone is locked, a push can start the app with the vault folder unreadable. A committed reset
/// whose commit file can't be read then must wait for the unlock, not be thrown away half done.
#[test]
fn a_committed_reset_that_cant_be_read_yet_waits_for_the_unlock() {
    use std::os::unix::fs::PermissionsExt;
    let cloud = FakeCloud::new();
    let mut a = Mac::member(&cloud);
    let ann = add(a.db(), "customer", row! { "name" => "Ann Lee" });
    let sealer = a.vault.sealer().unwrap();
    protected::save(a.db(), &sealer, &ann, protected::Field::Ssn, Some(SSN)).unwrap();
    let root = a.vault.dir().parent().unwrap().to_owned();
    let staged = a.vault.stage_rekey(GOOD).unwrap();
    let new = staged.sync_keys();
    let header = record::seal_header(&new, &record::ZoneHeader::current()).unwrap();
    let switch = rekey::Switch {
        config: super::folder::Config {
            data_zone: new.zone_name(Zone::Data),
            blob_zone: new.zone_name(Zone::Blobs),
        },
        header_name: header.name,
        header: header.bytes,
        retire: None,
    };
    // The records moved under the new key; keys.json didn't yet.
    a.vault.commit_point(staged, switch, 1).unwrap();
    let ready = root.join("vault.rekey/ready.json");
    std::fs::set_permissions(&ready, std::fs::Permissions::from_mode(0o000)).unwrap();
    drop(a.vault);
    a.vault = Vault::new(root.clone()).unwrap();
    assert!(ready.exists(), "the committed reset is kept");
    assert!(a.vault.unlock_passphrase(GOOD).is_err());
    assert!(ready.exists());
    std::fs::set_permissions(&ready, std::fs::Permissions::from_mode(0o600)).unwrap();
    a.vault.unlock_passphrase(GOOD).unwrap();
    assert_eq!(a.generation(), 2);
    assert_eq!(a.ssn(&ann, GOOD).unwrap(), SSN_KEPT);
}
