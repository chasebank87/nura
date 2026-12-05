//! The outbox: each dirty row sealed into its record as soon as the worker sees it, in `sync/outbox/`
//! outside SQLCipher. CloudKit sends from there while the vault is locked, and the vault learns what was
//! sent at the next unlock (spec, "Transport").
//!
//! A row moves through three states. Dirty in `sync_row`: it changed and waits to be sealed. Sealed: its
//! record is in the outbox and `sync_out` holds the clocks and digest that were sealed. Sent: CloudKit
//! saved exactly those bytes, so `mark_sent` clears the dirty flag, unless the row changed again since.

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::{
    folder::{self, Folder, valid_name},
    keys::SyncKeys,
    record::{self, Record},
};
use crate::error::{AppError, Reason, Result};

/// `sync_out` holds, for each row in the outbox, its record name and the clocks and digest of the sealed
/// bytes there. It only adds to the schema, and running this twice changes nothing.
pub const MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS sync_out (
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    name TEXT NOT NULL UNIQUE,
    clocks TEXT NOT NULL,
    digest BLOB NOT NULL,
    PRIMARY KEY (tbl, row_id)
) STRICT, WITHOUT ROWID;";

/// CloudKit refuses a request of more than 400 records, and its engine sends about 1.5 MB at a time
/// (ticket 02). One send stays under both.
pub const MAX_RECORDS: usize = 350;
pub const MAX_BYTES: usize = 1_500_000;
const _: () = assert!(MAX_RECORDS < 400);

/// Whether a record of `next` bytes still fits in a send that holds `records` records of `bytes` bytes.
/// The first record always fits: the largest record (960 KiB) is under the byte limit on its own.
pub fn fits(records: usize, bytes: usize, next: usize) -> bool {
    records == 0 || (records < MAX_RECORDS && bytes.saturating_add(next) <= MAX_BYTES)
}

/// Held while an outbox file is written, or compared and removed. Without it, an answer for an older copy
/// could remove a newer copy the worker had just written, and that change would wait for the next unlock.
static FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn files() -> std::sync::MutexGuard<'static, ()> {
    FILES.lock().unwrap_or_else(|e| e.into_inner())
}

fn digest(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

/// What one flush did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Flushed {
    /// Records written to the outbox.
    pub queued: usize,
    /// Rows whose record is over the largest size a record may have, by table and id.
    pub too_large: Vec<(String, String)>,
}

/// Seals every dirty row whose current clocks are not in the outbox yet. Rows with a fetched copy parked
/// here wait: sending them would put this device's copy over a newer one it could not merge. So does a
/// document version whose file the blob pass hasn't measured yet: its record carries where the file is.
pub fn flush(folder: &Folder, db: &Connection, keys: &SyncKeys) -> Result<Flushed> {
    let mut out = Flushed::default();
    let rows: Vec<(String, String, String)> = {
        let mut query = db.prepare_cached(
            "SELECT r.tbl, r.row_id, r.clocks FROM sync_row r
             LEFT JOIN sync_out o ON o.tbl = r.tbl AND o.row_id = r.row_id
             WHERE r.dirty = 1 AND (o.clocks IS NULL OR o.clocks <> r.clocks)
               AND NOT EXISTS (SELECT 1 FROM sync_parked p WHERE p.tbl = r.tbl AND p.row_id = r.row_id)
               AND NOT (r.tbl = 'document_version' AND EXISTS (SELECT 1 FROM document_version v
                   WHERE v.id = r.row_id AND NOT EXISTS (SELECT 1 FROM sync_blob b WHERE b.file = v.file)))
             ORDER BY r.tbl, r.row_id",
        )?;
        query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
    };
    if rows.is_empty() {
        return Ok(out);
    }
    folder.create()?;
    let tx = db.unchecked_transaction()?;
    for (table, row_id, clocks) in rows {
        let Some(record) = Record::read(&tx, &table, &row_id)? else {
            // Nothing is left to send for this row.
            super::mark_sent(&tx, &table, &row_id, &clocks)?;
            continue;
        };
        let sealed = match record::seal(keys, &record) {
            Ok(sealed) => sealed,
            Err(AppError::Invalid { reason: Reason::TooLong, .. }) => {
                out.too_large.push((table, row_id));
                continue;
            }
            Err(error) => return Err(error),
        };
        {
            let _files = files();
            folder::write(&folder.outbox().join(&sealed.name), &sealed.bytes, false)?;
        }
        tx.prepare_cached(
            "INSERT INTO sync_out (tbl, row_id, name, clocks, digest) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (tbl, row_id) DO UPDATE SET name = excluded.name, clocks = excluded.clocks,
                 digest = excluded.digest",
        )?
        .execute(rusqlite::params![table, row_id, sealed.name, clocks, digest(&sealed.bytes)])?;
        out.queued += 1;
    }
    tx.commit()?;
    Ok(out)
}

/// Puts a record that belongs to no row, such as the zone header, in the outbox.
pub fn put(folder: &Folder, name: &str, bytes: &[u8]) -> Result<()> {
    if !valid_name(name) {
        return Err(AppError::Storage);
    }
    folder.create()?;
    let _files = files();
    folder::write(&folder.outbox().join(name), bytes, false)
}

/// After a crash the outbox can miss a file that `sync_out` lists, since outbox files skip the disk flush.
/// Those rows are sealed again. Runs once per unlock.
pub fn check(folder: &Folder, db: &Connection) -> Result<usize> {
    let names: Vec<String> = {
        let mut query = db.prepare_cached("SELECT name FROM sync_out")?;
        query.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    let mut lost = 0;
    for name in names {
        let answered = folder.sent().join(&name).exists() || folder.conflicts().join(&name).exists();
        if !answered && !folder.outbox().join(&name).exists() {
            db.prepare_cached("DELETE FROM sync_out WHERE name = ?1")?.execute([&name])?;
            lost += 1;
        }
    }
    Ok(lost)
}

/// CloudKit saved `bytes` under `name`. Called by Swift while the vault may be locked: it only touches
/// the folder. The outbox file goes if it still holds those bytes, and `sent/` keeps their digest for the
/// worker.
pub fn on_sent(folder: &Folder, name: &str, bytes: &[u8]) -> Result<()> {
    if !valid_name(name) {
        return Err(AppError::Storage);
    }
    let queued = folder.outbox().join(name);
    {
        let _files = files();
        if std::fs::read(&queued).is_ok_and(|now| now == bytes) {
            folder::remove(&queued)?;
        }
    }
    folder::write(&folder.sent().join(name), &digest(bytes), true)
}

/// CloudKit refused a save because the server holds a newer copy, which Swift already put in the inbox.
/// The queued copy is dropped, and the worker seals the row again after it merges the server's copy.
pub fn on_conflict(folder: &Folder, name: &str) -> Result<()> {
    if !valid_name(name) {
        return Err(AppError::Storage);
    }
    {
        let _files = files();
        folder::remove(&folder.outbox().join(name))?;
    }
    folder::write(&folder.conflicts().join(name), b"", true)
}

/// A copy of `name` was fetched. A copy still in the outbox was sealed before this device merged it, so it
/// is dropped as after a conflict, and the worker seals the row again after the merge. Called by Swift
/// while the vault may be locked: it only touches the folder.
pub fn on_fetched(folder: &Folder, name: &str) -> Result<()> {
    if !valid_name(name) {
        return Err(AppError::Storage);
    }
    let queued = folder.outbox().join(name);
    {
        let _files = files();
        if !queued.exists() {
            return Ok(());
        }
        folder::remove(&queued)?;
    }
    folder::write(&folder.conflicts().join(name), b"", true)
}

/// Clears the dirty flag of each row CloudKit saved, when the saved bytes are the ones last sealed for it.
/// Returns how many rows that cleared.
pub fn settle(folder: &Folder, db: &Connection) -> Result<usize> {
    let mut done = 0;
    for name in Folder::names(&folder.conflicts()) {
        db.prepare_cached("DELETE FROM sync_out WHERE name = ?1")?.execute([&name])?;
        folder::remove(&folder.conflicts().join(&name))?;
    }
    for name in Folder::names(&folder.sent()) {
        let path = folder.sent().join(&name);
        let saved = std::fs::read(&path)?;
        let row: Option<(String, String, String)> = {
            use rusqlite::OptionalExtension;
            db.prepare_cached("SELECT tbl, row_id, clocks FROM sync_out WHERE name = ?1 AND digest = ?2")?
                .query_row(rusqlite::params![name, saved], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?
        };
        if let Some((table, row_id, clocks)) = row {
            super::mark_sent(db, &table, &row_id, &clocks)?;
            db.prepare_cached("DELETE FROM sync_out WHERE name = ?1")?.execute([&name])?;
            done += 1;
        }
        folder::remove(&path)?;
    }
    Ok(done)
}

/// Sends every row again: after the zone was deleted, or after the iCloud account changed.
pub fn resend_all(folder: &Folder, db: &Connection) -> Result<()> {
    db.execute_batch(
        "UPDATE sync_row SET dirty = 1 WHERE dirty = 0; DELETE FROM sync_out; UPDATE sync_keyring SET dirty = 1;",
    )?;
    Folder::clear(&folder.outbox())?;
    Folder::clear(&folder.sent())?;
    Folder::clear(&folder.conflicts())?;
    Ok(())
}

/// Empties the outbox without marking anything sent, so this build sends nothing (a newer reader is
/// needed). The rows stay dirty for a build that may send.
pub fn hold(folder: &Folder, db: &Connection) -> Result<()> {
    db.execute("DELETE FROM sync_out", [])?;
    Folder::clear(&folder.outbox())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_stays_under_both_caps() {
        assert!(fits(0, 0, 2_000_000), "one record always goes");
        assert!(fits(1, 1_000_000, 500_000));
        assert!(!fits(1, 1_000_000, 500_001));
        assert!(fits(MAX_RECORDS - 1, 1000, 256));
        assert!(!fits(MAX_RECORDS, 1000, 256));
        assert!(!fits(2, usize::MAX, 1));
        // Filling a send one record at a time never passes either cap.
        for size in [256, 1024, 4096, 16 * 1024, 64 * 1024, 960 * 1024] {
            let (mut records, mut bytes) = (0, 0);
            while fits(records, bytes, size) {
                records += 1;
                bytes += size;
            }
            assert!(records <= MAX_RECORDS, "{size}: {records}");
            assert!(bytes <= MAX_BYTES || records == 1, "{size}: {bytes}");
        }
    }
}
