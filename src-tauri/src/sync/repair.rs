//! Rules that a merge result can break, and how sync puts them right before the apply commits.
//!
//! Every repair is an ordinary write on this device, stamped by the triggers or by `restamp`, so it goes to
//! the other devices like any edit, and each device that sees the same merged state makes the same repair.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::{hlc::Hlc, in_batch, notice, record::Record, restamp};
use crate::{
    error::{AppError, Result},
    records::{
        self, Row,
        trash::{self, Rule, Unique},
    },
    vault::attempts::now,
};

/// The `change` label of a child that went to Trash with its owner.
pub const WITH_OWNER: &str = "Moved to Trash with its owner";

/// Notice kinds. Settings shows them by kind, with the rows they name.
pub mod kinds {
    /// A live child arrived under an owner in Trash, or its owner went to Trash on another device, so the
    /// child joined the owner's trash batch. `other` is the owner.
    pub const TRASHED_WITH_OWNER: &str = "trashed_with_owner";
    /// Two types had one name. This one went to Trash and its records moved to `other`, which kept it.
    pub const TYPE_MERGED: &str = "type_merged";
    /// Two live rows broke a pair or open-task rule. This one, made later, went to Trash.
    pub const DUPLICATE: &str = "duplicate";
    /// Two residuals of one policy began in the same month. This one, made later, went to Trash.
    /// `other` is the policy, as `policy/<id>`.
    pub const RESIDUAL: &str = "residual_duplicate";
    /// Two folders were moved into each other. This one moved to the top level.
    pub const FOLDER_TO_ROOT: &str = "folder_to_root";
    /// A fetched record names a record that hasn't arrived. It waits for 7 days.
    pub const WAITING: &str = "waiting";
    /// A fetched record waited 7 days for a record that never came, and was dropped.
    pub const DROPPED: &str = "dropped";
    /// Another device's Trash expired and purged this row, but a record here still uses it, so it stayed
    /// and went back to the other devices.
    pub const KEPT_IN_USE: &str = "kept_in_use";
}

/// The `change` label of a repair.
pub const REPAIRED: &str = "Repaired by sync";

/// What a row gives up when it loses under a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loss {
    /// It goes to Trash.
    Trash,
    /// It stops being the primary event of its policy.
    Unflag,
    /// A handle gets a new name in its conversation.
    Rename,
}

impl Loss {
    /// The clocks that the repair moves. A rename also keeps the old name in `former`.
    pub fn registers(self) -> &'static [&'static str] {
        match self {
            Loss::Trash => &["trash"],
            Loss::Unflag => &["is_primary"],
            Loss::Rename => &["handle", "former"],
        }
    }
}

/// The batch a repair of one row uses. Every device works out the same id, so a row that two devices
/// put in Trash for the same reason is in one Trash entry.
pub fn batch_of(table: &str, id: &str) -> String {
    records::automatic_id(&["sync-repair", table, id])
}

/// A row's clocks as this device holds them.
fn clocks(tx: &Connection, table: &str, id: &str) -> Result<BTreeMap<String, Hlc>> {
    let Some(stamps) = super::stamps(tx, table, id)? else { return Ok(BTreeMap::new()) };
    Ok(stamps.clocks.iter().filter_map(|(n, v)| Some((n.clone(), Hlc::parse(v.as_str()?)?))).collect())
}

/// Called before a row is written live with the values `after` (every column, with `id`). For each rule
/// the row would break, the rival with the same key loses or this row does. The row made first keeps a
/// type name, a pair, a residual month or an open task; the later `is_primary` keeps the primary flag. A
/// rival that loses is repaired here, as a write of this device. Returns what this row loses, which the
/// caller writes and restamps.
pub fn make_room(
    tx: &Connection,
    table: &str,
    after: &Row,
    mine: &BTreeMap<String, Hlc>,
) -> Result<Option<Loss>> {
    let id = after.get("id").and_then(Value::as_str).ok_or(AppError::Storage)?;
    for rule in trash::UNIQUE.iter().filter(|r| r.table == table && r.covers(after)) {
        let Some(rival) = trash::rival(tx, rule, after, Some(id))? else { continue };
        let register = if rule.kind == Unique::Primary { "is_primary" } else { "created_at" };
        let theirs = clocks(tx, table, &rival)?;
        let ours = (mine.get(register), id);
        let other = (theirs.get(register), rival.as_str());
        let keeps = if rule.kind == Unique::Primary { ours > other } else { ours < other };
        if keeps {
            let row = records::image(tx, table, &rival)?;
            let loss = loss_of(rule);
            in_batch(tx, &batch_of(table, &rival), REPAIRED, || match loss {
                Loss::Trash => {
                    records::trash_into(tx, table, &rival, &batch_of(table, &rival), now() as i64, REPAIRED)
                        .map(drop)
                }
                Loss::Unflag => {
                    tx.execute(
                        &format!(
                            "UPDATE {} SET is_primary = 0, version = version + 1 WHERE id = ?1",
                            rule.table
                        ),
                        [&rival],
                    )?;
                    Ok(())
                }
                Loss::Rename => {
                    // The old name stays in `former`: messages written before sync use it for this row,
                    // and others for the winner, so it resolves to neither from now on.
                    let name = records::assistant::free_handle(tx, &row, &rival)?;
                    tx.execute(
                        "UPDATE ai_handle SET former = handle, handle = ?2, version = version + 1 WHERE id = ?1",
                        [&rival, &name],
                    )?;
                    Ok(())
                }
            })?;
            lost(tx, rule, &rival, &row, id)?;
        } else {
            lost(tx, rule, id, after, &rival)?;
            return Ok(Some(loss_of(rule)));
        }
    }
    Ok(None)
}

fn loss_of(rule: &Rule) -> Loss {
    match rule.kind {
        Unique::Primary => Loss::Unflag,
        Unique::Handle => Loss::Rename,
        _ => Loss::Trash,
    }
}

/// The notice for a row that lost, and for a type name, the redirect of its records.
fn lost(tx: &Connection, rule: &Rule, loser: &str, row: &Row, winner: &str) -> Result<()> {
    match rule.kind {
        Unique::Name => {
            redirect(tx, rule.table, loser, winner)?;
            notice(tx, kinds::TYPE_MERGED, rule.table, loser, Some(winner))
        }
        Unique::Residual => {
            let policy = row.get("policy_id").and_then(Value::as_str).unwrap_or_default();
            notice(tx, kinds::RESIDUAL, rule.table, loser, Some(&format!("policy/{policy}")))
        }
        Unique::Pair | Unique::OpenTask => notice(tx, kinds::DUPLICATE, rule.table, loser, Some(winner)),
        // A renamed handle points at the same thing as before, so there is nothing to tell the user.
        Unique::Primary | Unique::Handle => Ok(()),
    }
}

/// Records that `from` lost its name to `to`. Earlier losers that went to `from` go to `to` now.
fn redirect(tx: &Connection, table: &str, from: &str, to: &str) -> Result<()> {
    tx.execute("UPDATE sync_redirect SET to_id = ?3 WHERE tbl = ?1 AND to_id = ?2", [table, from, to])?;
    tx.execute(
        "INSERT INTO sync_redirect (tbl, from_id, to_id) VALUES (?1, ?2, ?3)
         ON CONFLICT (tbl, from_id) DO UPDATE SET to_id = excluded.to_id",
        [table, from, to],
    )?;
    Ok(())
}

/// The columns that name a type, by type table.
fn references(table: &str) -> &'static [(&'static str, &'static str)] {
    match table {
        "activity_type" => &[("activity", "type_id")],
        "plan_type" => &[("plan", "plan_type_id"), ("customer_interest", "plan_type_id")],
        _ => &[],
    }
}

/// Whether a batch with a record of this table can need `follow_redirects`: it brings a type, which can
/// lose its name, or a record that names a type. Other batches skip the scan of every redirect.
pub fn follows(table: &str) -> bool {
    matches!(table, "activity_type" | "plan_type") || TYPED.contains(&table)
}

/// The tables whose records name a type.
const TYPED: &[&str] = &["activity", "plan", "customer_interest"];

/// Moves every record that names a type that lost its name, in Trash or not, to the type that kept it.
/// A moved row that now breaks a pair rule goes through `make_room` like any other. A losing type that is
/// live again, because someone brought it back from Trash after freeing the name, keeps its records, and
/// so does one whose winner was purged.
pub fn follow_redirects(tx: &Connection) -> Result<()> {
    let redirects: Vec<(String, String, String)> = tx
        .prepare_cached("SELECT tbl, from_id, to_id FROM sync_redirect")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (table, from, to) in redirects {
        let kind = match table.as_str() {
            "activity_type" => "activity_type",
            "plan_type" => "plan_type",
            _ => continue,
        };
        let live = records::count(
            tx,
            &format!("SELECT count(*) FROM {kind} WHERE id = ?1 AND deleted_at IS NULL"),
            [&from],
        )?;
        // A type that kept the name and was purged since takes no records: they would name a row that is
        // gone. They stay with the losing type, as on a device that never saw the two collide.
        let kept = records::count(tx, &format!("SELECT count(*) FROM {kind} WHERE id = ?1"), [&to])?;
        if live > 0 || kept == 0 {
            continue;
        }
        for (child, column) in references(kind) {
            for kid in records::ids_any(tx, child, column, &from)? {
                let mut after = records::image(tx, child, &kid)?;
                after.insert((*column).to_owned(), Value::String(to.clone()));
                let loss = make_room(tx, child, &after, &clocks(tx, child, &kid)?)?;
                in_batch(tx, &batch_of(child, &kid), REPAIRED, || {
                    if loss == Some(Loss::Trash) {
                        records::trash_into(tx, child, &kid, &batch_of(child, &kid), now() as i64, REPAIRED)?;
                    }
                    tx.execute(
                        &format!("UPDATE {child} SET {column} = ?2, version = version + 1 WHERE id = ?1"),
                        [&kid, &to],
                    )?;
                    Ok(())
                })?;
            }
        }
    }
    Ok(())
}

/// Breaks every cycle in the folder tree: in each, the folder whose `parent_id` changed last moves to the
/// top level. Every device that holds the same tree picks the same folder.
pub fn folder_cycles(tx: &Connection) -> Result<()> {
    let parents: BTreeMap<String, String> = tx
        .prepare_cached("SELECT id, parent_id FROM folder WHERE parent_id IS NOT NULL")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut settled: BTreeSet<&str> = BTreeSet::new();
    let mut cut: Vec<String> = vec![];
    for start in parents.keys() {
        let mut path: Vec<&str> = vec![];
        let mut at = Some(start.as_str());
        while let Some(folder) = at {
            if settled.contains(folder) {
                break;
            }
            if let Some(from) = path.iter().position(|f| *f == folder) {
                let cycle = &path[from..];
                let mut newest: Option<(Option<Hlc>, &str)> = None;
                for member in cycle {
                    let moved = (clocks(tx, "folder", member)?.get("parent_id").copied(), *member);
                    if newest.is_none_or(|n| moved > n) {
                        newest = Some(moved);
                    }
                }
                cut.extend(newest.map(|(_, f)| f.to_owned()));
                break;
            }
            path.push(folder);
            at = parents.get(folder).map(String::as_str);
        }
        settled.extend(path);
    }
    for folder in cut {
        in_batch(tx, &batch_of("folder", &folder), REPAIRED, || {
            tx.execute("UPDATE folder SET parent_id = NULL, version = version + 1 WHERE id = ?1", [&folder])?;
            Ok(())
        })?;
        notice(tx, kinds::FOLDER_TO_ROOT, "folder", &folder, None)?;
    }
    Ok(())
}

/// Shows the notice on a device that received a row another device sent to Trash for a uniqueness rule,
/// so every device tells the user, not only the one that saw both rows. The device that made the repair
/// may have trashed its own row before this device ever held it live, so no collision happens here.
pub fn received_loss(tx: &Connection, table: &str, id: &str) -> Result<()> {
    let row = records::image(tx, table, id)?;
    if row.get("deleted_at").is_none_or(Value::is_null)
        || row.get("deleted_batch").and_then(Value::as_str) != Some(batch_of(table, id).as_str())
    {
        return Ok(());
    }
    // The rules as they would hold if the row were live, which it was on the device that repaired it.
    let mut live = row.clone();
    live.insert("deleted_at".into(), Value::Null);
    for rule in trash::UNIQUE.iter().filter(|r| {
        r.table == table && !matches!(r.kind, Unique::Primary | Unique::Handle) && r.covers(&live)
    }) {
        if let Some(winner) = trash::rival(tx, rule, &row, Some(id))? {
            lost(tx, rule, id, &row, &winner)?;
        }
    }
    Ok(())
}

/// Whether `record` is another device's cut of a folder cycle that this device holds an older move of.
/// Checked before the record is merged. The device that cut the cycle may have replaced the move that
/// closed it, so this device can receive the cut without ever holding the cycle.
pub fn cut_elsewhere(tx: &Connection, record: &Record) -> Result<bool> {
    if record.table != "folder" || record.label.as_deref() != Some(REPAIRED) {
        return Ok(false);
    }
    let Some(theirs) = record.clocks.get("parent_id") else { return Ok(false) };
    Ok(clocks(tx, "folder", &record.id)?.get("parent_id").is_some_and(|mine| mine < theirs))
}

/// Shows the notice on a device that received a folder another device moved to the top level, so every
/// device tells the user, not only the one that cut the cycle.
pub fn received_to_root(tx: &Connection, id: &str) -> Result<()> {
    let at_top =
        tx.prepare_cached("SELECT 1 FROM folder WHERE id = ?1 AND parent_id IS NULL")?.exists([id])?;
    if at_top {
        notice(tx, kinds::FOLDER_TO_ROOT, "folder", id, None)?;
    }
    Ok(())
}

/// How long a record that names a missing record waits before it is dropped.
pub const WAIT_SECONDS: i64 = 7 * 24 * 60 * 60;

/// Drops records that waited longer than `WAIT_SECONDS` for a record that never came, each with a notice.
/// The cloud still holds them.
pub fn drop_stale(tx: &Connection, now_s: i64) -> Result<usize> {
    let stale: Vec<(i64, String, String)> = tx
        .prepare_cached("SELECT id, tbl, row_id FROM sync_parked WHERE reason = 'waiting' AND at <= ?1")?
        .query_map([now_s - WAIT_SECONDS], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, table, row_id) in &stale {
        tx.execute("DELETE FROM sync_parked WHERE id = ?1", [id])?;
        tx.execute(
            "DELETE FROM sync_notice WHERE kind = ?1 AND tbl = ?2 AND row_id = ?3",
            [kinds::WAITING, table, row_id],
        )?;
        notice(tx, kinds::DROPPED, table, row_id, None)?;
    }
    Ok(stale.len())
}

/// The notice for a record parked to wait for a missing record, unless it has one.
pub fn waiting(tx: &Connection, table: &str, row_id: &str) -> Result<()> {
    let known = tx
        .query_row(
            "SELECT 1 FROM sync_notice WHERE kind = ?1 AND tbl = ?2 AND row_id = ?3",
            [kinds::WAITING, table, row_id],
            |_| Ok(()),
        )
        .optional()?;
    if known.is_none() {
        notice(tx, kinds::WAITING, table, row_id, None)?;
    }
    Ok(())
}

/// Clears the waiting notice of a record that applied after all.
pub fn arrived(tx: &Connection, table: &str, row_id: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM sync_notice WHERE kind = ?1 AND tbl = ?2 AND row_id = ?3",
        [kinds::WAITING, table, row_id],
    )?;
    Ok(())
}

/// Gives the row the loss it took in `make_room` a clock of this device, so it goes to the others.
pub fn restamp_loss(tx: &Connection, table: &str, id: &str, loss: Loss) -> Result<()> {
    in_batch(tx, &batch_of(table, id), REPAIRED, || restamp(tx, table, id, loss.registers()))
}

/// Keeps a row that an expiry purge from another device would remove while a record here uses it. Its
/// trash register gets a new clock, newer than the trash the purge saw, so the row wins over the
/// tombstone everywhere, as a restore made after it does, and the row goes out again whole.
pub fn kept_in_use(tx: &Connection, table: &str, id: &str) -> Result<()> {
    in_batch(tx, &batch_of(table, id), REPAIRED, || restamp(tx, table, id, &["trash"]))?;
    notice(tx, kinds::KEPT_IN_USE, table, id, None)
}

/// Shows the notice on a device that received a child another device moved to Trash with its owner, so
/// every device tells the user, not only the one that made the move.
pub fn received_with_owner(tx: &Connection, table: &str, id: &str) -> Result<()> {
    if let Some((owner_table, owner)) = trash::owner_of(tx, table, id)? {
        notice(tx, kinds::TRASHED_WITH_OWNER, table, id, Some(&format!("{owner_table}/{owner}")))?;
    }
    Ok(())
}

/// Puts each live record that can't be without a trashed owner into that owner's trash batch, with the
/// owner's `deleted_at`, so restoring the batch on any device brings both back (spec, "Trash and purge",
/// and owner decision 3: the owner isn't restored). `touched` are the record rows the apply changed. Each
/// is checked as a child and, once in Trash, as an owner whose live children follow it.
pub fn adopt(tx: &Connection, touched: &[(String, String)]) -> Result<()> {
    let mut work: Vec<(String, String)> = touched.to_vec();
    let mut seen = BTreeSet::new();
    while let Some((table, id)) = work.pop() {
        if !records::TABLES.contains(&table.as_str()) || !seen.insert((table.clone(), id.clone())) {
            continue;
        }
        if let Some((owner_table, owner, batch, at)) = trash::owner_in_trash(tx, &table, &id)? {
            in_batch(tx, &batch, WITH_OWNER, || {
                records::trash_into(tx, &table, &id, &batch, at, WITH_OWNER)
            })?;
            notice(tx, kinds::TRASHED_WITH_OWNER, &table, &id, Some(&format!("{owner_table}/{owner}")))?;
        }
        if records::image(tx, &table, &id).is_ok_and(|row| !row["deleted_at"].is_null()) {
            work.extend(trash::dependents(tx, &table, &id)?.into_iter().map(|(t, kid)| (t.to_owned(), kid)));
        }
    }
    Ok(())
}
