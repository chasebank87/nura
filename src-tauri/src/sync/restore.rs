//! Restoring a backup, going back to a copy from an update, or going back to a replaced vault, with sync
//! on (spec, "Backup and snapshot restore"; ticket 12).
//!
//! Each of these puts an older vault in place of the live one. Its rows carry older clocks, so a plain
//! fetch would put every newer value from iCloud back over the restored ones, and rows only the restored
//! vault has would never go out. So a swap doesn't replace iCloud, and iCloud doesn't undo the swap:
//!
//! 1. Right after the swap, `swapped` asks Swift to fetch the whole data zone again (`sync/refetch`) and
//!    notes the swap in `sync/restore.json`. The fetch can run while the vault is locked.
//! 2. At the next unlock the worker starts the restore in the vault (`begin`) and applies every fetched
//!    record in restore mode. A row only iCloud has, added on another device since, is kept as any fetched
//!    row. Where iCloud holds a newer, different value for a row the restored vault has, the restored value
//!    stays and gets a new clock from this device (`keep`), so it goes out over iCloud's. Its `change` row
//!    keeps iCloud's value as the before image, so one undo of the restore batch puts all of them back.
//!    A purge stays a purge.
//! 3. When the whole zone is in, rows iCloud didn't have are marked to send (`finish`), and sending starts
//!    again. Nothing is sent before that, so the restored vault's old copies never go over newer ones.
//!
//! The vault keeps the restore in `sync_restore`, and the rows the fetch named in `sync_restore_seen`.
//! Both are device-only and only add to the schema.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, types::Value as Sql};
use serde::{Deserialize, Serialize};

use super::{
    Remote,
    classes::{Class, Table, register},
    folder::{self, Folder},
    keys::{SyncKeys, Zone},
    record::Record,
};
use crate::{
    error::{AppError, Result},
    records,
    vault::{attempts::now, files},
};

pub const MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS sync_restore (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    swap TEXT NOT NULL,
    batch TEXT NOT NULL,
    label TEXT NOT NULL,
    at INTEGER NOT NULL,
    kept INTEGER NOT NULL DEFAULT 0,
    restamped INTEGER NOT NULL DEFAULT 0,
    done INTEGER NOT NULL DEFAULT 0,
    shown INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE IF NOT EXISTS sync_restore_seen (
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    PRIMARY KEY (tbl, row_id)
) STRICT, WITHOUT ROWID;";

/// The labels of the three swaps, as the history and the undo list show them.
pub const BACKUP: &str = "Restore a backup";
pub const REPLACED: &str = "Go back to a replaced vault";
pub const SNAPSHOT: &str = "Go back to a copy from an update";

/// Kept in `sync/` beside the vault, so the swap can say so while the vault is locked.
const MARK: &str = "restore.json";
/// Swift fetches the whole data zone while this file exists, then removes it, if it still holds what it
/// read at the start. Its content is the id of the swap that asked.
pub const REFETCH: &str = "refetch";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
struct Mark {
    swap: String,
    label: String,
}

/// A restore that is still taking in iCloud's copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restoring {
    pub batch: String,
    pub label: String,
}

fn mark_path(folder: &Folder) -> std::path::PathBuf {
    folder.root().join(MARK)
}

fn read_mark(folder: &Folder) -> Option<Mark> {
    let text = std::fs::read(mark_path(folder)).ok()?;
    serde_json::from_slice(&text).ok()
}

/// A swap is noted and the vault hasn't finished taking in iCloud's copy.
pub fn pending(folder: &Folder) -> bool {
    mark_path(folder).exists()
}

/// Swift hasn't finished fetching the whole data zone.
pub fn refetching(folder: &Folder) -> bool {
    folder.root().join(REFETCH).exists()
}

/// Called right after a vault was swapped in, while it is locked. Does nothing unless this device runs
/// the transport. When the note can't be written, the transport stops, so the older vault never goes out
/// as it is: turning sync on again sends it, merged with iCloud.
pub fn swapped(root: &Path, label: &str) {
    let folder = Folder::new(root.join("sync"));
    if folder.config().is_none() {
        return;
    }
    let swap = uuid::Uuid::new_v4().to_string();
    let noted = (|| -> Result<()> {
        folder.create()?;
        // Copies sealed from the vault that is gone now. Its changes are kept with it, in `replaced/` or as
        // the copy from an update, and come back if the user goes back to it.
        Folder::clear(&folder.outbox())?;
        Folder::clear(&folder.sent())?;
        Folder::clear(&folder.conflicts())?;
        // Fetched copies that wait here are older than what the whole fetch brings. Applied first, one could
        // become the before image of a kept row, and undo would put that older value back. They go before
        // the fetch is asked for, so nothing it delivers is removed.
        clear_inbox(&folder)?;
        // The fetch is asked for before the note: a note without it would wait for a fetch that never comes.
        files::replace(&folder.root().join(REFETCH), swap.as_bytes())?;
        let mark =
            serde_json::to_vec(&Mark { swap, label: label.to_owned() }).map_err(|_| AppError::Storage)?;
        files::replace(&mark_path(&folder), &mark)?;
        Ok(())
    })();
    if noted.is_err() {
        let _ = folder.forget_config();
        if let Some(link) = super::worker::link() {
            link.off();
        }
        return;
    }
    super::worker::poke();
    super::bridge::now();
}

/// What `begin` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begun {
    /// No swap waits.
    Nothing,
    /// The restore runs (started now or earlier).
    Running,
    /// The restored vault is another vault, with zones of its own. The transport stops for it.
    Other,
}

/// Starts the restore in the vault after a swap, once it is unlocked. Running it again for the same swap
/// changes nothing.
pub fn begin(folder: &Folder, db: &mut Connection, keys: &SyncKeys) -> Result<Begun> {
    let Some(mark) = read_mark(folder) else { return Ok(Begun::Nothing) };
    let started: Option<String> =
        db.query_row("SELECT swap FROM sync_restore WHERE id = 1", [], |r| r.get(0)).optional()?;
    if started.as_deref() == Some(mark.swap.as_str()) {
        return Ok(Begun::Running);
    }
    if folder.config().is_none_or(|c| c.data_zone != keys.zone_name(Zone::Data)) {
        folder::remove(&mark_path(folder))?;
        folder::remove(&folder.root().join(REFETCH))?;
        return Ok(Begun::Other);
    }
    // A backup from before sync was on: the triggers start, and rows get clocks as they merge or at the end.
    // Its device id was never used for a clock, and another copy of that backup may hold it, so it takes a
    // new one.
    if !super::enabled(db)? {
        super::fresh_device(db)?;
        super::enable_joined(db)?;
    }
    let tx = db.transaction()?;
    // What the restored vault had queued or parked is older than what the fetch brings.
    tx.execute_batch(
        "DELETE FROM sync_out; DELETE FROM sync_parked; DELETE FROM sync_restore_seen;
         DELETE FROM sync_notice WHERE kind = 'waiting';",
    )?;
    tx.execute(
        "INSERT INTO sync_restore (id, swap, batch, label, at) VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET swap = excluded.swap, batch = excluded.batch, label = excluded.label,
             at = excluded.at, kept = 0, restamped = 0, done = 0, shown = 0",
        rusqlite::params![mark.swap, uuid::Uuid::new_v4().to_string(), mark.label, now() as i64],
    )?;
    tx.commit()?;
    Ok(Begun::Running)
}

/// The restore that is still taking in iCloud's copy, if any.
pub fn active(db: &Connection) -> Result<Option<Restoring>> {
    Ok(db
        .query_row("SELECT batch, label FROM sync_restore WHERE id = 1 AND done = 0", [], |r| {
            Ok(Restoring { batch: r.get(0)?, label: r.get(1)? })
        })
        .optional()?)
}

/// Notes the rows that fetched records name. Rows the restored vault has and iCloud doesn't go out at the end.
pub fn seen(tx: &Connection, incoming: &[Record]) -> Result<()> {
    let mut insert =
        tx.prepare_cached("INSERT OR IGNORE INTO sync_restore_seen (tbl, row_id) VALUES (?1, ?2)")?;
    for record in incoming {
        insert.execute([&record.table, &record.id])?;
    }
    Ok(())
}

/// A row iCloud has and the restored vault doesn't was kept.
pub fn count_kept(tx: &Connection) -> Result<()> {
    tx.prepare_cached("UPDATE sync_restore SET kept = kept + 1 WHERE id = 1")?.execute([])?;
    Ok(())
}

/// Keeps the restored values of a row where iCloud's newer copy differs (`sets`, as the merge would have
/// written them). The row takes iCloud's clocks, then the kept registers get a new clock from this device
/// in the restore batch, so they go out over iCloud's. A record row also gets a `change` row whose before
/// image holds iCloud's values: undo of the restore batch writes them back.
pub fn keep(
    tx: &Connection,
    spec: &Table,
    id: &str,
    sets: &[(&'static str, Sql)],
    remote: &Remote,
    restoring: &Restoring,
) -> Result<()> {
    let before = if records::TABLES.contains(&spec.name) {
        let mut image = records::image(tx, spec.name, id)?;
        for (column, value) in sets {
            // Health information is left out of images, so undo leaves it alone.
            if image.contains_key(*column) {
                image.insert((*column).to_owned(), records::to_json(value.clone())?);
            }
        }
        Some(image)
    } else {
        None
    };
    if spec.name == PROTECTED {
        keep_sealed(tx, id, Some(sets), restoring)?;
    }
    super::apply_remote(tx, remote, || Ok(()))?;
    // The creation clock decides which of two rows keeps a name (spec, "Collisions and repairs"). A new one
    // would change that decision, so it stays iCloud's.
    let mut registers: Vec<&str> =
        sets.iter().map(|(c, _)| register(c)).filter(|r| *r != "created_at").collect();
    registers.dedup();
    stamp(tx, spec.name, id, &registers, restoring)?;
    if let Some(before) = before {
        records::log_restored(tx, (&restoring.batch, &restoring.label, now() as i64), spec.name, id, before)?;
    }
    tx.prepare_cached("UPDATE sync_restore SET restamped = restamped + 1 WHERE id = 1")?.execute([])?;
    Ok(())
}

/// Keeps a restored row that iCloud removed, for rows without history (settings, pins, saved views and
/// protected values): every register gets a new clock, newer than the removal, so the row comes back on
/// every device. Record rows don't come here: a purge stays a purge.
pub fn keep_removed(
    tx: &Connection,
    spec: &Table,
    id: &str,
    remote: &Remote,
    restoring: &Restoring,
) -> Result<()> {
    if spec.name == PROTECTED {
        keep_sealed(tx, id, None, restoring)?;
    }
    super::apply_remote(tx, remote, || Ok(()))?;
    let mut registers: Vec<&str> =
        spec.columns.iter().filter(|(_, class)| *class != Class::Device).map(|(c, _)| register(c)).collect();
    registers.dedup();
    stamp(tx, spec.name, id, &registers, restoring)?;
    tx.prepare_cached("UPDATE sync_restore SET restamped = restamped + 1 WHERE id = 1")?.execute([])?;
    Ok(())
}

const PROTECTED: &str = "protected";

/// Keeps what undo needs to put iCloud's SSN or Medicare ID back over the restored one. History images
/// never hold protected values, so a protected save keeps the sealed bytes on both sides in
/// `protected_undo` (`records::protected`), and undo of the batch swaps them back. This does the same for
/// the restore batch: `sets` holds the values from iCloud's newer copy, or is `None` when iCloud removed
/// the value. `finish` gives the customer a `change` row if the restore didn't log one, so undo finds it.
fn keep_sealed(
    tx: &Connection,
    id: &str,
    sets: Option<&[(&'static str, Sql)]>,
    restoring: &Restoring,
) -> Result<()> {
    let Some((customer, field)) = id.split_once('/') else { return Ok(()) };
    let mine: Option<(Sql, Sql, Sql)> = tx
        .query_row(
            "SELECT sealed, last4, match_tag FROM protected WHERE customer_id = ?1 AND field = ?2",
            [customer, field],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((sealed, last4, tag)) = mine else { return Ok(()) };
    let theirs = sets.map(|sets| {
        let (mut theirs_sealed, mut theirs_last4, mut theirs_tag) =
            (sealed.clone(), last4.clone(), tag.clone());
        for (column, value) in sets {
            match *column {
                "sealed" => theirs_sealed = value.clone(),
                "last4" => theirs_last4 = value.clone(),
                "match_tag" => theirs_tag = value.clone(),
                _ => {}
            }
        }
        (theirs_sealed, theirs_last4, theirs_tag)
    });
    let (before_sealed, before_last4, before_tag) = theirs.unwrap_or((Sql::Null, Sql::Null, Sql::Null));
    // A second keep of the same value in this restore keeps the first before image.
    tx.execute(
        "INSERT INTO protected_undo VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT DO UPDATE SET after_sealed = excluded.after_sealed",
        rusqlite::params![restoring.batch, customer, field, before_sealed, before_last4, before_tag, sealed],
    )?;
    Ok(())
}

/// A customer whose protected value the restore kept, and whose own row it didn't, gets a `change` row
/// naming the field, with the same values before and after. Undo of the batch needs a row to mark, and
/// that mark is what puts the sealed values back. Written once at the end, so it never sits beside a
/// customer row the restore logs later, which undo would refuse.
fn log_sealed(tx: &Connection, batch: &str, label: &str) -> Result<()> {
    let customers: Vec<(String, String)> = {
        let mut query = tx.prepare(
            "SELECT u.customer_id, json_group_array(u.field) FROM protected_undo u
             WHERE u.batch = ?1 AND NOT EXISTS (SELECT 1 FROM change c
                 WHERE c.batch = u.batch AND c.tbl = 'customer' AND c.row_id = u.customer_id)
             GROUP BY u.customer_id",
        )?;
        query.query_map([batch], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (customer, fields) in customers {
        // The row names the fields and holds neither value, like a protected save's.
        let image = serde_json::to_string(&records::image(tx, "customer", &customer)?)
            .map_err(|_| AppError::Storage)?;
        tx.execute(
            "INSERT INTO change (batch, at, label, tbl, row_id, action, fields, before, after)
             VALUES (?1, ?2, ?3, 'customer', ?4, 'update', ?5, ?6, ?6)",
            rusqlite::params![batch, now() as i64, label, customer, fields, image],
        )?;
    }
    Ok(())
}

fn stamp(tx: &Connection, table: &str, id: &str, registers: &[&str], restoring: &Restoring) -> Result<()> {
    super::in_batch(tx, &restoring.batch, &restoring.label, || super::restamp(tx, table, id, registers))
}

/// Ends the restore once the whole zone is in and applied: rows that iCloud didn't name are marked to
/// send, with first clocks for rows that never had one (a backup from before sync was on), and so is the
/// keyring. The caller puts the zone header back in the outbox. Returns false while the fetch is still
/// running or fetched records wait in the inbox.
pub fn finish(folder: &Folder, db: &mut Connection) -> Result<bool> {
    if refetching(folder) || inbox_holds_records(folder) {
        return Ok(false);
    }
    let Some(mark) = read_mark(folder) else { return Ok(false) };
    let tx = db.transaction()?;
    let ours: Option<(String, String, String)> = tx
        .query_row("SELECT swap, batch, label FROM sync_restore WHERE id = 1 AND done = 0", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((_, batch, label)) = ours.filter(|(swap, ..)| *swap == mark.swap) else { return Ok(false) };
    log_sealed(&tx, &batch, &label)?;
    tx.execute_batch(&super::triggers::seed_all())?;
    tx.execute_batch(
        "UPDATE sync_row SET dirty = 1 WHERE dirty = 0 AND NOT EXISTS (SELECT 1 FROM sync_restore_seen s
             WHERE s.tbl = sync_row.tbl AND s.row_id = sync_row.row_id);
         UPDATE sync_keyring SET dirty = 1;
         UPDATE sync_restore SET done = 1 WHERE id = 1;
         DELETE FROM sync_restore_seen;",
    )?;
    tx.commit()?;
    folder::remove(&mark_path(folder))?;
    Ok(true)
}

fn clear_inbox(folder: &Folder) -> Result<()> {
    for entry in std::fs::read_dir(folder.inbox()).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            folder::remove(&entry.path())?;
        }
    }
    Ok(())
}

fn inbox_holds_records(folder: &Folder) -> bool {
    std::fs::read_dir(folder.inbox()).into_iter().flatten().flatten().any(|e| {
        e.file_name().to_str().is_some_and(|n| !n.ends_with(".tmp"))
            && e.file_type().is_ok_and(|t| t.is_file())
    })
}

/// A finished restore the page hasn't told the user about yet.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub batch: String,
    pub label: String,
    /// Records added on other devices since the restored copy, which the restore kept.
    pub kept: i64,
    /// Rows that went back to the restored copy's values, over newer ones from other devices.
    pub restamped: i64,
    /// Undo can still put the newer values back. It can't after the vault locked.
    pub undoable: bool,
}

/// The last restore that finished: which swap, when, and how many rows it kept from iCloud. Read for
/// `app_status(sync)`, which sends the time as an Age and the count as a Cell.
pub fn last(db: &Connection) -> Result<Option<(String, i64, i64)>> {
    Ok(db
        .query_row("SELECT swap, at, kept FROM sync_restore WHERE id = 1 AND done = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?)
}

/// Returns a finished restore once, for the page to tell the user.
pub fn take(db: &Connection) -> Result<Option<Restored>> {
    let found: Option<(String, String, i64, i64)> = db
        .query_row(
            "SELECT batch, label, kept, restamped FROM sync_restore WHERE id = 1 AND done = 1 AND shown = 0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((batch, label, kept, restamped)) = found else { return Ok(None) };
    db.execute("UPDATE sync_restore SET shown = 1 WHERE id = 1", [])?;
    // Undo needs the images of every row in the batch, and a lock forgets them.
    let undoable = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM change WHERE batch = ?1 AND undone = 0)
            AND NOT EXISTS (SELECT 1 FROM change WHERE batch = ?1 AND (undone = 1 OR after IS NULL))",
        [&batch],
        |r| r.get(0),
    )?;
    Ok(Some(Restored { batch, label, kept, restamped, undoable }))
}
