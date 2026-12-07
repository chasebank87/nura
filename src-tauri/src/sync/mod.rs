//! The dormant sync core: capture of every synced write, stamped with hybrid logical clocks.
//!
//! Every connection gets `nura_hlc()` and `nura_stamp(...)`. While sync is on for the vault, TEMP triggers
//! on each synced table (see `triggers`) write the changed columns' clocks to `sync_row` in the same
//! transaction as the data, so an edit can't be lost between commit and send. Sync is off until
//! `enable` runs, and a vault with sync off has no triggers.
//!
//! `keys` derives the sync keys from the vault key, and `record` turns a stamped row into the padded,
//! encrypted record that CloudKit will hold, and back. `apply` merges fetched records into the vault,
//! field by field.

pub mod apply;
pub mod blobs;
pub mod bridge;
pub mod classes;
pub mod commands;
pub mod device;
pub mod folder;
pub mod hlc;
pub mod inbox;
pub mod keyring;
pub mod keys;
#[cfg(feature = "live")]
pub mod live;
pub mod outbox;
pub mod pairing;
pub mod record;
pub mod recovery;
pub mod rekey;
pub mod repair;
pub mod restore;
pub mod triggers;
pub mod unknown;
pub mod worker;

#[cfg(test)]
mod blob_tests;
#[cfg(test)]
mod convergence_tests;
#[cfg(test)]
mod coverage;
#[cfg(test)]
pub mod fake_cloud;
#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod pairing_tests;
#[cfg(test)]
mod rekey_tests;
#[cfg(test)]
mod repair_tests;
#[cfg(test)]
mod restore_tests;
#[cfg(test)]
mod skew_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transport_tests;
#[cfg(test)]
mod trash_tests;

use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, functions::FunctionFlags, types::ValueRef};

use crate::error::{AppError, Result};
use hlc::{Clock, Hlc};

/// `sync_row` holds, for each synced row, its pending clocks and whether it waits to be sent.
/// `sync_meta` holds this device's id, the newest clock it issued, and whether sync is on.
/// Both only add to the schema, and running this twice changes nothing.
pub const MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS sync_row (
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    dirty INTEGER NOT NULL DEFAULT 1,
    clocks TEXT NOT NULL DEFAULT '{}',
    last_batch TEXT, last_label TEXT,
    PRIMARY KEY (tbl, row_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS sync_row_dirty ON sync_row (tbl, row_id) WHERE dirty = 1;
CREATE TABLE IF NOT EXISTS sync_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    device_id TEXT NOT NULL,
    hlc_last TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT OR IGNORE INTO sync_meta (id, device_id) VALUES (1, lower(hex(randomblob(8))));";

/// `sync_parked` holds fetched records that can't apply yet: a clock more than 24 hours ahead (`ahead`),
/// or a write the vault refused, such as a child whose parent hasn't arrived (`waiting`). The record is
/// kept as its CBOR, inside the encrypted vault. `sync_skew` remembers the last clock that was ahead by
/// more than an hour, for the warning in Settings. Both only add to the schema.
pub const PARKING: &str = "
CREATE TABLE IF NOT EXISTS sync_parked (
    id INTEGER PRIMARY KEY,
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('ahead', 'waiting')),
    ahead_ms INTEGER NOT NULL DEFAULT 0,
    record BLOB NOT NULL,
    at INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS sync_skew (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    ahead_ms INTEGER NOT NULL,
    at INTEGER NOT NULL
) STRICT;";

/// `sync_tombstone` keeps, for each purged record row, the purge clock, the trash clock the purge saw and
/// whether the passphrase purge did it. Nura never deletes these (spec, "Trash and purge"). `sync_notice`
/// holds what sync did on its own that the user should hear about, by table and row id only. Both only
/// add to the schema, and running this twice changes nothing.
pub const TRASH: &str = "
CREATE TABLE IF NOT EXISTS sync_tombstone (
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    purged TEXT NOT NULL, base_trash TEXT,
    passphrase INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (tbl, row_id)
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_notice (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    other TEXT,
    at INTEGER NOT NULL,
    UNIQUE (kind, tbl, row_id)
) STRICT;";

/// `sync_redirect` remembers, per type table, a type that lost its name to another in a merge, and the
/// type that kept it. Records that still name the loser, including ones that arrive later, move to the
/// winner. It only adds to the schema, and running this twice changes nothing.
pub const REPAIRS: &str = "
CREATE TABLE IF NOT EXISTS sync_redirect (
    tbl TEXT NOT NULL, from_id TEXT NOT NULL, to_id TEXT NOT NULL,
    PRIMARY KEY (tbl, from_id)
) STRICT, WITHOUT ROWID;";

/// Sets up a migrated connection: the clock functions, the batch context, and the triggers when sync is on.
pub fn attach(db: &Connection) -> Result<()> {
    let (device, last, enabled): (String, String, bool) =
        db.query_row("SELECT device_id, hlc_last, enabled FROM sync_meta WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    let device = u64::from_str_radix(&device, 16).map_err(|_| AppError::Damaged)?;
    let clock = Arc::new(Mutex::new(Clock::new(device, Hlc::parse(&last))));
    register(db, &clock)?;
    db.execute_batch(triggers::CONTEXT)?;
    if enabled {
        db.execute_batch(&triggers::create_all())?;
    }
    Ok(())
}

fn register(db: &Connection, clock: &Arc<Mutex<Clock>>) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8;
    let tick = Arc::clone(clock);
    db.create_scalar_function("nura_hlc", 0, flags, move |_| Ok(take(&tick).tick(hlc::wall_ms()).encode()))?;
    let last = Arc::clone(clock);
    db.create_scalar_function("nura_hlc_last", 0, flags, move |_| Ok(take(&last).last().encode()))?;
    let stamp = Arc::clone(clock);
    db.create_scalar_function("nura_stamp", -1, flags, move |ctx| {
        let mut names: Vec<&str> = vec![];
        for pair in 0..ctx.len() / 2 {
            let (name, changed) = (ctx.get_raw(pair * 2), ctx.get_raw(pair * 2 + 1));
            let on = matches!(changed, ValueRef::Integer(n) if n != 0);
            // The names come from our own trigger text. Anything else is left out rather than written.
            if let (true, ValueRef::Text(name)) = (on, name)
                && let Ok(name) = std::str::from_utf8(name)
                && plain(name)
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
        if names.is_empty() {
            return Ok(None);
        }
        let at = take(&stamp).tick(hlc::wall_ms()).encode();
        let fields: Vec<String> = names.iter().map(|n| format!("\"{n}\":\"{at}\"")).collect();
        Ok(Some(format!("{{{}}}", fields.join(","))))
    })?;
    let seen = Arc::clone(clock);
    db.create_scalar_function("nura_hlc_observe", 1, flags, move |ctx| {
        let remote = ctx.get::<String>(0).ok().and_then(|t| Hlc::parse(&t));
        let remote = remote.ok_or_else(|| rusqlite::Error::UserFunctionError("not a clock".into()))?;
        Ok(take(&seen).observe(remote, hlc::wall_ms()).encode())
    })?;
    db.create_scalar_function("nura_clocks_max", 2, flags | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
        let (mut ours, theirs) = (clock_map(ctx.get_raw(0))?, clock_map(ctx.get_raw(1))?);
        for (name, at) in theirs {
            let newer = match ours.get(&name) {
                Some(mine) => at.as_str() > mine.as_str(),
                None => true,
            };
            if newer {
                ours.insert(name, at);
            }
        }
        Ok(serde_json::Value::Object(ours).to_string())
    })?;
    Ok(())
}

/// A `sync_row.clocks` object. Every value has to be a clock, so that comparing the text compares clocks.
fn clock_map(value: ValueRef) -> rusqlite::Result<serde_json::Map<String, serde_json::Value>> {
    let refused = || rusqlite::Error::UserFunctionError("not a clock map".into());
    let ValueRef::Text(text) = value else { return Err(refused()) };
    let map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(text).map_err(|_| refused())?;
    if map.values().all(|v| v.as_str().is_some_and(|s| Hlc::parse(s).is_some())) {
        Ok(map)
    } else {
        Err(refused())
    }
}

fn take(clock: &Mutex<Clock>) -> std::sync::MutexGuard<'_, Clock> {
    clock.lock().unwrap_or_else(|e| e.into_inner())
}

fn plain(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Gives this vault a new device id, if it never stamped a row. A vault folder copied to another Mac
/// before sync was turned on then starts with its own id on each Mac. Ticket 10 handles copies made later.
pub fn fresh_device(db: &Connection) -> Result<()> {
    let stamped: bool = db.query_row(
        "SELECT enabled OR hlc_last <> '' OR EXISTS (SELECT 1 FROM sync_row) FROM sync_meta WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    if !stamped {
        db.execute("UPDATE sync_meta SET device_id = lower(hex(randomblob(8))) WHERE id = 1", [])?;
        attach(db)?;
    }
    Ok(())
}

pub fn enabled(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT enabled FROM sync_meta WHERE id = 1", [], |r| r.get(0))?)
}

/// Turns sync on for a vault that just joined through pairing: the triggers start, but no row gets a
/// stamp. Its rows are the ones every new vault starts with, and the member's records, which always carry
/// clocks, take their place when they arrive. A stamp now would make them newer than the member's edits.
pub fn enable_joined(db: &mut Connection) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute("UPDATE sync_meta SET enabled = 1", [])?;
    tx.execute_batch(&triggers::create_all())?;
    tx.commit()?;
    Ok(())
}

/// Turns sync on for this vault: the triggers start, and every existing row gets a first stamp.
pub fn enable(db: &mut Connection) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute("UPDATE sync_meta SET enabled = 1", [])?;
    tx.execute_batch(&triggers::create_all())?;
    tx.execute_batch(&triggers::seed_all())?;
    tx.commit()?;
    Ok(())
}

/// The newest clock this device has issued, as text. Empty before the first.
pub fn last_clock(db: &Connection) -> Result<String> {
    Ok(db.query_row("SELECT hlc_last FROM sync_meta WHERE id = 1", [], |r| r.get(0))?)
}

/// The newest clock this device holds from each device that wrote one, by device id: over the column
/// clocks of every synced row and the purge clock of every tombstone. One clock can't say whether a device
/// merged another's changes, since its own later edits would pass it; this can.
pub fn seen_clocks(db: &Connection) -> Result<std::collections::BTreeMap<String, String>> {
    let mut seen = std::collections::BTreeMap::new();
    let mut query = db.prepare_cached(
        "SELECT substr(j.value, 17), max(j.value) FROM sync_row, json_each(sync_row.clocks) j
             WHERE j.type = 'text' AND length(j.value) = 32 GROUP BY 1
         UNION ALL
         SELECT substr(purged, 17), max(purged) FROM sync_tombstone WHERE length(purged) = 32 GROUP BY 1",
    )?;
    let rows = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (device, clock) = row?;
        let newest: &mut String = seen.entry(device).or_default();
        if clock > *newest {
            *newest = clock;
        }
    }
    Ok(seen)
}

/// Shows a batch to the triggers, for the rest of the transaction.
pub fn begin_batch(tx: &Connection, id: &str, label: &str) -> Result<()> {
    tx.prepare_cached("UPDATE temp.sync_ctx SET batch = ?1, label = ?2")?.execute([id, label])?;
    Ok(())
}

/// Shows a fetched batch to the triggers: the sender's id and label, or none.
pub fn begin_remote_batch(tx: &Connection, id: Option<&str>, label: Option<&str>) -> Result<()> {
    tx.prepare_cached("UPDATE temp.sync_ctx SET batch = ?1, label = ?2")?
        .execute(rusqlite::params![id, label])?;
    Ok(())
}

/// This device's id, as the clocks carry it.
pub fn device_id(db: &Connection) -> Result<u64> {
    let text: String = db.query_row("SELECT device_id FROM sync_meta WHERE id = 1", [], |r| r.get(0))?;
    u64::from_str_radix(&text, 16).map_err(|_| AppError::Damaged)
}

/// The rows waiting to be sent, as (table, row name).
pub fn dirty(db: &Connection) -> Result<Vec<(String, String)>> {
    let mut query =
        db.prepare_cached("SELECT tbl, row_id FROM sync_row WHERE dirty = 1 ORDER BY tbl, row_id")?;
    let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Marks a row as sent, unless it changed after `clocks` was read for sending.
pub fn mark_sent(db: &Connection, table: &str, row_id: &str, clocks: &str) -> Result<bool> {
    let done = db
        .prepare_cached("UPDATE sync_row SET dirty = 0 WHERE tbl = ?1 AND row_id = ?2 AND clocks = ?3")?
        .execute([table, row_id, clocks])?;
    Ok(done > 0)
}

/// Clears the batch before its transaction commits, so later writes outside a batch don't carry it.
pub fn end_batch(tx: &Connection) -> Result<()> {
    tx.prepare_cached("UPDATE temp.sync_ctx SET batch = NULL, label = NULL")?.execute([])?;
    Ok(())
}

/// A row that came from another device, with the clocks it carries as a JSON object.
pub struct Remote<'a> {
    pub table: &'a str,
    pub row_id: &'a str,
    pub clocks: &'a str,
}

/// Runs `write` in remote-apply mode. The row `remote` names keeps, for each clock, the newer of its own
/// and the remote one, and is left clean, even when `write` changes no value. Other rows that `write`
/// touches, such as cascades, are stamped as usual, after every remote clock: the local clock observes
/// them first. The caller parks clocks too far ahead (spec, "Clock skew") before calling this.
pub fn apply_remote<T>(tx: &Connection, remote: &Remote, write: impl FnOnce() -> Result<T>) -> Result<T> {
    let clocks: Vec<String> =
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(remote.clocks)
            .ok()
            .and_then(|m| {
                m.into_iter()
                    .map(|(_, v)| v.as_str().filter(|s| Hlc::parse(s).is_some()).map(str::to_owned))
                    .collect()
            })
            .ok_or(AppError::Storage)?;
    if !classes::table(remote.table).is_some_and(|t| t.syncs_key(remote.row_id)) {
        return Err(AppError::Storage);
    }
    for at in clocks {
        tx.query_row("SELECT nura_hlc_observe(?1)", [at], |_| Ok(()))?;
    }
    tx.execute(
        "UPDATE temp.sync_ctx SET remote = 1, tbl = ?1, row_id = ?2, clocks = ?3",
        [remote.table, remote.row_id, remote.clocks],
    )?;
    let out = write();
    let cleared =
        tx.execute("UPDATE temp.sync_ctx SET remote = 0, tbl = NULL, row_id = NULL, clocks = NULL", []);
    let out = out?;
    cleared?;
    // A write that left every value as it was fired no trigger, and the clocks still have to be kept.
    tx.execute(
        "INSERT INTO sync_row (tbl, row_id, dirty, clocks) VALUES (?1, ?2, 0, ?3)
        ON CONFLICT (tbl, row_id) DO UPDATE SET clocks = nura_clocks_max(sync_row.clocks, excluded.clocks)",
        [remote.table, remote.row_id, remote.clocks],
    )?;
    tx.execute("UPDATE sync_meta SET hlc_last = nura_hlc_last() WHERE hlc_last < nura_hlc_last()", [])?;
    Ok(out)
}

/// The stamps of one row: its clocks by name, and whether it waits to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamps {
    pub clocks: serde_json::Map<String, serde_json::Value>,
    pub dirty: bool,
    pub last_batch: Option<String>,
    pub last_label: Option<String>,
}

pub fn stamps(db: &Connection, table: &str, row_id: &str) -> Result<Option<Stamps>> {
    let found: Option<(String, bool, Option<String>, Option<String>)> = db
        .query_row(
            "SELECT clocks, dirty, last_batch, last_label FROM sync_row WHERE tbl = ?1 AND row_id = ?2",
            [table, row_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    found
        .map(|(clocks, dirty, last_batch, last_label)| {
            Ok(Stamps {
                clocks: serde_json::from_str(&clocks).map_err(|_| AppError::Storage)?,
                dirty,
                last_batch,
                last_label,
            })
        })
        .transpose()
}

/// What a purge left of a record row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stone {
    pub purged: Hlc,
    pub base_trash: Option<Hlc>,
    pub passphrase: bool,
}

/// Keeps the tombstone of a record row that this device just removed, from the clocks its delete stamped.
/// Does nothing when the delete stamped nothing, which is the case while sync is off.
pub fn note_tombstone(tx: &Connection, table: &str, row_id: &str, passphrase: bool) -> Result<()> {
    // What a newer build wrote to the row goes with it, whether sync is on or not.
    unknown::forget(tx, table, row_id)?;
    tx.execute(
        "INSERT INTO sync_tombstone (tbl, row_id, purged, base_trash, passphrase)
         SELECT tbl, row_id, json_extract(clocks, '$._purged'), json_extract(clocks, '$.trash'), ?3
         FROM sync_row WHERE tbl = ?1 AND row_id = ?2 AND json_extract(clocks, '$._purged') IS NOT NULL
         ON CONFLICT (tbl, row_id) DO UPDATE SET purged = excluded.purged, base_trash = excluded.base_trash,
             passphrase = max(passphrase, excluded.passphrase)",
        rusqlite::params![table, row_id, passphrase],
    )?;
    Ok(())
}

/// Keeps a tombstone that came from another device. A passphrase purge stays one, and the later purge
/// gives the clocks.
pub fn keep_tombstone(tx: &Connection, table: &str, row_id: &str, stone: &Stone) -> Result<()> {
    tx.execute(
        "INSERT INTO sync_tombstone (tbl, row_id, purged, base_trash, passphrase) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (tbl, row_id) DO UPDATE SET
             base_trash = CASE WHEN excluded.purged > purged THEN excluded.base_trash ELSE base_trash END,
             purged = max(purged, excluded.purged),
             passphrase = max(passphrase, excluded.passphrase)",
        rusqlite::params![
            table,
            row_id,
            stone.purged.encode(),
            stone.base_trash.map(|b| b.encode()),
            stone.passphrase
        ],
    )?;
    Ok(())
}

/// The tombstone of a record row this device purged, or `None` when the row was never purged here.
/// A purge stamped before tombstones were kept counts as an expiry purge.
pub fn tombstone(db: &Connection, table: &str, row_id: &str) -> Result<Option<Stone>> {
    let kept: Option<(String, Option<String>, bool)> = db
        .prepare_cached(
            "SELECT purged, base_trash, passphrase FROM sync_tombstone WHERE tbl = ?1 AND row_id = ?2",
        )?
        .query_row([table, row_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let clock = |text: &str| Hlc::parse(text).ok_or(AppError::Damaged);
    if let Some((purged, base, passphrase)) = kept {
        return Ok(Some(Stone {
            purged: clock(&purged)?,
            base_trash: base.as_deref().map(clock).transpose()?,
            passphrase,
        }));
    }
    let Some(stamps) = stamps(db, table, row_id)? else { return Ok(None) };
    let named = |name: &str| stamps.clocks.get(name).and_then(|v| v.as_str()).map(clock).transpose();
    let Some(purged) = named(classes::PURGED)? else { return Ok(None) };
    Ok(Some(Stone { purged, base_trash: named("trash")?, passphrase: false }))
}

/// Marks a row to be sent again, or as agreeing with the cloud.
pub fn set_dirty(tx: &Connection, table: &str, row_id: &str, dirty: bool) -> Result<()> {
    tx.prepare_cached("UPDATE sync_row SET dirty = ?3 WHERE tbl = ?1 AND row_id = ?2")?
        .execute(rusqlite::params![table, row_id, dirty])?;
    Ok(())
}

/// Gives some registers of a row a new clock from this device and marks it to send. A repair uses it
/// after it wrote, in remote-apply mode, a value other than the one the record carried: the decision is
/// then this device's write, newer than the record, and the other devices get it.
pub fn restamp(tx: &Connection, table: &str, row_id: &str, registers: &[&str]) -> Result<()> {
    let pairs: Vec<String> = registers.iter().filter(|r| plain(r)).map(|r| format!("'{r}', 1")).collect();
    if pairs.is_empty() {
        return Ok(());
    }
    tx.execute(
        &format!(
            "UPDATE sync_row SET dirty = 1, clocks = json_patch(clocks, nura_stamp({})),
                last_batch = (SELECT batch FROM temp.sync_ctx), last_label = (SELECT label FROM temp.sync_ctx)
             WHERE tbl = ?1 AND row_id = ?2",
            pairs.join(", ")
        ),
        [table, row_id],
    )?;
    tx.execute("UPDATE sync_meta SET hlc_last = nura_hlc_last() WHERE hlc_last < nura_hlc_last()", [])?;
    Ok(())
}

/// Runs `write` with another batch shown to the triggers, then shows the earlier one again.
pub fn in_batch<T>(tx: &Connection, id: &str, label: &str, write: impl FnOnce() -> Result<T>) -> Result<T> {
    let (batch, was): (Option<String>, Option<String>) =
        tx.query_row("SELECT batch, label FROM temp.sync_ctx", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    begin_remote_batch(tx, Some(id), Some(label))?;
    let out = write();
    let back = begin_remote_batch(tx, batch.as_deref(), was.as_deref());
    let out = out?;
    back?;
    Ok(out)
}

/// Something sync did on its own that Settings shows: what, the row it did it to, and another row it
/// names, such as the owner a child went to Trash with. Ids only, never contents.
pub fn notice(tx: &Connection, kind: &str, table: &str, row_id: &str, other: Option<&str>) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO sync_notice (kind, tbl, row_id, other, at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (kind, tbl, row_id) DO UPDATE SET other = excluded.other, at = excluded.at",
    )?
    .execute(rusqlite::params![kind, table, row_id, other, crate::vault::attempts::now() as i64])?;
    Ok(())
}
