//! Document files in the blob zone (spec, "Documents").
//!
//! A stored file is already ciphertext (`NSFILE01`, `vault/store.rs`), so it goes up byte for byte, cut
//! into pieces of `PIECE` bytes. Each piece is one record in the blob zone, named `HMAC(name key,
//! "file:<file>:<n>")`, holding the bytes as an asset. The `document_version` record carries the piece
//! count, the length and the sha256 of the stored file (`record::Blob`). It is sealed, so a device that
//! downloads the pieces can check them before it keeps the file. A piece's content never changes for its
//! name, so sending one again after a crash finds it there and makes no second copy.
//!
//! `sync_blob` holds what this device knows of each file:
//! - `send`: the file is here and its pieces are going up.
//! - `here`: the file is here and in iCloud.
//! - `fetch`: another device added it and it isn't downloaded yet.
//! - `lost`: the file isn't here and no record said where it is, or the copy here is damaged.
//!
//! The pieces travel through `sync/blobs/`, outside the vault, so CloudKit can move them while the vault
//! is locked. Swift reads `out`, `want` and `drop`, and its callbacks (`on_note`) write the rest:
//! - `out/<name>`: a piece to upload.
//! - `want/<name>`: a piece to download.
//! - `in/<name>`: a downloaded piece.
//! - `drop/<name>`: a piece record to delete, after a purge.
//! - `seen/<name>`: a piece the blob zone holds, from Swift's fetch of the zone without its assets.
//! - `gone/<name>`: a piece the blob zone lost, for the worker.
//!
//! The Mac downloads every file (`Policy::Eager`). iOS downloads a file when the user opens it
//! (`Policy::OnDemand`, owner decision 9). Until then the documents list shows it as not downloaded, and
//! unlock leaves it alone: the quarantine only takes files that no row lists.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::{
    folder::{self, Folder, valid_name},
    keys::SyncKeys,
    record::{Blob, Field, Record},
};
use crate::{
    error::{AppError, Result},
    vault::store::{self, Alive, Store},
};

/// `sync_blob` holds, for each stored file this device knows of, where it is (see the module notes). It
/// is device-only. It only adds to the schema, and running this twice changes nothing.
pub const MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS sync_blob (
    file TEXT PRIMARY KEY,
    version_id TEXT NOT NULL,
    length INTEGER,
    sha256 TEXT,
    state TEXT NOT NULL CHECK (state IN ('send', 'here', 'fetch', 'lost')),
    wanted INTEGER NOT NULL DEFAULT 0,
    tries INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;";

/// The size of a piece: 8 MiB (spec, "Documents").
pub const PIECE: u64 = 8 * 1024 * 1024;
/// File bytes one pass reads to check and measure new files.
const PREPARE_BUDGET: u64 = 512 * 1024 * 1024;
/// Piece bytes waiting in `out/` at most, so a large first upload doesn't double the vault on disk.
const OUT_BUDGET: u64 = 256 * 1024 * 1024;
/// Piece bytes asked for or downloaded and not put together yet, at most.
const IN_BUDGET: u64 = 512 * 1024 * 1024;
/// File bytes one pass puts together. The worker holds the vault while it does.
const RECEIVE_BUDGET: u64 = 256 * 1024 * 1024;
/// Downloads whose pieces don't match the record. After this many, the file counts as damaged here.
const MAX_TRIES: i64 = 3;

/// How many pieces a stored file of `length` bytes has. An empty file still has one.
pub fn pieces(length: u64) -> u32 {
    u32::try_from(length.div_ceil(PIECE).max(1)).unwrap_or(u32::MAX)
}

/// Which files this device downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Every file, as soon as its pieces are in iCloud. The Mac, which keeps the backups.
    Eager,
    /// Only files the user opened. iOS.
    OnDemand,
}

#[cfg(target_os = "ios")]
pub const POLICY: Policy = Policy::OnDemand;
#[cfg(not(target_os = "ios"))]
pub const POLICY: Policy = Policy::Eager;

/// The parts of `sync/blobs/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Out,
    Want,
    In,
    Drop,
    Seen,
    Gone,
}

impl Part {
    pub const ALL: [Part; 6] = [Part::Out, Part::Want, Part::In, Part::Drop, Part::Seen, Part::Gone];

    pub fn dir(self) -> &'static str {
        match self {
            Part::Out => "out",
            Part::Want => "want",
            Part::In => "in",
            Part::Drop => "drop",
            Part::Seen => "seen",
            Part::Gone => "gone",
        }
    }
}

fn path(folder: &Folder, part: Part, name: &str) -> PathBuf {
    folder.blobs().join(part.dir()).join(name)
}

fn names(folder: &Folder, part: Part) -> BTreeSet<String> {
    Folder::names(&folder.blobs().join(part.dir())).into_iter().collect()
}

fn mark(folder: &Folder, part: Part, name: &str) -> Result<()> {
    folder::write(&path(folder, part, name), b"", true)
}

fn unmark(folder: &Folder, part: Part, name: &str) -> Result<()> {
    folder::remove(&path(folder, part, name))
}

/// What Swift reports about one piece. These match `swift/shared/Sync.swift`.
pub mod note {
    /// The blob zone holds the piece.
    pub const SEEN: i32 = 1;
    /// The blob zone doesn't hold it (deleted, or never there).
    pub const GONE: i32 = 2;
    /// It was uploaded, or was already there.
    pub const SENT: i32 = 3;
    /// It was downloaded, to the path given.
    pub const GOT: i32 = 4;
    /// Its record was deleted.
    pub const DELETED: i32 = 5;
    /// The blob zone was deleted. Every file here goes up again. No name.
    pub const ZONE_GONE: i32 = 6;
}

/// A note from Swift about one piece. Called while the vault may be locked: it only touches `sync/blobs/`.
pub fn on_note(folder: &Folder, kind: i32, name: &str, from: Option<&Path>) -> Result<()> {
    if !valid_name(name) {
        return Err(AppError::Storage);
    }
    folder.create()?;
    match kind {
        note::SEEN => mark(folder, Part::Seen, name),
        note::GONE => {
            unmark(folder, Part::Seen, name)?;
            unmark(folder, Part::Want, name)?;
            mark(folder, Part::Gone, name)
        }
        // Seen first: in between, the worker would find the piece neither queued nor seen and queue it again.
        note::SENT => {
            mark(folder, Part::Seen, name)?;
            unmark(folder, Part::Out, name)
        }
        note::GOT => {
            let bytes = fs::read(from.ok_or(AppError::Storage)?)?;
            folder::write(&path(folder, Part::In, name), &bytes, true)?;
            unmark(folder, Part::Want, name)
        }
        note::DELETED => {
            unmark(folder, Part::Drop, name)?;
            unmark(folder, Part::Seen, name)
        }
        _ => Err(AppError::Storage),
    }
}

/// Where a file is in the blob zone, for its `document_version` record. `None` until this device knows.
pub fn info(db: &Connection, file: &str) -> Result<Option<Blob>> {
    let found: Option<(i64, String)> = db
        .prepare_cached(
            "SELECT length, sha256 FROM sync_blob WHERE file = ?1 AND length IS NOT NULL AND sha256 IS NOT NULL",
        )?
        .query_row([file], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((length, sha256)) = found else { return Ok(None) };
    let length = u64::try_from(length).map_err(|_| AppError::Damaged)?;
    let sha256 = hex::decode(&sha256).ok().and_then(|b| b.try_into().ok()).ok_or(AppError::Damaged)?;
    Ok(Some(Blob { chunks: pieces(length), length, sha256 }))
}

/// Keeps where a fetched `document_version`'s file is, when this device holds the row and doesn't know yet.
/// Runs in the apply's transaction, after the row was written.
pub fn learn(tx: &Connection, record: &Record) -> Result<()> {
    if record.table != "document_version" || record.tombstone.is_some() {
        return Ok(());
    }
    let (Some(blob), Some(Field::Text(file))) = (&record.blob, record.values.get("file")) else {
        return Ok(());
    };
    // A record that doesn't add up is ignored, and the file stays missing here.
    if !store::valid_file(file)
        || blob.chunks != pieces(blob.length)
        || blob.length > store::sealed_len(store::MAX_SIZE)
    {
        return Ok(());
    }
    let listed: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM document_version WHERE id = ?1 AND file = ?2)",
        [&record.id, file],
        |r| r.get(0),
    )?;
    if !listed {
        return Ok(());
    }
    tx.prepare_cached(
        "INSERT INTO sync_blob (file, version_id, length, sha256, state) VALUES (?1, ?2, ?3, ?4, 'fetch')
         ON CONFLICT (file) DO UPDATE SET length = excluded.length, sha256 = excluded.sha256, state = 'fetch',
             tries = 0
         WHERE sync_blob.state = 'lost'",
    )?
    .execute(params![file, record.id, blob.length as i64, hex::encode(blob.sha256)])?;
    Ok(())
}

/// The user opened a file that isn't downloaded. On iOS this is what starts its download.
pub fn want(db: &Connection, file: &str) -> Result<()> {
    db.execute("UPDATE sync_blob SET wanted = 1 WHERE file = ?1 AND state = 'fetch'", [file])?;
    Ok(())
}

/// Whether this device knows the file is in iCloud and not downloaded yet.
pub fn not_downloaded(db: &Connection, file: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM sync_blob WHERE file = ?1 AND state = 'fetch')")?
        .query_row([file], |r| r.get(0))?)
}

/// How many files other devices added that aren't downloaded here yet. Resetting the encryption keys
/// deletes the old blob zone, so it waits until this is 0.
pub fn not_here(db: &Connection) -> Result<u64> {
    crate::records::count(db, "SELECT count(*) FROM sync_blob WHERE state = 'fetch'", [])
}

/// Asks for every file that isn't downloaded here, as if each one were opened. On the Mac they come down
/// anyway; on iOS this is the way to get them all before a key reset.
pub fn want_all(db: &Connection) -> Result<u64> {
    Ok(db.execute("UPDATE sync_blob SET wanted = 1 WHERE state = 'fetch' AND wanted = 0", [])? as u64)
}

/// Where one file stands on this device, for the document page.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// `here`, `cloud` (in iCloud, not asked for), `downloading`, `waiting` (the device that added it
    /// hasn't finished uploading it) or `missing` (nobody said where it is).
    pub state: &'static str,
    /// Pieces downloaded, and how many there are.
    pub done: u32,
    pub total: u32,
}

pub fn download(
    folder: Option<&Folder>,
    db: &Connection,
    keys: &SyncKeys,
    store: &Store,
    file: &str,
    policy: Policy,
) -> Result<Download> {
    if store.has(file) {
        return Ok(Download { state: "here", done: 0, total: 0 });
    }
    let row: Option<(Option<i64>, String, bool)> = db
        .query_row("SELECT length, state, wanted FROM sync_blob WHERE file = ?1", [file], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let (Some(folder), Some((Some(length), state, wanted))) = (folder, row) else {
        return Ok(Download { state: "missing", done: 0, total: 0 });
    };
    if state != "fetch" {
        return Ok(Download { state: "missing", done: 0, total: 0 });
    }
    let all = piece_names(keys, file, length as u64);
    let (got, seen) = (names(folder, Part::In), names(folder, Part::Seen));
    let done = all.iter().filter(|n| got.contains(*n)).count() as u32;
    let total = all.len() as u32;
    let state = if policy == Policy::OnDemand && !wanted {
        "cloud"
    } else if all.iter().all(|n| got.contains(n) || seen.contains(n)) {
        "downloading"
    } else {
        "waiting"
    };
    Ok(Download { state, done, total })
}

fn piece_names(keys: &SyncKeys, file: &str, length: u64) -> Vec<String> {
    (0..pieces(length)).map(|n| keys.chunk_name(file, n)).collect()
}

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stepped {
    /// Swift has new pieces to upload, download or delete.
    pub asked: bool,
    /// Files put together from downloaded pieces.
    pub received: usize,
    /// Downloads that didn't match their record.
    pub damaged: usize,
    /// Work is left for the next pass.
    pub more: bool,
}

/// What a pass may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Everything, while the vault is unlocked.
    Full,
    /// Just before the vault locks: measure new files and queue their pieces, so they go up while it is
    /// locked. Nothing is downloaded or put together.
    Lock,
}

struct Row {
    file: String,
    length: Option<u64>,
    sha256: Option<String>,
    state: String,
    wanted: bool,
    tries: i64,
}

/// One pass over the files, with the vault unlocked: measure new ones, follow what the blob zone lost,
/// delete the pieces of purged ones, queue uploads, ask for downloads and put downloaded files together.
#[allow(clippy::too_many_arguments)]
pub fn step(
    folder: &Folder,
    db: &Connection,
    store: &Store,
    keys: &SyncKeys,
    policy: Policy,
    reset: bool,
    mode: Mode,
    alive: Alive,
) -> Result<Stepped> {
    let mut out = Stepped::default();
    folder.create()?;
    if reset {
        // The blob zone is new or empty: every file here goes up again.
        db.execute("UPDATE sync_blob SET state = 'send' WHERE state = 'here'", [])?;
        for part in [Part::Seen, Part::Gone] {
            Folder::clear(&folder.blobs().join(part.dir()))?;
        }
    }
    out.more |= prepare(db, store, alive)?;
    follow_gone(folder, db, keys)?;
    out.asked |= drop_purged(folder, db, keys)?;
    let rows: Vec<Row> = {
        let mut query = db.prepare_cached(
            "SELECT b.file, b.length, b.sha256, b.state, b.wanted, b.tries FROM sync_blob b
             LEFT JOIN document_version v ON v.file = b.file
             WHERE b.state <> 'here' ORDER BY b.wanted DESC, v.added_at, b.file",
        )?;
        query
            .query_map([], |r| {
                Ok(Row {
                    file: r.get(0)?,
                    length: r.get::<_, Option<i64>>(1)?.map(|n| n as u64),
                    sha256: r.get(2)?,
                    state: r.get(3)?,
                    wanted: r.get(4)?,
                    tries: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    // Swift's callbacks mark the next state before they clear the last one (seen, then out; in, then want),
    // so reading the last state first never finds a piece in neither.
    let queued = names(folder, Part::Out);
    let seen = names(folder, Part::Seen);
    let asked = names(folder, Part::Want);
    let got = names(folder, Part::In);
    let mut keep_out = BTreeSet::new();
    let mut keep_in = BTreeSet::new();
    let mut out_bytes: u64 = queued.iter().map(|n| size(&path(folder, Part::Out, n))).sum();
    let mut in_flight: u64 =
        got.iter().map(|n| size(&path(folder, Part::In, n))).sum::<u64>() + asked.len() as u64 * PIECE;
    let mut received_bytes = 0;
    for row in rows {
        match row.state.as_str() {
            "lost" => {
                // The file came back, for example from a backup: measure it again.
                if store.has(&row.file) {
                    db.execute("DELETE FROM sync_blob WHERE file = ?1 AND state = 'lost'", [&row.file])?;
                    out.more = true;
                }
            }
            "send" => {
                let Some(length) = row.length else { continue };
                if !store.has(&row.file) {
                    set_state(db, &row.file, "lost")?;
                    continue;
                }
                let all = piece_names(keys, &row.file, length);
                if all.iter().all(|n| seen.contains(n)) {
                    for name in &all {
                        unmark(folder, Part::Out, name)?;
                    }
                    set_state(db, &row.file, "here")?;
                    continue;
                }
                keep_out.extend(all.iter().cloned());
                for (n, name) in all.iter().enumerate() {
                    if seen.contains(name) || queued.contains(name) {
                        continue;
                    }
                    let offset = n as u64 * PIECE;
                    let piece = length.saturating_sub(offset).min(PIECE);
                    if out_bytes > 0 && out_bytes + piece > OUT_BUDGET {
                        out.more = true;
                        break;
                    }
                    let bytes = store.piece(&row.file, offset, PIECE)?;
                    if bytes.len() as u64 != piece {
                        // The file changed under it. It is checked again from the start.
                        db.execute("DELETE FROM sync_blob WHERE file = ?1", [&row.file])?;
                        out.more = true;
                        break;
                    }
                    folder::write(&path(folder, Part::Out, name), &bytes, true)?;
                    out_bytes += piece;
                    out.asked = true;
                }
            }
            "fetch" => {
                let (Some(length), Some(sha256)) = (row.length, row.sha256.as_deref()) else { continue };
                let all = piece_names(keys, &row.file, length);
                if store.has(&row.file) {
                    set_state(db, &row.file, "here")?;
                    continue;
                }
                keep_in.extend(all.iter().cloned());
                if mode == Mode::Lock {
                    continue;
                }
                if all.iter().all(|n| got.contains(n)) {
                    if received_bytes > 0 && received_bytes + length > RECEIVE_BUDGET {
                        out.more = true;
                        continue;
                    }
                    let parts: Vec<PathBuf> = all.iter().map(|n| path(folder, Part::In, n)).collect();
                    let kept = store.receive(&row.file, &parts, length, sha256, alive)?;
                    received_bytes += length;
                    for name in &all {
                        unmark(folder, Part::In, name)?;
                    }
                    in_flight = in_flight.saturating_sub(length);
                    if kept {
                        set_state(db, &row.file, "here")?;
                        out.received += 1;
                    } else if row.tries + 1 >= MAX_TRIES {
                        set_state(db, &row.file, "lost")?;
                        out.damaged += 1;
                    } else {
                        db.execute("UPDATE sync_blob SET tries = tries + 1 WHERE file = ?1", [&row.file])?;
                        out.more = true;
                    }
                    continue;
                }
                if policy == Policy::OnDemand && !row.wanted {
                    continue;
                }
                for name in &all {
                    if got.contains(name) || asked.contains(name) || !seen.contains(name) {
                        continue;
                    }
                    if in_flight > 0 && in_flight + PIECE > IN_BUDGET {
                        out.more = true;
                        break;
                    }
                    mark(folder, Part::Want, name)?;
                    in_flight += PIECE;
                    out.asked = true;
                }
            }
            _ => {}
        }
    }
    // Pieces of files this device no longer sends or fetches, such as purged ones.
    for name in queued.iter().filter(|n| !keep_out.contains(*n)) {
        unmark(folder, Part::Out, name)?;
    }
    for (part, found) in [(Part::In, &got), (Part::Want, &asked)] {
        for name in found.iter().filter(|n| !keep_in.contains(*n)) {
            unmark(folder, part, name)?;
        }
    }
    Ok(out)
}

fn size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

fn set_state(db: &Connection, file: &str, state: &str) -> Result<()> {
    db.execute("UPDATE sync_blob SET state = ?2, tries = 0 WHERE file = ?1", [file, state])?;
    Ok(())
}

/// Measures the files no row in `sync_blob` covers yet: the ones this device added, and every file when
/// sync was just turned on. Each is read once and checked against its content's sha256. Returns whether
/// files are left for the next pass.
fn prepare(db: &Connection, store: &Store, alive: Alive) -> Result<bool> {
    let rows: Vec<(String, String, Vec<u8>, i64, String)> = {
        let mut query = db.prepare_cached(
            "SELECT v.id, v.file, v.wrapped_key, v.size, v.sha256 FROM document_version v
             WHERE NOT EXISTS (SELECT 1 FROM sync_blob b WHERE b.file = v.file) ORDER BY v.added_at, v.id",
        )?;
        query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut used: u64 = 0;
    for (version, file, wrapped, size, sha256) in rows {
        let size = u64::try_from(size).map_err(|_| AppError::Damaged)?;
        if used > 0 && used + size > PREPARE_BUDGET {
            return Ok(true);
        }
        let measured = if store.has(&file) {
            match store.digest((&file, &wrapped, size), &sha256, alive) {
                Ok(found) => Some(found),
                // A damaged copy is never sent. Another device may still have a good one.
                Err(AppError::Damaged) => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        used += size;
        let (state, length, digest) = match measured {
            Some((length, digest)) => ("send", Some(length as i64), Some(digest)),
            None => ("lost", None, None),
        };
        db.prepare_cached(
            "INSERT INTO sync_blob (file, version_id, length, sha256, state) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (file) DO NOTHING",
        )?
        .execute(params![file, version, length, digest, state])?;
    }
    Ok(false)
}

/// The blob zone lost pieces of files this device holds: they go up again.
fn follow_gone(folder: &Folder, db: &Connection, keys: &SyncKeys) -> Result<()> {
    let gone = names(folder, Part::Gone);
    if gone.is_empty() {
        return Ok(());
    }
    let here: Vec<(String, i64)> = {
        let mut query = db.prepare_cached(
            "SELECT file, length FROM sync_blob WHERE state = 'here' AND length IS NOT NULL",
        )?;
        query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (file, length) in here {
        if piece_names(keys, &file, length as u64).iter().any(|n| gone.contains(n)) {
            set_state(db, &file, "send")?;
        }
    }
    for name in gone {
        unmark(folder, Part::Gone, &name)?;
    }
    Ok(())
}

/// Deletes the pieces of files whose `document_version` was purged, once its tombstone reached iCloud, so
/// another device never finds the pieces gone while the row is still there. Returns whether it asked Swift
/// to delete anything.
fn drop_purged(folder: &Folder, db: &Connection, keys: &SyncKeys) -> Result<bool> {
    let purged: Vec<(String, Option<i64>)> = {
        let mut query = db.prepare_cached(
            "SELECT b.file, b.length FROM sync_blob b
             WHERE NOT EXISTS (SELECT 1 FROM document_version v WHERE v.file = b.file)
               AND NOT EXISTS (SELECT 1 FROM sync_row r
                   WHERE r.tbl = 'document_version' AND r.row_id = b.version_id AND r.dirty = 1)",
        )?;
        query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let mut asked = false;
    for (file, length) in purged {
        // Without a length this device never knew the pieces. The device that sent them deletes them.
        if let Some(length) = length {
            for name in piece_names(keys, &file, length as u64) {
                for part in [Part::Out, Part::Want, Part::In, Part::Seen] {
                    unmark(folder, part, &name)?;
                }
                mark(folder, Part::Drop, &name)?;
                asked = true;
            }
        }
        db.execute("DELETE FROM sync_blob WHERE file = ?1", [&file])?;
    }
    // A purged file can come back, restored on another device. Its pieces stay then.
    let dropping = names(folder, Part::Drop);
    if !dropping.is_empty() {
        let live: Vec<(String, i64)> = {
            let mut query =
                db.prepare_cached("SELECT file, length FROM sync_blob WHERE length IS NOT NULL")?;
            query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (file, length) in live {
            for name in piece_names(keys, &file, length as u64) {
                if dropping.contains(&name) {
                    unmark(folder, Part::Drop, &name)?;
                }
            }
        }
    }
    Ok(asked)
}
