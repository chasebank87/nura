//! What a newer build wrote that this build can't store in its own columns (spec, "Schema changes").
//!
//! A record from a newer build can carry a column this build doesn't have, a value no SQLite type holds,
//! top-level keys this build doesn't know, and a higher format number. Applying it writes what this build
//! knows to the row, and keeps the rest here, by row, inside the encrypted vault. When this device seals the
//! row again, for example after the user edits another field, `fill` puts the kept parts back, so the
//! newer build's fields reach iCloud unchanged and no device loses them.
//!
//! A kept field goes back only while the row's clock for it is still the clock it came with. An edit on this
//! device to the same column gives a newer clock, and the edit wins, as it would in any merge. A row that is
//! removed for good takes its kept fields with it.

use std::collections::BTreeMap;

use ciborium::value::{Integer, Value};
use rusqlite::{Connection, OptionalExtension};

use super::{
    classes::{self, Table},
    hlc::Hlc,
    record::{self, Entries, Field, Record, SYNC_FORMAT},
};
use crate::error::{AppError, Result};

/// `sync_unknown` holds, per row, the kept parts as CBOR. It only adds to the schema, and running this twice
/// changes nothing.
pub const MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS sync_unknown (
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    kept BLOB NOT NULL,
    PRIMARY KEY (tbl, row_id)
) STRICT, WITHOUT ROWID;";

/// How many rows hold parts from a newer build. Settings › Sync shows it; `app_status(sync)` sends only
/// whether there are any.
pub fn count(db: &Connection) -> Result<u64> {
    crate::records::count(db, "SELECT count(*) FROM sync_unknown", [])
}

/// The parts of a row's records that this build can't store.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Kept {
    /// The highest format a kept part came in.
    pub format: u8,
    /// The newest clock of the record that gave `extra`.
    pub at: Option<Hlc>,
    /// Top-level keys this build doesn't know.
    pub extra: Entries,
    /// Fields this build can't store, by column, with the clock each came with.
    pub fields: BTreeMap<String, (Hlc, Value)>,
}

impl Kept {
    const KEYS: [&str; 4] = ["format", "at", "extra", "fields"];

    fn to_cbor(&self) -> Value {
        let mut out = vec![(text("format"), Value::Integer(Integer::from(self.format)))];
        if let Some(at) = &self.at {
            out.push((text("at"), record::clock_bytes(at)));
        }
        out.push((text("extra"), Value::Map(self.extra.clone())));
        out.push((
            text("fields"),
            Value::Map(
                self.fields
                    .iter()
                    .map(|(name, (at, value))| {
                        (text(name), Value::Array(vec![record::clock_bytes(at), value.clone()]))
                    })
                    .collect(),
            ),
        ));
        Value::Map(out)
    }

    fn from_cbor(value: Value) -> Result<Self> {
        let (found, _) = record::split(record::map_from(value)?, &Self::KEYS)?;
        let [format, at, extra, fields]: [Option<Value>; 4] =
            found.try_into().map_err(|_| AppError::Damaged)?;
        let mut out = Self {
            format: record::format_from(format.ok_or(AppError::Damaged)?)?,
            at: at.map(record::clock_from).transpose()?,
            extra: extra.map_or(Ok(vec![]), record::map_from)?,
            fields: BTreeMap::new(),
        };
        for (name, pair) in fields.map_or(Ok(vec![]), record::map_from)? {
            let (Value::Text(name), Value::Array(pair)) = (name, pair) else { return Err(AppError::Damaged) };
            let [at, value]: [Value; 2] = pair.try_into().map_err(|_| AppError::Damaged)?;
            out.fields.insert(name, (record::clock_from(at)?, value));
        }
        Ok(out)
    }

    fn is_empty(&self) -> bool {
        self.format <= SYNC_FORMAT && self.extra.is_empty() && self.fields.is_empty()
    }
}

fn text(key: &str) -> Value {
    Value::Text(key.to_owned())
}

/// Whether this build stores `column` of `spec` in a column of its own.
fn known(spec: &Table, column: &str) -> bool {
    spec.key_columns().contains(&column) || spec.columns.iter().any(|(c, _)| *c == column)
}

/// What a row keeps now, if anything.
pub fn read(db: &Connection, table: &str, row_id: &str) -> Result<Option<Kept>> {
    let found: Option<Vec<u8>> = db
        .prepare_cached("SELECT kept FROM sync_unknown WHERE tbl = ?1 AND row_id = ?2")?
        .query_row([table, row_id], |r| r.get(0))
        .optional()?;
    found.map(|cbor| Kept::from_cbor(record::decode(&cbor)?)).transpose()
}

/// Keeps what a fetched record carries that this build can't store, after the record was merged into its
/// row. A part replaces a kept one only when its clock is newer. Nothing is kept for a row that isn't here,
/// such as one that a purge on this device keeps out.
pub fn keep(
    tx: &Connection,
    spec: &Table,
    record: &Record,
    row_exists: impl FnOnce() -> Result<bool>,
) -> Result<()> {
    if record.tombstone.is_some() {
        return Ok(());
    }
    let strange: Vec<(&String, &Field)> = record
        .values
        .iter()
        .filter(|(name, value)| !known(spec, name) || matches!(value, Field::Other(_)))
        .collect();
    if strange.is_empty() && record.extra.is_empty() && record.format <= SYNC_FORMAT {
        return Ok(());
    }
    if !row_exists()? {
        return Ok(());
    }
    let mut kept =
        read(tx, spec.name, &record.id)?.unwrap_or(Kept { format: SYNC_FORMAT, ..Kept::default() });
    let before = kept.clone();
    kept.format = kept.format.max(record.format);
    let newest = super::apply::newest(record);
    if !record.extra.is_empty() && newest.is_some_and(|n| kept.at.is_none_or(|at| n >= at)) {
        kept.extra = record.extra.clone();
        kept.at = newest;
    }
    for (name, value) in strange {
        // A field without a clock can't be ordered against an edit, so it isn't kept.
        let Some(at) = record.clocks.get(classes::register(name)).copied() else { continue };
        if kept.fields.get(name).is_none_or(|(mine, _)| at > *mine) {
            kept.fields.insert(name.clone(), (at, value.to_cbor()));
        }
    }
    if kept == before {
        return Ok(());
    }
    let cbor = record::encode(&kept.to_cbor())?;
    tx.prepare_cached(
        "INSERT INTO sync_unknown (tbl, row_id, kept) VALUES (?1, ?2, ?3)
         ON CONFLICT (tbl, row_id) DO UPDATE SET kept = excluded.kept",
    )?
    .execute(rusqlite::params![spec.name, record.id, cbor.as_slice()])?;
    Ok(())
}

/// Puts the kept parts back into a record this device just read from its row. A field goes back only while
/// the row's clock for it is the one it came with: an edit here since then wins.
pub fn fill(db: &Connection, record: &mut Record) -> Result<()> {
    let Some(kept) = read(db, &record.table, &record.id)? else { return Ok(()) };
    if kept.is_empty() {
        return Ok(());
    }
    record.format = record.format.max(kept.format);
    if record.extra.is_empty() {
        record.extra = kept.extra;
    }
    for (name, (at, value)) in kept.fields {
        if record.clocks.get(classes::register(&name)) == Some(&at) {
            record.values.insert(name, Field::from_cbor(value));
        }
    }
    Ok(())
}

/// Drops what a removed row kept.
pub fn forget(tx: &Connection, table: &str, row_id: &str) -> Result<()> {
    tx.prepare_cached("DELETE FROM sync_unknown WHERE tbl = ?1 AND row_id = ?2")?.execute([table, row_id])?;
    Ok(())
}
