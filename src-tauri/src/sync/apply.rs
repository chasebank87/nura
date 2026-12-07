//! Applies records fetched from other devices to this vault.
//!
//! Each register (a column, or the two trash columns together) keeps the value whose clock is higher,
//! compared as `(HLC, device id)`. So the result is the same in any order and any number of times, and a
//! dropped or repeated record fixes itself (spec, "One record per row, merged per field").
//!
//! Records apply one batch at a time, in a `Batch` that keeps the sender's batch id, so Trash on this
//! device restores by the same `deleted_batch`. Each changed record row gets a receipt in `change`,
//! labelled "From <device>", without images, so it can't be undone here. Then the status rule runs for the
//! customers the batch touched, as a local batch of its own, and the reminders follow.
//!
//! A record whose newest clock is more than 24 hours ahead of this device's clock is parked, not applied.
//! One that is 1 to 24 hours ahead applies, and the skew is kept for the warning in Settings. A batch the
//! vault refuses, such as a child whose parent hasn't arrived, is parked to try again at the next apply.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, types::Value as Sql};

use super::{
    Remote, Stone, apply_remote,
    classes::{self, Class, Key, PURGED, Table, register},
    hlc::{self, Hlc},
    record::{Record, Tombstone},
    repair,
    restore::{self, Restoring},
};
use crate::{
    error::{AppError, Result},
    records::{self, Batch, customers},
    vault::attempts::now,
};

/// Device names by device id, from the keyring (ticket 10). A device not listed shows as "another device".
pub type Devices = BTreeMap<u64, String>;

const HOUR_MS: u64 = 60 * 60 * 1000;
/// A clock this far ahead applies with a warning.
pub const WARN_AHEAD_MS: u64 = HOUR_MS;
/// A clock further ahead than this is parked.
pub const PARK_AHEAD_MS: u64 = 24 * HOUR_MS;

/// What one apply did, by record.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Records that changed a row.
    pub changed: usize,
    /// Records that brought nothing newer than this device had.
    pub unchanged: usize,
    /// Records parked after this apply, from it or from earlier ones.
    pub parked: usize,
    /// Records applied with a clock 1 to 24 hours ahead.
    pub skewed: usize,
    /// Tombstones that removed a row here.
    pub purged: usize,
    /// Records of a table or row this build doesn't sync.
    pub ignored: usize,
    /// Records that waited 7 days for a record that never came, dropped at the start of this apply.
    pub dropped: usize,
}

/// Applies fetched records now, on today's date.
pub fn apply(db: &mut Connection, records: Vec<Record>, devices: &Devices) -> Result<Applied> {
    apply_at(db, records, devices, hlc::wall_ms(), records::today())
}

/// Applies fetched records, with `now_ms` as this device's wall clock and `day` as its local date.
/// Parked records that are due go with them.
pub fn apply_at(
    db: &mut Connection,
    incoming: Vec<Record>,
    devices: &Devices,
    now_ms: u64,
    day: NaiveDate,
) -> Result<Applied> {
    apply_in(db, incoming, devices, now_ms, day, None)
}

/// Applies fetched records now, during a restore when `restoring` names one (`restore`): where a fetched
/// copy is newer and differs, the restored value stays and goes out again.
pub fn apply_restoring(
    db: &mut Connection,
    records: Vec<Record>,
    devices: &Devices,
    restoring: Option<&Restoring>,
) -> Result<Applied> {
    apply_in(db, records, devices, hlc::wall_ms(), records::today(), restoring)
}

fn apply_in(
    db: &mut Connection,
    incoming: Vec<Record>,
    devices: &Devices,
    now_ms: u64,
    day: NaiveDate,
    restoring: Option<&Restoring>,
) -> Result<Applied> {
    let mut out = Applied::default();
    if restoring.is_some() {
        let tx = db.transaction()?;
        restore::seen(&tx, &incoming)?;
        tx.commit()?;
    }
    let now_s = i64::try_from(now_ms / 1000).unwrap_or(i64::MAX);
    let stale = {
        let tx = db.transaction()?;
        let dropped = repair::drop_stale(&tx, now_s)?;
        crash::point()?;
        tx.commit()?;
        dropped
    };
    out.dropped = stale;
    let mut queue: Vec<Queued> = parked(db)?.into_iter().map(|(id, r)| (Some(id), r)).collect();
    queue.extend(incoming.into_iter().map(|r| (None, r)));
    let mut groups = Groups::new();
    let mut ahead_now = vec![];
    let mut skew = 0;
    for (parked_id, record) in queue {
        match kind(&record) {
            Kind::Ignore => {
                out.ignored += 1;
                if let Some(id) = parked_id {
                    unpark(db, id)?;
                }
                continue;
            }
            Kind::Apply => {}
        }
        let ahead = newest(&record).map_or(0, |n| n.ms.saturating_sub(now_ms));
        if ahead > PARK_AHEAD_MS {
            ahead_now.push((parked_id, record, ahead));
            continue;
        }
        if ahead > WARN_AHEAD_MS {
            out.skewed += 1;
            skew = skew.max(ahead);
        }
        groups.entry(record.batch.clone()).or_default().push((parked_id, record));
    }
    if !ahead_now.is_empty() || skew > 0 {
        let tx = db.transaction()?;
        for (parked_id, record, ahead) in &ahead_now {
            match parked_id {
                Some(id) => {
                    tx.execute("UPDATE sync_parked SET ahead_ms = ?2 WHERE id = ?1", [*id, clamp(*ahead)])?;
                }
                None => park(&tx, record, "ahead", *ahead)?,
            }
        }
        if skew > 0 {
            tx.execute(
                "INSERT INTO sync_skew (id, ahead_ms, at) VALUES (1, ?1, ?2)
                 ON CONFLICT (id) DO UPDATE SET ahead_ms = excluded.ahead_ms, at = excluded.at",
                [clamp(skew), now() as i64],
            )?;
        }
        crash::point()?;
        tx.commit()?;
    }
    let mut touched = BTreeSet::new();
    apply_groups(db, groups, devices, restoring, &mut out, &mut touched)?;
    // A batch that waited for a parent may have got it from a later batch in this apply.
    for _ in 0..MAX_RETRIES {
        let before = out.changed;
        let mut waiting = Groups::new();
        for (id, record) in parked_waiting(db)? {
            waiting.entry(record.batch.clone()).or_default().push((Some(id), record));
        }
        if waiting.is_empty() {
            break;
        }
        apply_groups(db, waiting, devices, restoring, &mut out, &mut touched)?;
        if out.changed == before {
            break;
        }
    }
    out.parked = usize::try_from(crate::records::count(db, "SELECT count(*) FROM sync_parked", [])?)
        .unwrap_or(usize::MAX);
    recompute(db, &touched, day)?;
    crate::reminders::sync(db, false);
    // The caller saves its change token after this returns. A crash just before that fetches again.
    crash::point()?;
    Ok(out)
}

/// Test builds can stop an apply at any commit, as a crash would, to show that fetching again after a
/// restart loses nothing and applies nothing twice (ticket 08). Release builds compile it to nothing.
#[cfg(test)]
pub mod crash {
    use std::cell::Cell;

    use crate::error::{AppError, Result};

    thread_local! {
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
        static FIRED: Cell<bool> = const { Cell::new(false) };
    }

    /// Lets `commits` more commit points pass on this thread, then fails the next one. `None` disarms.
    pub fn arm(commits: Option<usize>) {
        LEFT.set(commits);
        FIRED.set(false);
    }

    /// Whether the armed crash happened.
    pub fn fired() -> bool {
        FIRED.get()
    }

    /// Called just before each commit of an apply and once at its end.
    pub(super) fn point() -> Result<()> {
        match LEFT.get() {
            Some(0) => {
                LEFT.set(None);
                FIRED.set(true);
                Err(AppError::Busy)
            }
            Some(left) => {
                LEFT.set(Some(left - 1));
                Ok(())
            }
            None => Ok(()),
        }
    }
}

#[cfg(not(test))]
mod crash {
    #[inline(always)]
    pub(super) fn point() -> crate::error::Result<()> {
        Ok(())
    }
}

/// How many more passes an apply makes over records that wait for a parent.
const MAX_RETRIES: usize = 8;

/// A fetched record, with its id in `sync_parked` when it was parked before.
type Queued = (Option<i64>, Record);
type Groups = BTreeMap<Option<String>, Vec<Queued>>;

/// Applies batches in the order their oldest clocks give, which puts a batch that made a parent before
/// one that made its child. Inside a batch, parent tables come first.
fn apply_groups(
    db: &mut Connection,
    groups: Groups,
    devices: &Devices,
    restoring: Option<&Restoring>,
    out: &mut Applied,
    touched: &mut BTreeSet<String>,
) -> Result<()> {
    let mut ordered: Vec<(Option<Hlc>, Option<String>, Vec<Queued>)> = groups
        .into_iter()
        .map(|(batch, mut records)| {
            records.sort_by(|a, b| order(&a.1).cmp(&order(&b.1)));
            (records.iter().filter_map(|(_, r)| oldest(r)).min(), batch, records)
        })
        .collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, batch, records) in ordered {
        apply_group(db, batch.as_deref(), records, devices, restoring, out, touched)?;
    }
    Ok(())
}

fn oldest(record: &Record) -> Option<Hlc> {
    record.clocks.values().copied().min()
}

fn clamp(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

enum Kind {
    Apply,
    Ignore,
}

fn kind(record: &Record) -> Kind {
    let Some(spec) = classes::table(&record.table) else { return Kind::Ignore };
    if !spec.syncs_key(&record.id) || key_values(spec, &record.id).is_none() {
        return Kind::Ignore;
    }
    Kind::Apply
}

/// The newest clock a record carries.
pub fn newest(record: &Record) -> Option<Hlc> {
    record.clocks.values().copied().chain(record.tombstone.as_ref().map(|t| t.purged)).max()
}

/// Parent tables first. Purges of record rows come after every live row of the batch, children first, so
/// a purge finds the rows that arrived with it and a parent's purge rarely has children left to remove.
fn order(record: &Record) -> (usize, &str) {
    let at = classes::SYNCED.iter().position(|t| t.name == record.table).unwrap_or(usize::MAX / 4);
    let purge = record.tombstone.is_some() && records::TABLES.contains(&record.table.as_str());
    (if purge { usize::MAX / 2 - at } else { at }, &record.id)
}

fn key_values<'a>(spec: &Table, id: &'a str) -> Option<Vec<&'a str>> {
    match spec.key {
        Key::Column(_) => Some(vec![id]),
        Key::Pair(..) => id.split_once('/').map(|(a, b)| vec![a, b]),
    }
}

/// Applies one batch in one transaction. When the vault refuses it, each record tries alone, so one bad
/// record doesn't hold back the rest, and what is still refused is parked.
fn apply_group(
    db: &mut Connection,
    batch: Option<&str>,
    records: Vec<Queued>,
    devices: &Devices,
    restoring: Option<&Restoring>,
    out: &mut Applied,
    touched: &mut BTreeSet<String>,
) -> Result<()> {
    match write_group(db, batch, &records, devices, restoring) {
        Ok(done) => {
            out.changed += done.changed;
            out.unchanged += done.unchanged;
            out.purged += done.purged;
            touched.extend(done.customers);
            Ok(())
        }
        Err(AppError::Conflict) if records.len() > 1 => {
            for one in records {
                apply_group(db, batch, vec![one], devices, restoring, out, touched)?;
            }
            Ok(())
        }
        Err(AppError::Conflict) => {
            let tx = db.transaction()?;
            for (parked_id, record) in &records {
                match parked_id {
                    Some(id) => {
                        let cbor = record.encode()?;
                        let still = tx.execute(
                            "UPDATE sync_parked SET at = CASE WHEN reason = 'waiting' THEN at ELSE ?2 END,
                                reason = 'waiting', ahead_ms = 0 WHERE id = ?1 AND record = ?3",
                            rusqlite::params![*id, now() as i64, cbor.as_slice()],
                        )?;
                        // A purge earlier in this apply dropped it: it is out of date and waits for nothing.
                        if still == 0 {
                            continue;
                        }
                    }
                    None => park(&tx, record, "waiting", 0)?,
                }
                repair::waiting(&tx, &record.table, &record.id)?;
            }
            crash::point()?;
            tx.commit()?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

#[derive(Default)]
struct Group {
    changed: usize,
    unchanged: usize,
    purged: usize,
    customers: BTreeSet<String>,
}

fn write_group(
    db: &mut Connection,
    batch: Option<&str>,
    records: &[Queued],
    devices: &Devices,
    restoring: Option<&Restoring>,
) -> Result<Group> {
    let label = records.iter().find_map(|(_, r)| r.label.as_deref());
    let applying = Batch::begin_remote(db, batch, label)?;
    // A child may come before its parent inside one batch. The keys are checked at commit.
    applying.tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
    let mut done = Group::default();
    let mut touched = vec![];
    for (parked_id, record) in records {
        if let Some(id) = parked_id {
            // A purge earlier in this apply may have dropped the parked copy. It is out of date then, and
            // applying it would bring back a row the purge left no trace of here.
            if !take_parked(&applying.tx, *id, record)? {
                done.unchanged += 1;
                continue;
            }
            repair::arrived(&applying.tx, &record.table, &record.id)?;
        }
        let cut = repair::cut_elsewhere(&applying.tx, record)?;
        let change = merge(&applying.tx, record, applying.now(), restoring)?;
        // The folder may already be at the top level here, so the merge changes no value.
        if cut {
            repair::received_to_root(&applying.tx, &record.id)?;
        }
        // What a newer build wrote that this one can't store is kept for the next time the row goes out.
        if let Some(spec) = classes::table(&record.table) {
            super::unknown::keep(&applying.tx, spec, record, || row_exists(&applying.tx, spec, &record.id))?;
        }
        // Where the file of a fetched document version is, for the download (ticket 11).
        super::blobs::learn(&applying.tx, record)?;
        let Some(change) = change else {
            done.unchanged += 1;
            continue;
        };
        if change.action == PURGE {
            done.purged += 1;
            continue;
        }
        done.changed += 1;
        done.customers.extend(change.customers.iter().cloned());
        if records::TABLES.contains(&record.table.as_str()) {
            receipt(&applying, record, &change, devices)?;
            if change.action == "trash" && record.label.as_deref() == Some(repair::WITH_OWNER) {
                repair::received_with_owner(&applying.tx, &record.table, &record.id)?;
            }
            if matches!(change.action, "trash" | "create")
                && record.label.as_deref() == Some(repair::REPAIRED)
            {
                repair::received_loss(&applying.tx, &record.table, &record.id)?;
            }
            touched.push((record.table.clone(), record.id.clone()));
        }
    }
    // One resolver before commit: types that lost their name hand over their records, folder cycles are
    // cut, and children follow a trashed owner. Foreign keys are checked at commit.
    if records.iter().any(|(_, r)| repair::follows(&r.table)) {
        repair::follow_redirects(&applying.tx)?;
    }
    if records.iter().any(|(_, r)| r.table == "folder") {
        repair::folder_cycles(&applying.tx)?;
    }
    repair::adopt(&applying.tx, &touched)?;
    crash::point()?;
    applying.commit(None)?;
    Ok(done)
}

/// The action of a record that removed a row for good. It has no receipt: a purge leaves no history.
const PURGE: &str = "purge";

/// What applying one record changed.
struct Change {
    action: &'static str,
    fields: Vec<&'static str>,
    /// Customers whose status may have to move.
    customers: Vec<String>,
}

/// A `change` row for the receipt, labelled with the sending device and without images.
fn receipt(batch: &Batch, record: &Record, change: &Change, devices: &Devices) -> Result<()> {
    let device = newest(record).and_then(|n| devices.get(&n.device));
    let from = device.map_or("another device", String::as_str);
    let label = match &record.label {
        Some(label) => format!("From {from}: {label}"),
        None => format!("From {from}"),
    };
    let fields = serde_json::to_string(&change.fields).map_err(|_| AppError::Storage)?;
    batch.tx.execute(
        "INSERT INTO change (batch, at, label, tbl, row_id, action, fields) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![batch.id, batch.now(), label, record.table, record.id, change.action, fields],
    )?;
    Ok(())
}

fn is_system(column: &str) -> bool {
    matches!(column, "version" | "created_at" | "updated_at" | "deleted_at" | "deleted_batch")
}

/// The clocks this device holds for a row.
fn local_clocks(db: &Connection, table: &str, id: &str) -> Result<BTreeMap<String, Hlc>> {
    let Some(stamps) = super::stamps(db, table, id)? else { return Ok(BTreeMap::new()) };
    stamps
        .clocks
        .iter()
        .map(|(name, at)| Ok((name.clone(), at.as_str().and_then(Hlc::parse).ok_or(AppError::Damaged)?)))
        .collect()
}

fn where_key(spec: &Table) -> String {
    spec.key_columns()
        .iter()
        .enumerate()
        .map(|(n, c)| format!("{c} = ?{}", n + 1))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// The row as this device has it, by column. Every name here comes from the class registry.
fn local_row(db: &Connection, spec: &Table, keys: &[&str]) -> Result<Option<BTreeMap<&'static str, Sql>>> {
    let columns: Vec<&'static str> = spec.columns.iter().map(|(c, _)| *c).collect();
    let sql = format!("SELECT {} FROM main.{} WHERE {}", columns.join(", "), spec.name, where_key(spec));
    let found: Option<Vec<Sql>> = db
        .prepare_cached(&sql)?
        .query_row(rusqlite::params_from_iter(keys), |r| (0..columns.len()).map(|n| r.get(n)).collect())
        .optional()?;
    Ok(found.map(|values| columns.into_iter().zip(values).collect()))
}

/// Whether the row a record names is in this vault.
fn row_exists(db: &Connection, spec: &Table, id: &str) -> Result<bool> {
    let keys = key_values(spec, id).ok_or(AppError::Storage)?;
    let sql = format!("SELECT 1 FROM main.{} WHERE {}", spec.name, where_key(spec));
    Ok(db.prepare_cached(&sql)?.exists(rusqlite::params_from_iter(keys))?)
}

fn clocks_json(clocks: &BTreeMap<String, Hlc>) -> String {
    let map: serde_json::Map<String, serde_json::Value> =
        clocks.iter().map(|(name, at)| (name.clone(), at.encode().into())).collect();
    serde_json::Value::Object(map).to_string()
}

/// Merges one record into its row. `None` when nothing changed.
fn merge(
    tx: &Connection,
    record: &Record,
    now: i64,
    restoring: Option<&Restoring>,
) -> Result<Option<Change>> {
    let spec = classes::table(&record.table).ok_or(AppError::Storage)?;
    let keys = key_values(spec, &record.id).ok_or(AppError::Storage)?;
    let local = local_clocks(tx, spec.name, &record.id)?;
    let row = local_row(tx, spec, &keys)?;
    let clocks = clocks_json(&record.clocks);
    let remote = Remote { table: spec.name, row_id: &record.id, clocks: &clocks };
    let newest_local = local.iter().filter(|(n, _)| *n != PURGED).map(|(_, at)| *at).max();
    let newest_remote = record.clocks.iter().filter(|(n, _)| *n != PURGED).map(|(_, at)| *at).max();

    if let Some(stone) = &record.tombstone
        && records::TABLES.contains(&spec.name)
    {
        return purge(tx, spec, record, stone, row.is_some(), &local, &remote);
    }
    // Rows without history get here: settings, pins, saved views and protected values. These are often
    // removed and made again, so whether one exists is last-writer-wins too (ticket 03's review).
    if let Some(stone) = &record.tombstone {
        let gone = row.is_some() && newest_local.is_none_or(|at| at < stone.purged);
        let sql = format!("DELETE FROM main.{} WHERE {}", spec.name, where_key(spec));
        // A row that stays keeps only the removal clock: the tombstone carries no values for its others.
        let kept = purge_only(stone.purged);
        if gone && let Some(restoring) = restoring {
            // The restored copy has the row that another device removed since: it stays, and comes back there.
            let kept = Remote { table: spec.name, row_id: &record.id, clocks: &kept };
            restore::keep_removed(tx, spec, &record.id, &kept, restoring)?;
            return Ok(None);
        }
        let remote = if gone || row.is_none() {
            remote
        } else {
            Remote { table: spec.name, row_id: &record.id, clocks: &kept }
        };
        apply_remote(tx, &remote, || {
            if gone {
                // A document's file goes with its version, as in a local purge.
                if spec.name == "document_version" {
                    let file: String =
                        tx.query_row("SELECT file FROM document_version WHERE id = ?1", [&record.id], |r| {
                            r.get(0)
                        })?;
                    crate::vault::store::note_purge(tx, &file)?;
                }
                tx.execute(&sql, rusqlite::params_from_iter(&keys))?;
            }
            Ok(())
        })?;
        return Ok(gone.then(|| Change { action: "update", fields: vec![], customers: vec![] }));
    }

    let wins = |name: &str| record.clocks.get(name).is_some_and(|at| local.get(name).is_none_or(|l| at > l));
    let Some(row) = row else {
        if records::TABLES.contains(&spec.name) {
            // A record row purged here comes back only when another device restored it after the trash
            // the purge saw, and the purge wasn't the passphrase purge, or when the row is a new one made
            // after the purge. Otherwise the tombstone goes out again, over the row that came back.
            if let Some(mine) = super::tombstone(tx, spec.name, &record.id)?
                && !restored(&mine, record.clocks.get("trash"))
                && !made_after(&mine, record.clocks.get(CREATED))
            {
                apply_remote(tx, &remote, || Ok(()))?;
                super::set_dirty(tx, spec.name, &record.id, true)?;
                return Ok(None);
            }
        } else if let Some(purged) = local.get(PURGED)
            && newest_remote.is_none_or(|at| at <= *purged)
        {
            // Other rows come back when made later.
            apply_remote(tx, &remote, || Ok(()))?;
            return Ok(None);
        }
        // The row is gone here. The clocks it left belong to values that went with it, so only the removal
        // clock stays. Kept, they would give the arriving values the clocks of edits they don't hold.
        if !local.is_empty() {
            let kept = local.get(PURGED).map_or_else(|| "{}".to_owned(), |at| purge_only(*at));
            tx.execute(
                "UPDATE sync_row SET clocks = ?3 WHERE tbl = ?1 AND row_id = ?2",
                [spec.name, record.id.as_str(), kept.as_str()],
            )?;
        }
        let live = record.values.get("deleted_at").and_then(|v| v.to_sql()).is_none_or(|v| v == Sql::Null);
        if restoring.is_some() && records::TABLES.contains(&spec.name) && live {
            restore::count_kept(tx)?;
        }
        return insert(tx, spec, record, &keys, &remote, now).map(Some);
    };

    let mut sets: Vec<(&'static str, Sql)> = vec![];
    for (column, class) in spec.columns {
        if *class == Class::Device || !wins(register(column)) {
            continue;
        }
        // A derived column is in the record only while the sender had the status pinned. A value no SQLite
        // type holds came from a newer build and can't be stored here.
        let Some(value) = record.values.get(*column).and_then(|v| v.to_sql()) else { continue };
        if row.get(column) != Some(&value) {
            sets.push((column, value));
        }
    }
    // During a restore the restored values stay where the fetched copy differs. A difference in the
    // bookkeeping columns alone, such as `updated_at`, is no edit to keep.
    if let Some(restoring) = restoring
        && sets.iter().any(|(c, _)| !matches!(*c, "created_at" | "updated_at"))
    {
        restore::keep(tx, spec, &record.id, &sets, &remote, restoring)?;
        return Ok(None);
    }
    // The row as it would be. If it breaks a uniqueness rule, it or the rival loses (spec, "Collisions and
    // repairs"), and a loss here is written instead of the record's value.
    let loss = if sets.is_empty() || !has_rules(spec.name) {
        None
    } else {
        let mut after: BTreeMap<&str, Sql> = row.clone();
        after.extend(sets.iter().map(|(c, v)| (*c, v.clone())));
        let mut mine = local.clone();
        for (name, at) in &record.clocks {
            if mine.get(name).is_none_or(|l| at > l) {
                mine.insert(name.clone(), *at);
            }
        }
        repair::make_room(tx, spec.name, &as_row(&record.id, &after), &mine)?
    };
    if let Some(loss) = loss {
        let mut after: BTreeMap<&str, Sql> = row.clone();
        after.extend(sets.iter().map(|(c, v)| (*c, v.clone())));
        for (column, value) in lost_values(tx, spec.name, &as_row(&record.id, &after), loss, now)? {
            sets.retain(|(c, _)| *c != column);
            if row.get(column) != Some(&value) {
                sets.push((column, value));
            }
        }
    }
    // This device holds a register newer than the record. The cloud copy then lacks it, which happens when
    // a row comes back over an expiry tombstone from a device that never had that edit. Sending the row
    // again puts the newer register back, so every device ends with it.
    let behind =
        local.iter().any(|(name, at)| name != PURGED && record.clocks.get(name).is_none_or(|r| r < at));
    if sets.is_empty() {
        apply_remote(tx, &remote, || Ok(()))?;
        if let Some(loss) = loss {
            repair::restamp_loss(tx, spec.name, &record.id, loss)?;
        }
        if behind {
            super::set_dirty(tx, spec.name, &record.id, true)?;
        }
        return Ok(None);
    }
    let mut assignments: Vec<String> = sets.iter().map(|(c, _)| format!("{c} = ?")).collect();
    for (column, class) in spec.columns {
        match (*column, class) {
            ("version", Class::Device) => assignments.push("version = version + 1".into()),
            ("at", Class::Device) => assignments.push(format!("at = {now}")),
            _ => {}
        }
    }
    let sql = format!(
        "UPDATE main.{} SET {} WHERE {}",
        spec.name,
        assignments.join(", "),
        spec.key_columns().iter().map(|c| format!("{c} = ?")).collect::<Vec<_>>().join(" AND ")
    );
    let values: Vec<Sql> =
        sets.iter().map(|(_, v)| v.clone()).chain(keys.iter().map(|k| Sql::Text((*k).to_owned()))).collect();
    apply_remote(tx, &remote, || {
        tx.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(values))?;
        Ok(())
    })?;
    if let Some(loss) = loss {
        repair::restamp_loss(tx, spec.name, &record.id, loss)?;
    }
    if behind {
        super::set_dirty(tx, spec.name, &record.id, true)?;
    }
    let trashed = sets.iter().find(|(c, _)| *c == "deleted_at").map(|(_, v)| *v != Sql::Null);
    let action = match trashed {
        Some(true) => "trash",
        Some(false) => "restore",
        None => "update",
    };
    let mut customers = vec![];
    match spec.name {
        "customer" => customers.push(record.id.clone()),
        "policy" => {
            for value in
                [row.get("customer_id"), sets.iter().find(|(c, _)| *c == "customer_id").map(|(_, v)| v)]
            {
                if let Some(Sql::Text(id)) = value {
                    customers.push(id.clone());
                }
            }
        }
        _ => {}
    }
    Ok(Some(Change {
        action,
        fields: sets.iter().map(|(c, _)| *c).filter(|c| !is_system(c)).collect(),
        customers,
    }))
}

/// Whether a restore after the purge beats it: only an expiry purge loses, and only to a trash register
/// newer than the one the purge saw.
fn restored(stone: &Stone, trash: Option<&Hlc>) -> bool {
    !stone.passphrase && trash.is_some_and(|at| stone.base_trash.is_none_or(|base| *at > base))
}

/// The creation register of a record row. It is stamped once, when the row is made.
const CREATED: &str = "created_at";

/// Whether a row was made after the purge, so it is a new row and not the purged one coming back. Rows an
/// automatic rule writes get the same id each time the same event happens (`records::automatic_id`), so
/// a status history row can be written again under the id of one that was purged. Any purge, the
/// passphrase purge too, leaves such a row alone: what it removed made no part of it.
fn made_after(stone: &Stone, created: Option<&Hlc>) -> bool {
    created.is_some_and(|at| *at > stone.purged)
}

/// Applies the tombstone of a record row (spec, "Trash and purge").
///
/// A row this device never had: nothing happens and nothing is kept. A row purged here too: the stronger
/// tombstone is kept. A row this device has: the local purge path runs, unless this device restored the
/// row after the trash the expiry purge saw, or the row here was made after the purge. Then the row wins
/// and goes out again whole.
fn purge(
    tx: &Connection,
    spec: &Table,
    record: &Record,
    stone: &Tombstone,
    exists: bool,
    local: &BTreeMap<String, Hlc>,
    remote: &Remote,
) -> Result<Option<Change>> {
    let theirs = Stone { purged: stone.purged, base_trash: stone.base_trash, passphrase: stone.passphrase };
    // Older copies of the row waiting here are out of date now.
    tx.execute("DELETE FROM sync_parked WHERE tbl = ?1 AND row_id = ?2", [spec.name, record.id.as_str()])?;
    repair::arrived(tx, spec.name, &record.id)?;
    if !exists {
        if super::tombstone(tx, spec.name, &record.id)?.is_some() {
            apply_remote(tx, remote, || Ok(()))?;
            super::keep_tombstone(tx, spec.name, &record.id, &theirs)?;
        }
        return Ok(None);
    }
    if restored(&theirs, local.get("trash")) || made_after(&theirs, local.get(CREATED)) {
        // The purge clock is kept beside this device's own, and the row is sent again over the tombstone.
        // Only that clock: the tombstone has no values for its other clocks, and taking them would give
        // this device's values the clocks of edits it never saw.
        let kept = purge_only(stone.purged);
        apply_remote(tx, &Remote { table: spec.name, row_id: &record.id, clocks: &kept }, || Ok(()))?;
        super::set_dirty(tx, spec.name, &record.id, true)?;
        return Ok(None);
    }
    if !stone.passphrase && records::trash::in_use(tx, spec.name, &record.id)? {
        // A record here still links to the row, made after the purging device last saw it, such as an
        // activity logged offline with a type that expired elsewhere. The local purge would refuse, so
        // the row stays. A newer trash clock makes it win over the tombstone on every device.
        let kept = purge_only(stone.purged);
        apply_remote(tx, &Remote { table: spec.name, row_id: &record.id, clocks: &kept }, || Ok(()))?;
        repair::kept_in_use(tx, spec.name, &record.id)?;
        return Ok(None);
    }
    apply_remote(tx, remote, || {
        records::trash::purge_row(tx, spec.name, &record.id, stone.passphrase)?;
        Ok(())
    })?;
    super::keep_tombstone(tx, spec.name, &record.id, &theirs)?;
    // This device now holds what the cloud holds, even if it had an edit waiting to go.
    super::set_dirty(tx, spec.name, &record.id, false)?;
    Ok(Some(Change { action: PURGE, fields: vec![], customers: vec![] }))
}

/// A clock map with only the removal clock.
fn purge_only(purged: Hlc) -> String {
    clocks_json(&BTreeMap::from([(PURGED.to_owned(), purged)]))
}

/// Whether a uniqueness rule covers the table.
fn has_rules(table: &str) -> bool {
    records::trash::UNIQUE.iter().any(|r| r.table == table)
}

/// Column values as the rules read them, with the row's id. A blob can't be part of a key, so it is left out.
fn as_row(id: &str, values: &BTreeMap<&str, Sql>) -> records::Row {
    let mut row: records::Row = values
        .iter()
        .filter_map(|(c, v)| records::to_json(v.clone()).ok().map(|v| ((*c).to_owned(), v)))
        .collect();
    row.insert("id".into(), id.into());
    row
}

/// The values a row takes when it loses under a rule. `row` holds its values as they would be, with `id`.
fn lost_values(
    tx: &Connection,
    table: &str,
    row: &records::Row,
    loss: repair::Loss,
    now: i64,
) -> Result<Vec<(&'static str, Sql)>> {
    let id = row.get("id").and_then(serde_json::Value::as_str).ok_or(AppError::Storage)?;
    Ok(match loss {
        repair::Loss::Trash => {
            vec![("deleted_at", Sql::Integer(now)), ("deleted_batch", Sql::Text(repair::batch_of(table, id)))]
        }
        repair::Loss::Unflag => vec![("is_primary", Sql::Integer(0))],
        // The old name stays in `former`, so it resolves to neither handle (`assistant::handle`).
        repair::Loss::Rename => {
            let former = row.get("handle").and_then(serde_json::Value::as_str).map(str::to_owned);
            vec![
                ("handle", Sql::Text(records::assistant::free_handle(tx, row, id)?)),
                ("former", former.map_or(Sql::Null, Sql::Text)),
            ]
        }
    })
}

/// Makes a row this device doesn't have, from every value the record carries.
fn insert(
    tx: &Connection,
    spec: &Table,
    record: &Record,
    keys: &[&str],
    remote: &Remote,
    now: i64,
) -> Result<Change> {
    let mut columns: Vec<&'static str> = spec.key_columns();
    let mut values: Vec<Sql> = keys.iter().map(|k| Sql::Text((*k).to_owned())).collect();
    for (column, class) in spec.columns {
        let value = match (*column, class) {
            ("version", Class::Device) => Some(Sql::Integer(1)),
            ("at", Class::Device) => Some(Sql::Integer(now)),
            (_, Class::Device) => None,
            _ => record.values.get(*column).and_then(|v| v.to_sql()),
        };
        if let Some(value) = value {
            columns.push(column);
            values.push(value);
        }
    }
    // A new row that breaks a uniqueness rule: it or the rival loses, and a loss here is written instead.
    let loss = if has_rules(spec.name) {
        let after: BTreeMap<&str, Sql> = columns.iter().copied().zip(values.iter().cloned()).collect();
        repair::make_room(tx, spec.name, &as_row(&record.id, &after), &record.clocks)?
    } else {
        None
    };
    if let Some(loss) = loss {
        let after: BTreeMap<&str, Sql> = columns.iter().copied().zip(values.iter().cloned()).collect();
        for (column, value) in lost_values(tx, spec.name, &as_row(&record.id, &after), loss, now)? {
            match columns.iter().position(|c| *c == column) {
                Some(at) => values[at] = value,
                None => {
                    columns.push(column);
                    values.push(value);
                }
            }
        }
    }
    let sql = format!(
        "INSERT INTO main.{} ({}) VALUES ({})",
        spec.name,
        columns.join(", "),
        vec!["?"; columns.len()].join(", ")
    );
    apply_remote(tx, remote, || {
        tx.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(&values))?;
        Ok(())
    })?;
    if let Some(loss) = loss {
        repair::restamp_loss(tx, spec.name, &record.id, loss)?;
    }
    let field = |name: &str| columns.iter().position(|c| *c == name).map(|n| &values[n]);
    let customers: Vec<String> = match spec.name {
        "customer" => vec![record.id.clone()],
        "policy" => match field("customer_id") {
            Some(Sql::Text(id)) => vec![id.clone()],
            _ => vec![],
        },
        _ => vec![],
    };
    let skip = spec.key_columns();
    Ok(Change {
        action: "create",
        fields: columns.into_iter().filter(|c| !is_system(c) && !skip.contains(c)).collect(),
        customers,
    })
}

/// Runs the status rule for customers a fetched change touched, unless their status is pinned. It is a
/// local batch, like the rule's own runs, and its history rows have the ids every device works out.
fn recompute(db: &mut Connection, touched: &BTreeSet<String>, day: NaiveDate) -> Result<()> {
    if touched.is_empty() {
        return Ok(());
    }
    let batch = Batch::begin(db, customers::AUTOMATIC_LABEL)?;
    for id in touched {
        let state: Option<(i64, Option<i64>)> = batch
            .tx
            .query_row("SELECT status_pinned, deleted_at FROM customer WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if state == Some((0, None)) {
            customers::evaluate_status_on(&batch, id, None, day)?;
        }
    }
    crash::point()?;
    batch.commit(None)?;
    Ok(())
}

fn park(tx: &Connection, record: &Record, reason: &str, ahead: u64) -> Result<()> {
    let cbor = record.encode()?;
    tx.execute(
        "INSERT INTO sync_parked (tbl, row_id, reason, ahead_ms, record, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![record.table, record.id, reason, clamp(ahead), cbor.as_slice(), now() as i64],
    )?;
    Ok(())
}

/// Takes a parked record out, if the row `id` still holds it. Ids of `sync_parked` are used again: when a
/// purge in this apply drops the parked copy, a record parked after it can get the same id, and taking that
/// one out instead would lose it.
fn take_parked(tx: &Connection, id: i64, record: &Record) -> Result<bool> {
    let cbor = record.encode()?;
    let taken = tx.execute(
        "DELETE FROM sync_parked WHERE id = ?1 AND record = ?2",
        rusqlite::params![id, cbor.as_slice()],
    )?;
    Ok(taken > 0)
}

fn unpark(db: &Connection, id: i64) -> Result<()> {
    db.execute("DELETE FROM sync_parked WHERE id = ?1", [id])?;
    Ok(())
}

/// Every parked record. One that no longer decodes is dropped; the cloud still holds it.
fn parked(db: &Connection) -> Result<Vec<(i64, Record)>> {
    parked_where(db, "true")
}

fn parked_waiting(db: &Connection) -> Result<Vec<(i64, Record)>> {
    parked_where(db, "reason = 'waiting'")
}

fn parked_where(db: &Connection, condition: &str) -> Result<Vec<(i64, Record)>> {
    let found: Vec<(i64, Vec<u8>)> = {
        let mut query =
            db.prepare_cached(&format!("SELECT id, record FROM sync_parked WHERE {condition} ORDER BY id"))?;
        query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let mut out = vec![];
    for (id, cbor) in found {
        let cbor = zeroize::Zeroizing::new(cbor);
        match Record::decode(&cbor) {
            Ok(record) => out.push((id, record)),
            Err(_) => unpark(db, id)?,
        }
    }
    Ok(out)
}
