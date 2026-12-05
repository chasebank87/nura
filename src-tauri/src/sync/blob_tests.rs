//! Document files between devices (ticket 11): two Macs with real vault folders, the fake cloud for the data
//! zone (the stand-in engine from `transport_tests`) and for the blob zone (`Pieces`, which does what the
//! blob half of `swift/shared/Sync.swift` does). Everything Rust does runs as in the app: the worker's
//! step and blob pass, the callbacks, the apply and the vault's own unlock and purge.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::{
    blobs::{self, PIECE, Part, Policy, note},
    fake_cloud::FakeCloud,
    folder::Folder,
    keys::{FIRST_GENERATION, SyncKeys, Zone},
    record,
    transport_tests::Engine,
    worker::Link,
};
use crate::{
    records::{self, Batch, documents},
    row,
    vault::Vault,
};

const GOOD: &str = "orchard teacup sunday";

/// The blob half of `Sync.swift` on one device: what the zone holds, uploads, deletes and downloads.
pub(super) struct Pieces {
    cloud: FakeCloud,
    zone: String,
    token: u64,
    pub(super) online: bool,
    /// Pieces saved to the cloud by this device.
    saves: usize,
    /// Stops uploading after this many saves, as a quit in the middle of an upload does.
    quit_after: Option<usize>,
    /// Where downloaded assets land, as CloudKit's cache.
    cache: tempfile::TempDir,
}

impl Pieces {
    pub(super) fn new(cloud: &FakeCloud, keys: &SyncKeys) -> Self {
        Self {
            cloud: cloud.clone(),
            zone: keys.zone_name(Zone::Blobs),
            token: 0,
            online: true,
            saves: 0,
            quit_after: None,
            cache: tempfile::tempdir().unwrap(),
        }
    }

    fn queued(link: &Link, part: Part) -> Vec<String> {
        Folder::names(&link.folder.blobs().join(part.dir()))
    }

    /// `blobsNow`: the zone without assets, then uploads, deletes and downloads. A zone read before and
    /// gone now is reported, and nothing goes up into it.
    pub(super) fn run(&mut self, link: &Link) {
        if !self.online {
            return;
        }
        if self.token > 0 && self.cloud.zone_gone(&self.zone) {
            link.on_event(super::worker::event::ZONE_GONE, super::worker::event::ZONE_BLOB_DELETED);
            return;
        }
        let (changes, token) = self.cloud.changes_since(&self.zone, self.token);
        for (name, _) in changes {
            assert!(link.on_blob(note::SEEN, &name, None));
        }
        for name in self.cloud.deletions_since(&self.zone, self.token) {
            assert!(link.on_blob(note::GONE, &name, None));
        }
        self.token = token;
        for name in Self::queued(link, Part::Out) {
            if self.quit_after.is_some_and(|most| self.saves >= most) {
                return;
            }
            let bytes = fs::read(link.folder.blobs().join("out").join(&name)).unwrap();
            assert!(!bytes.is_empty());
            // A piece that is already there answers serverRecordChanged, which counts as sent.
            if self.cloud.get(&self.zone, &name).is_none() {
                self.cloud.save(&self.zone, &name, bytes, None);
                self.saves += 1;
            }
            assert!(link.on_blob(note::SENT, &name, None));
        }
        for name in Self::queued(link, Part::Drop) {
            self.cloud.delete(&self.zone, &name);
            assert!(link.on_blob(note::DELETED, &name, None));
        }
        for name in Self::queued(link, Part::Want) {
            match self.cloud.get(&self.zone, &name) {
                Some(stored) => {
                    let asset = self.cache.path().join(&name);
                    fs::write(&asset, &stored.bytes).unwrap();
                    assert!(link.on_blob(note::GOT, &name, Some(&asset)));
                }
                None => assert!(link.on_blob(note::GONE, &name, None)),
            }
        }
    }
}

/// One Mac with a vault folder, sync on, and both halves of the transport.
struct Mac {
    vault: Vault,
    link: Link,
    engine: Engine,
    pieces: Pieces,
    policy: Policy,
    root: PathBuf,
    _dir: tempfile::TempDir,
}

fn copy_dir(from: &Path, to: &Path) {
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

impl Mac {
    fn open(cloud: &FakeCloud, dir: tempfile::TempDir, policy: Policy) -> Self {
        let root = dir.path().join("app");
        let mut vault = Vault::new(root.clone()).unwrap();
        if vault.require_open().is_err() {
            vault.unlock_passphrase(GOOD).unwrap();
        }
        let keys = vault.sync_keys(FIRST_GENERATION).unwrap();
        let link = Link::new(Folder::new(root.join("sync")));
        link.turn_on(vault.require_open_mut().unwrap(), &keys).unwrap();
        let (engine, pieces) = (Engine::new(cloud, &keys), Pieces::new(cloud, &keys));
        Self { vault, link, engine, pieces, policy, root, _dir: dir }
    }

    fn keys(&self) -> SyncKeys {
        self.vault.sync_keys(FIRST_GENERATION).unwrap()
    }

    fn db(&mut self) -> &mut Connection {
        self.vault.require_open_mut().unwrap()
    }

    /// The worker's pass, as `worker::run` makes it: records, then files.
    fn pass(&mut self) -> blobs::Stepped {
        let keys = self.keys();
        let (db, store, _) = self.vault.workspace().unwrap();
        self.link.step(db, &keys, false).unwrap();
        self.link.blobs(db, store, &keys, self.policy, &|| true).unwrap()
    }

    /// A pass, then what Swift does when told: send and fetch records, then move pieces.
    fn round(&mut self) {
        for _ in 0..2 {
            self.pass();
            self.engine.queue(&self.link);
            self.engine.send(&self.link);
            self.engine.pull(&self.link);
            self.pieces.run(&self.link);
        }
    }

    /// Adds a document from `content` and returns its id and its version's file name.
    fn add(&mut self, name: &str, content: impl Read) -> (String, String) {
        let (db, store, _) = self.vault.workspace().unwrap();
        let staged = store.stage_from(content, &|| true).unwrap();
        let batch = Batch::begin(db, "Add").unwrap();
        let id = documents::add_in(&batch, store, vec![(&staged, row! { "name" => name }, true)], &[])
            .unwrap()
            .unwrap();
        batch.commit(None).unwrap();
        (id, staged.file.clone())
    }

    /// The sha256 of a document's content as this device reads it.
    fn read_sha(&mut self, document: &str) -> crate::error::Result<String> {
        let (file, wrapped, size): (String, Vec<u8>, i64) = self
            .db()
            .query_row(
                "SELECT v.file, v.wrapped_key, v.size FROM document d
                 JOIN document_version v ON v.id = d.current_version_id WHERE d.id = ?1",
                [document],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let mut hash = Sha256::new();
        self.vault.files().unwrap().stream(&file, &wrapped, size as u64, &|| true, |bytes| {
            hash.update(bytes);
            Ok(())
        })?;
        Ok(hex::encode(hash.finalize()))
    }

    /// What the documents list says about where the file is.
    fn local(&mut self, document: &str) -> String {
        self.db()
            .query_row(
                "SELECT CASE WHEN b.state = 'fetch' THEN 'cloud' ELSE 'here' END FROM document d
                 JOIN document_version v ON v.id = d.current_version_id
                 LEFT JOIN sync_blob b ON b.file = v.file WHERE d.id = ?1",
                [document],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn download(&mut self, file: &str) -> blobs::Download {
        let keys = self.keys();
        let (db, store, _) = self.vault.workspace().unwrap();
        blobs::download(Some(&self.link.folder), db, &keys, store, file, self.policy).unwrap()
    }

    fn blob_state(&mut self, file: &str) -> Option<String> {
        use rusqlite::OptionalExtension;
        self.db()
            .query_row("SELECT state FROM sync_blob WHERE file = ?1", [file], |r| r.get(0))
            .optional()
            .unwrap()
    }
}

/// Two Macs that hold one vault: B's folder is a copy of A's from before sync was turned on.
fn two(policy_b: Policy) -> (FakeCloud, Mac, Mac) {
    let cloud = FakeCloud::new();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    {
        let mut vault = Vault::new(dir_a.path().join("app")).unwrap();
        vault.create(GOOD).unwrap();
        vault.lock();
    }
    copy_dir(&dir_a.path().join("app"), &dir_b.path().join("app"));
    let a = Mac::open(&cloud, dir_a, Policy::Eager);
    let b = Mac::open(&cloud, dir_b, policy_b);
    (cloud, a, b)
}

fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..4 {
        a.round();
        b.round();
    }
}

/// Bytes that don't repeat, without holding them all in memory.
struct Noise {
    left: u64,
    state: u64,
}

impl Noise {
    fn new(size: u64, seed: u64) -> Self {
        Self { left: size, state: seed | 1 }
    }
}

impl Read for Noise {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = (buffer.len() as u64).min(self.left) as usize;
        for chunk in buffer[..n].chunks_mut(8) {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 7;
            self.state ^= self.state << 17;
            chunk.copy_from_slice(&self.state.to_le_bytes()[..chunk.len()]);
        }
        self.left -= n as u64;
        Ok(n)
    }
}

fn noise_sha(size: u64, seed: u64) -> String {
    let mut hash = Sha256::new();
    std::io::copy(&mut Noise::new(size, seed), &mut hash).unwrap();
    hex::encode(hash.finalize())
}

fn pieces_in_cloud(cloud: &FakeCloud, keys: &SyncKeys) -> usize {
    cloud.names(&keys.zone_name(Zone::Blobs)).len()
}

fn a_file_crosses(size: u64) {
    let (cloud, mut a, mut b) = two(Policy::Eager);
    let (document, file) = a.add("Application.pdf", Noise::new(size, 7));
    let expected = noise_sha(size, 7);
    assert_eq!(a.read_sha(&document).unwrap(), expected);
    settle(&mut a, &mut b);
    let pieces = blobs::pieces(crate::vault::store::sealed_len(size)) as usize;
    assert_eq!(pieces_in_cloud(&cloud, &a.keys()), pieces, "one record per piece, in the blob zone");
    // The version's record in the data zone says where the file is, sealed.
    let keys = a.keys();
    let version: String =
        a.db().query_row("SELECT id FROM document_version WHERE file = ?1", [&file], |r| r.get(0)).unwrap();
    let name = keys.record_name("document_version", &version);
    let stored = cloud.get(&keys.zone_name(Zone::Data), &name).expect("the version's record is in the cloud");
    let opened = record::open(&keys, &keys.zone_name(Zone::Data), &name, &stored.bytes).unwrap();
    let blob = opened.blob.expect("the record carries the file's place");
    let on_disk = fs::read(a.root.join("vault/files").join(&file)).unwrap();
    assert_eq!((blob.chunks as usize, blob.length), (pieces, on_disk.len() as u64));
    assert_eq!(blob.sha256.to_vec(), Sha256::digest(&on_disk).to_vec());
    // B downloaded it on its own and reads the same content.
    assert_eq!(b.local(&document), "here");
    assert_eq!(b.read_sha(&document).unwrap(), expected);
    assert_eq!(fs::read(b.root.join("vault/files").join(&file)).unwrap(), on_disk, "byte for byte");
    for mac in [&a, &b] {
        for part in [Part::Out, Part::Want, Part::In] {
            assert!(Pieces::queued(&mac.link, part).is_empty(), "{part:?} is empty once done");
        }
    }
    assert_eq!(a.blob_state(&file).as_deref(), Some("here"));
    assert_eq!(b.blob_state(&file).as_deref(), Some("here"));
}

#[test]
fn a_file_added_on_one_mac_opens_on_the_other_with_the_same_sha256() {
    // Three pieces, the last one short.
    a_file_crosses(2 * PIECE + 12_345);
}

/// The acceptance size. Run it with `cargo test -- --ignored two_hundred`.
#[test]
#[ignore = "moves 200 MB through the disk several times"]
fn two_hundred_megabytes_cross_and_match() {
    a_file_crosses(200_000_000);
}

#[test]
fn an_upload_cut_short_resumes_after_a_restart_without_a_second_copy() {
    let (cloud, mut a, mut b) = two(Policy::Eager);
    let size = 4 * PIECE + 99;
    let (document, file) = a.add("Scan.pdf", Noise::new(size, 11));
    a.pieces.quit_after = Some(2);
    a.round();
    let keys = a.keys();
    assert_eq!(pieces_in_cloud(&cloud, &keys), 2, "the app quit after two pieces");
    // One more piece reached iCloud, but the app quit before it heard back.
    let left = Pieces::queued(&a.link, Part::Out);
    assert_eq!(left.len(), 3);
    let bytes = fs::read(a.link.folder.blobs().join("out").join(&left[0])).unwrap();
    cloud.save(&keys.zone_name(Zone::Blobs), &left[0], bytes, None);
    // Launch again: a new link and new engines over the same folders.
    a.link = Link::new(Folder::new(a.root.join("sync")));
    a.engine = Engine::new(&cloud, &keys);
    a.pieces = Pieces::new(&cloud, &keys);
    settle(&mut a, &mut b);
    let pieces = blobs::pieces(crate::vault::store::sealed_len(size)) as usize;
    assert_eq!(pieces, 5);
    assert_eq!(pieces_in_cloud(&cloud, &keys), pieces);
    assert_eq!(a.pieces.saves, 2, "after the restart only the two pieces never sent were saved");
    assert_eq!(a.blob_state(&file).as_deref(), Some("here"));
    assert_eq!(b.read_sha(&document).unwrap(), noise_sha(size, 11));
}

#[test]
fn a_file_not_downloaded_is_listed_so_and_unlock_does_not_quarantine_it() {
    let (_cloud, mut a, mut b) = two(Policy::OnDemand);
    let size = PIECE + 5;
    let (document, file) = a.add("Card.png", Noise::new(size, 3));
    settle(&mut a, &mut b);
    // iOS lists it, and downloads nothing until it is opened.
    assert_eq!(b.local(&document), "cloud");
    assert_eq!(b.download(&file).state, "cloud");
    assert!(Pieces::queued(&b.link, Part::Want).is_empty());
    assert_eq!(b.read_sha(&document), Err(crate::error::AppError::Damaged), "no file yet");
    assert!(b.blob_state(&file).is_some_and(|s| s == "fetch"));
    assert!(blobs::not_downloaded(b.db(), &file).unwrap(), "the page says not downloaded, not damaged");
    // Unlock runs the quarantine, which leaves a listed file alone, downloaded or not.
    b.vault.lock();
    b.vault.unlock_passphrase(GOOD).unwrap();
    let quarantine = b.root.join("vault/quarantine");
    assert!(!quarantine.exists() || fs::read_dir(&quarantine).unwrap().next().is_none());
    assert_eq!(b.local(&document), "cloud");
    // Opening it asks for it. The first piece arrives, then the app locks and unlocks before the second.
    blobs::want(b.db(), &file).unwrap();
    b.pass();
    let asked = Pieces::queued(&b.link, Part::Want);
    assert_eq!(asked.len(), 2);
    assert_eq!(b.download(&file).state, "downloading");
    let stored = b.pieces.cloud.get(&b.keys().zone_name(Zone::Blobs), &asked[0]).unwrap();
    let asset = b.pieces.cache.path().join("one");
    fs::write(&asset, &stored.bytes).unwrap();
    assert!(b.link.on_blob(note::GOT, &asked[0], Some(&asset)));
    assert_eq!((b.download(&file).done, b.download(&file).total), (1, 2));
    b.vault.lock();
    b.vault.unlock_passphrase(GOOD).unwrap();
    assert_eq!(Pieces::queued(&b.link, Part::In), [asked[0].clone()], "the piece waits through the unlock");
    b.round();
    assert_eq!(b.download(&file).state, "here");
    assert_eq!(b.local(&document), "here");
    assert_eq!(b.read_sha(&document).unwrap(), noise_sha(size, 3));
}

#[test]
fn a_purge_deletes_every_piece_of_the_file_and_the_file_on_both_macs() {
    let (cloud, mut a, mut b) = two(Policy::Eager);
    let (document, file) = a.add("Old.pdf", Noise::new(2 * PIECE, 5));
    let (kept, _) = a.add("Keep.pdf", Noise::new(100, 6));
    settle(&mut a, &mut b);
    let keys = a.keys();
    let before = pieces_in_cloud(&cloud, &keys);
    assert_eq!(before, 4, "three pieces and one");
    let batch = {
        let db = a.db();
        let batch = Batch::begin(db, "Delete").unwrap();
        batch.trash("document", &document).unwrap();
        let id = batch.id.clone();
        batch.commit(None).unwrap();
        id
    };
    a.vault.purge(vec![batch], GOOD).unwrap();
    settle(&mut a, &mut b);
    let ours: Vec<String> = (0..3).map(|n| keys.chunk_name(&file, n)).collect();
    let left = cloud.names(&keys.zone_name(Zone::Blobs));
    assert!(ours.iter().all(|n| !left.contains(n)), "no piece of the purged file is left");
    assert_eq!(left.len(), 1, "the other file keeps its piece");
    for mac in [&mut a, &mut b] {
        mac.vault.clean_up();
        assert!(!mac.root.join("vault/files").join(&file).exists());
        assert_eq!(mac.blob_state(&file), None);
        assert!(Pieces::queued(&mac.link, Part::Drop).is_empty());
        assert!(mac.read_sha(&kept).is_ok());
    }
    assert_eq!(
        records::count(b.db(), "SELECT count(*) FROM document_version WHERE file = ?1", [&file]).unwrap(),
        0
    );
}

#[test]
fn pieces_the_blob_zone_lost_go_up_again() {
    let (cloud, mut a, mut b) = two(Policy::OnDemand);
    let (document, file) = a.add("Lease.pdf", Noise::new(PIECE + 1, 9));
    settle(&mut a, &mut b);
    let keys = a.keys();
    let zone = keys.zone_name(Zone::Blobs);
    // Something removed one piece, such as a purge on a device whose restore came back later.
    assert!(cloud.delete(&zone, &keys.chunk_name(&file, 1)));
    settle(&mut a, &mut b);
    assert_eq!(pieces_in_cloud(&cloud, &keys), 2, "A noticed and sent it again");
    blobs::want(b.db(), &file).unwrap();
    settle(&mut a, &mut b);
    assert_eq!(b.read_sha(&document).unwrap(), noise_sha(PIECE + 1, 9));
}

#[test]
fn a_damaged_download_is_tried_again_then_counted() {
    let (cloud, mut a, mut b) = two(Policy::Eager);
    let (document, file) = a.add("Bill.pdf", Noise::new(1000, 4));
    a.round();
    let keys = a.keys();
    let name = keys.chunk_name(&file, 0);
    let zone = keys.zone_name(Zone::Blobs);
    let mut bad = cloud.get(&zone, &name).unwrap().bytes;
    bad[20] ^= 1;
    cloud.delete(&zone, &name);
    cloud.save(&zone, &name, bad, None);
    for _ in 0..6 {
        b.round();
    }
    assert_eq!(b.blob_state(&file).as_deref(), Some("lost"), "three tries, then it counts as damaged");
    assert!(!b.root.join("vault/files").join(&file).exists(), "a copy that doesn't match is never kept");
    assert_eq!(b.link.transport(true).damaged_files, 1);
    assert!(b.read_sha(&document).is_err());
}

#[test]
fn a_version_record_carries_where_its_file_is_next_to_keys_it_does_not_know() {
    use ciborium::value::Value;
    let blob = record::Blob { chunks: 3, length: 2 * PIECE + 1, sha256: [7; 32] };
    let written = record::Record {
        format: record::SYNC_FORMAT,
        table: "document_version".into(),
        id: "v1".into(),
        values: Default::default(),
        clocks: Default::default(),
        batch: None,
        label: None,
        tombstone: None,
        blob: Some(blob.clone()),
        extra: vec![(Value::Text("later".into()), Value::Bool(true))],
    };
    let read = record::Record::decode(&written.encode().unwrap()).unwrap();
    assert_eq!(read, written);
    assert_eq!(read.blob, Some(blob));
    // Pieces: 8 MiB each, at least one.
    assert_eq!((blobs::pieces(0), blobs::pieces(PIECE), blobs::pieces(PIECE + 1)), (1, 1, 2));
}

#[test]
fn notes_with_names_that_are_not_ours_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let folder = Folder::new(dir.path().join("sync"));
    for bad in ["../x", "", &"A".repeat(64)] {
        assert!(blobs::on_note(&folder, note::SEEN, bad, None).is_err());
    }
    assert!(blobs::on_note(&folder, 99, &"a".repeat(64), None).is_err());
    assert!(blobs::on_note(&folder, note::GOT, &"a".repeat(64), None).is_err(), "a download needs its file");
    blobs::on_note(&folder, note::SEEN, &"a".repeat(64), None).unwrap();
    assert_eq!(Folder::names(&folder.blobs().join("seen")), ["a".repeat(64)]);
}
