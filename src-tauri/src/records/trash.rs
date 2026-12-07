//! Trash: what is in it, restore rules, and removal for good.

use std::sync::LazyLock;

use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;
use zeroize::Zeroizing;

use super::{Batch, Receipt, Row, TABLES, count, image, parse, rows};
use crate::{
    app::{App, blocking, read, write},
    error::{AppError, Reason, Result, invalid},
    vault::{attempts::now, db as vault_db},
};

pub const DAYS: i64 = 30;
/// Replaces the label of a purged batch, because labels can hold a name.
pub const PURGED: &str = "Deleted record";
const LINK_GONE: &str = "Linked record removed for good";

/// Selects the batch of everything in Trash.
pub static BATCHES: LazyLock<String> = LazyLock::new(|| {
    TABLES
        .iter()
        .map(|t| format!("SELECT deleted_batch FROM {t} WHERE deleted_batch IS NOT NULL"))
        .collect::<Vec<_>>()
        .join(" UNION ")
});

/// Kinds that Trash shows, main kinds first, with the text that names one.
const SHOWN: &[(&str, &str)] = &[
    ("customer", "name"),
    ("policy", "plan_name"),
    ("plan", "name"),
    ("event", "name"),
    ("document", "name"),
    ("folder", "name"),
    ("task", "title"),
    ("activity", "date"),
    ("plan_type", "name"),
    ("activity_type", "name"),
    ("event_attendee", "name"),
    ("appointment_proof", "date"),
];

/// Columns that name another record. `true` means the row makes no sense without it.
const PARENTS: &[(&str, &str, &str, bool)] = &[
    ("policy", "customer_id", "customer", true),
    ("policy", "plan_id", "plan", false),
    ("policy_residual", "policy_id", "policy", true),
    ("policy_history", "policy_id", "policy", true),
    ("status_history", "customer_id", "customer", true),
    ("consent_history", "customer_id", "customer", true),
    ("appointment_proof", "customer_id", "customer", true),
    ("appointment_proof", "document_id", "document", false),
    ("customer_interest", "customer_id", "customer", true),
    ("customer_interest", "plan_type_id", "plan_type", false),
    ("plan", "plan_type_id", "plan_type", false),
    ("event_attendee", "event_id", "event", true),
    ("event_attendee", "customer_id", "customer", false),
    ("event_policy", "event_id", "event", false),
    ("event_policy", "policy_id", "policy", false),
    ("event_outcome", "event_id", "event", true),
    ("activity", "type_id", "activity_type", false),
    ("activity", "customer_id", "customer", false),
    ("activity", "event_id", "event", false),
    ("activity", "policy_id", "policy", false),
    ("task", "customer_id", "customer", false),
    ("task", "event_id", "event", false),
    ("task", "policy_id", "policy", false),
    ("folder", "parent_id", "folder", false),
    ("document", "folder_id", "folder", false),
    ("document_link", "document_id", "document", true),
    ("ai_message", "conversation_id", "ai_conversation", true),
    ("ai_handle", "conversation_id", "ai_conversation", true),
    ("ai_chart", "handle_id", "ai_handle", true),
    ("ai_release", "conversation_id", "ai_conversation", true),
    ("ai_comparison", "conversation_id", "ai_conversation", true),
];

fn parent_of(table: &str, column: &str) -> Option<&'static str> {
    PARENTS.iter().find(|p| p.0 == table && p.1 == column).map(|p| p.2)
}

/// True when a live record points at this one.
pub fn has_children(db: &Connection, table: &str, id: &str) -> Result<bool> {
    for (child, column, parent, _) in PARENTS {
        let sql = format!("SELECT count(*) FROM {child} WHERE {column} = ?1 AND deleted_at IS NULL");
        if *parent == table && count(db, &sql, [id])? > 0 {
            return Ok(true);
        }
    }
    let links =
        "SELECT count(*) FROM document_link WHERE kind = ?1 AND record_id = ?2 AND deleted_at IS NULL";
    Ok(count(db, links, [table, id])? > 0)
}

/// What a row can't bring back because a live one has its place. Each names the kind to report.
pub enum Collision {
    /// The row is redundant, so it stays in Trash.
    Stays(&'static str),
    /// The row returns with one column changed.
    Without(&'static str, Value, &'static str),
}

/// What two live rows that meet under a uniqueness rule compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unique {
    /// A type name (NOCASE). The row made first keeps it.
    Name,
    /// A pair table. The row made later goes to Trash.
    Pair,
    /// One primary `event_policy` per policy. The later `is_primary` wins.
    Primary,
    /// One residual per policy and month. The later row goes to Trash.
    Residual,
    /// One open task per customer, source and purpose. The later task goes to Trash.
    OpenTask,
    /// One live handle per conversation and name. The row made first keeps the name; the other gets a new one.
    Handle,
}

/// One partial unique index of the schema: live rows of `table` with equal `columns`, among the rows
/// `applies` to (in SQL, `when`), can't be two.
pub struct Rule {
    pub table: &'static str,
    pub kind: Unique,
    pub columns: &'static [&'static str],
    when: &'static str,
    applies: fn(&Row) -> bool,
}

/// The uniqueness rules, in the order restore checks them. Restore and sync both use them (spec,
/// "Collisions and repairs").
pub const UNIQUE: &[Rule] = &[
    Rule { table: "plan_type", kind: Unique::Name, columns: &["name"], when: "", applies: |_| true },
    Rule { table: "activity_type", kind: Unique::Name, columns: &["name"], when: "", applies: |_| true },
    Rule {
        table: "customer_interest",
        kind: Unique::Pair,
        columns: &["customer_id", "plan_type_id"],
        when: "",
        applies: |_| true,
    },
    Rule {
        table: "document_link",
        kind: Unique::Pair,
        columns: &["document_id", "kind", "record_id"],
        when: "",
        applies: |_| true,
    },
    Rule {
        table: "policy_residual",
        kind: Unique::Residual,
        columns: &["policy_id", "from_month"],
        when: "",
        applies: |_| true,
    },
    Rule {
        table: "task",
        kind: Unique::OpenTask,
        columns: &["customer_id", "source_kind", "source_ref", "purpose"],
        when: " AND state = 'open'",
        applies: |row| row.get("state").is_some_and(|v| v == "open"),
    },
    Rule {
        table: "event_policy",
        kind: Unique::Pair,
        columns: &["event_id", "policy_id"],
        when: "",
        applies: |_| true,
    },
    Rule {
        table: "event_policy",
        kind: Unique::Primary,
        columns: &["policy_id"],
        when: " AND is_primary = 1",
        applies: |row| row.get("is_primary").is_some_and(|v| v == 1),
    },
    Rule {
        table: "event_attendee",
        kind: Unique::Pair,
        columns: &["event_id", "customer_id"],
        when: "",
        applies: |_| true,
    },
    Rule {
        table: "ai_handle",
        kind: Unique::Handle,
        columns: &["conversation_id", "handle"],
        when: "",
        applies: |_| true,
    },
];

impl Rule {
    /// Whether the rule covers a row with these values. A row in Trash is covered by none.
    pub fn covers(&self, row: &Row) -> bool {
        row.get("deleted_at").is_none_or(Value::is_null) && (self.applies)(row)
    }
}

/// The id of a live row, other than `except`, that takes the place `row` needs under `rule`. A null
/// column never matches, as in the partial indexes.
pub fn rival(db: &Connection, rule: &Rule, row: &Row, except: Option<&str>) -> Result<Option<String>> {
    let matches: Vec<String> =
        rule.columns.iter().enumerate().map(|(n, c)| format!("{c} = ?{}", n + 1)).collect();
    let sql = format!(
        "SELECT id FROM {} WHERE deleted_at IS NULL AND {}{} AND id IS NOT ?{} LIMIT 1",
        rule.table,
        matches.join(" AND "),
        rule.when,
        rule.columns.len() + 1
    );
    let values: Vec<rusqlite::types::Value> = rule
        .columns
        .iter()
        .map(|c| super::to_sql(row.get(*c).unwrap_or(&Value::Null)))
        .chain([except.map_or(rusqlite::types::Value::Null, |e| rusqlite::types::Value::Text(e.to_owned()))])
        .collect();
    let found = rows(db, &sql, rusqlite::params_from_iter(values))?;
    Ok(found.first().and_then(|r| r["id"].as_str()).map(str::to_owned))
}

/// Looks for a live row that a uniqueness rule puts in the way of this one. Type names aren't checked here:
/// restore leaves that to the index.
pub fn collision(db: &Connection, table: &str, row: &Row) -> Result<Option<Collision>> {
    for rule in UNIQUE.iter().filter(|r| r.table == table && r.kind != Unique::Name && (r.applies)(row)) {
        if rival(db, rule, row, None)?.is_none() {
            continue;
        }
        // Each kind is named here, so the page can check it has words for every one.
        return Ok(Some(match (rule.table, rule.kind) {
            ("event_policy", Unique::Primary) => Collision::Without("is_primary", 0.into(), "event_policy"),
            ("event_policy", _) => Collision::Stays("event_policy"),
            ("event_attendee", _) => Collision::Without("customer_id", Value::Null, "customer"),
            ("customer_interest", _) => Collision::Stays("customer_interest"),
            ("document_link", _) => Collision::Stays("document_link"),
            ("policy_residual", _) => Collision::Stays("policy_residual"),
            ("task", _) => Collision::Stays("task"),
            _ => continue,
        }));
    }
    Ok(None)
}

/// Refuses to bring back a record whose owner stays in Trash.
pub fn check_parents(db: &Connection, batch: &str) -> Result<()> {
    for (table, column, parent, needed) in PARENTS {
        if !needed {
            continue;
        }
        let sql = format!(
            "SELECT count(*) FROM {table} t JOIN {parent} p ON p.id = t.{column}
             WHERE t.deleted_batch = ?1 AND p.deleted_at IS NOT NULL AND p.deleted_batch IS NOT ?1"
        );
        if count(db, &sql, [batch])? > 0 {
            return Err(AppError::ParentInTrash);
        }
    }
    Ok(())
}

/// Puts back the links that the deletion cleared on records it kept, such as an event attendee.
pub fn relink(restored: &Batch, batch: &str) -> Result<()> {
    let changes: Vec<(String, String, String, String)> = restored
        .tx
        .prepare(
            "SELECT tbl, row_id, before, after FROM change WHERE batch = ?1 AND action = 'update'
             AND undone = 0 AND before IS NOT NULL ORDER BY id DESC",
        )?
        .query_map([batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (table, id, before, after) in changes {
        let Ok(current) = super::live(&restored.tx, &table, &id) else { continue };
        let (before, after) = (parse(&before)?, parse(&after)?);
        let mut patch = Row::new();
        for (column, was) in &before {
            // A document link names the table it points at in its own row.
            let kind = before
                .get("kind")
                .and_then(Value::as_str)
                .filter(|_| table == "document_link" && column == "record_id");
            let Some(parent) = parent_of(&table, column).or(kind) else { continue };
            let Some(target) = was.as_str() else { continue };
            if after[column] != *was
                && current[column] == after[column]
                && super::live(&restored.tx, parent, target).is_ok()
            {
                patch.insert(column.clone(), was.clone());
            }
        }
        match restored.update(&table, &id, &patch, None) {
            // Someone linked the same record again meanwhile, so there is nothing to put back.
            Ok(_) | Err(AppError::Conflict) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Clears traces of a row that is about to be purged.
pub fn forget_row(db: &Connection, table: &str, id: &str, batch: &str) -> Result<()> {
    db.execute("UPDATE change SET before = NULL, after = NULL, label = ?2 WHERE row_id = ?1", [id, PURGED])?;
    // The last view can hold a name in its address.
    db.execute(
        "DELETE FROM draft WHERE instr(key, ?1) > 0 OR (key = 'view:last' AND instr(body, ?1) > 0)",
        [id],
    )?;
    forget_visits(db, table, id)?;
    // The assistant's copies hold projected columns of customers, policies and the rest by id.
    super::assistant::drop_snapshots_holding(db, id)?;
    // A saved view can hold a customer's name as its search text.
    if table == "customer" {
        let name = image(db, table, id)?["name"].as_str().unwrap_or_default().to_lowercase();
        db.execute(
            "DELETE FROM draft WHERE key LIKE 'views:%'
             AND (instr(body, ?1) > 0 OR (?2 <> '' AND instr(lower(body), ?2) > 0))",
            [id, &name],
        )?;
    }
    // Records that point here lose the link. Their history keeps that fact for a later restore.
    for (child, column, parent, needed) in PARENTS {
        if *parent != table || *needed {
            continue;
        }
        db.execute(
            &format!(
                "INSERT INTO change (batch, at, label, tbl, row_id, action, fields)
                 SELECT 'purge:' || ?1, ?2, ?3, '{child}', id, 'update', json_array('{column}')
                 FROM {child} WHERE {column} = ?1 AND deleted_batch IS NOT ?4"
            ),
            params![id, now() as i64, LINK_GONE, batch],
        )?;
    }
    Ok(())
}

/// Removes one row for good because another device purged it, whether or not it is in Trash here. This
/// is the local purge path for one row: the traces `forget_row` clears, the encrypted files of a document,
/// and the row itself. A passphrase purge always wins, so records that can't be without this one go too,
/// each leaving its own tombstone, and records that only point at it lose the link. Returns the files to
/// remove, which are noted for `Store::finish_purges` as a local purge notes them.
pub fn purge_row(db: &Connection, table: &str, id: &str, passphrase: bool) -> Result<Vec<String>> {
    let table = super::known(table)?;
    let batch: Option<String> =
        db.query_row(&format!("SELECT deleted_batch FROM {table} WHERE id = ?1"), [id], |r| r.get(0))?;
    forget_row(db, table, id, batch.as_deref().unwrap_or_default())?;
    let mut files = vec![];
    for (child, column, parent, needed) in PARENTS {
        if *parent != table {
            continue;
        }
        // A link that may not be empty can't be cleared, so that record goes too.
        let required = *needed
            || count(
                db,
                "SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2 AND \"notnull\" = 1",
                [child, column],
            )? > 0;
        for kid in super::ids_any(db, child, column, id)? {
            if required {
                files.extend(purge_row(db, child, &kid, passphrase)?);
            } else {
                db.execute(
                    &format!("UPDATE {child} SET {column} = NULL, version = version + 1 WHERE id = ?1"),
                    [&kid],
                )?;
            }
        }
    }
    if table == "document" {
        let mut query = db.prepare("SELECT file FROM document_version WHERE document_id = ?1")?;
        let found = query.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        for file in &found {
            crate::vault::store::note_purge(db, file)?;
        }
        files.extend(found);
    }
    db.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?;
    crate::sync::note_tombstone(db, table, id, passphrase)?;
    Ok(files)
}

/// The record that a live row can't be without, when that record is in Trash: its table, id, batch and
/// `deleted_at`. `None` when the row is in Trash itself, or every such record is live.
pub fn owner_in_trash(
    db: &Connection,
    table: &str,
    id: &str,
) -> Result<Option<(&'static str, String, String, i64)>> {
    for (child, column, parent, needed) in PARENTS {
        if !needed || *child != table {
            continue;
        }
        let found = rows(
            db,
            &format!(
                "SELECT p.id, p.deleted_batch, p.deleted_at FROM {child} c JOIN {parent} p ON p.id = c.{column}
                 WHERE c.id = ?1 AND c.deleted_at IS NULL AND p.deleted_at IS NOT NULL AND p.deleted_batch IS NOT NULL"
            ),
            [id],
        )?;
        if let Some(owner) = found.first()
            && let (Some(owner_id), Some(batch), Some(at)) =
                (owner["id"].as_str(), owner["deleted_batch"].as_str(), owner["deleted_at"].as_i64())
        {
            return Ok(Some((parent, owner_id.to_owned(), batch.to_owned(), at)));
        }
    }
    Ok(None)
}

/// The first record this row can't be without, as (table, id), in any state.
pub fn owner_of(db: &Connection, table: &str, id: &str) -> Result<Option<(&'static str, String)>> {
    for (child, column, parent, needed) in PARENTS {
        if !needed || *child != table {
            continue;
        }
        let found = rows(db, &format!("SELECT {column} AS owner FROM {child} WHERE id = ?1"), [id])?;
        if let Some(owner) = found.first().and_then(|r| r["owner"].as_str()) {
            return Ok(Some((parent, owner.to_owned())));
        }
    }
    Ok(None)
}

/// Whether a record that only links to this one, by a link that may not be empty and that the schema
/// doesn't clear, still names it, in Trash or not. The local purge refuses such a row with `InUse`, as a
/// type that an activity, plan or interest uses. A remote expiry purge keeps it for the same reason.
pub fn in_use(db: &Connection, table: &str, id: &str) -> Result<bool> {
    for (child, column, parent, needed) in PARENTS {
        if *needed || *parent != table {
            continue;
        }
        let required = count(
            db,
            "SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2 AND \"notnull\" = 1",
            [child, column],
        )? > 0;
        let cascades = count(
            db,
            "SELECT count(*) FROM pragma_foreign_key_list(?1) WHERE \"from\" = ?2 AND on_delete = 'CASCADE'",
            [child, column],
        )? > 0;
        if required
            && !cascades
            && count(db, &format!("SELECT count(*) FROM {child} WHERE {column} = ?1"), [id])? > 0
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The live records that can't be without this one, as (table, id).
pub fn dependents(db: &Connection, table: &str, id: &str) -> Result<Vec<(&'static str, String)>> {
    let mut out = vec![];
    for (child, column, parent, needed) in PARENTS {
        if *needed && *parent == table {
            out.extend(super::ids(db, child, column, id)?.into_iter().map(|kid| (*child, kid)));
        }
    }
    Ok(out)
}

/// Takes a purged record out of the pinned and recent lists, since they hold its name.
fn forget_visits(db: &Connection, kind: &str, id: &str) -> Result<()> {
    use rusqlite::OptionalExtension;
    for key in super::visits::KEYS {
        let Some(body) = db
            .query_row("SELECT body FROM draft WHERE key = ?1", [key], |r| r.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        // A list that doesn't parse can't be filtered, and it could still hold the name.
        let Ok(Value::Array(mut list)) = serde_json::from_str::<Value>(&body) else {
            db.execute("DELETE FROM draft WHERE key = ?1", [key])?;
            continue;
        };
        let before = list.len();
        list.retain(|v| !(v["kind"] == kind && v["id"] == id));
        if list.len() == before {
            continue;
        }
        if list.is_empty() {
            db.execute("DELETE FROM draft WHERE key = ?1", [key])?;
        } else {
            db.execute("UPDATE draft SET body = ?2 WHERE key = ?1", [key, &Value::Array(list).to_string()])?;
        }
    }
    Ok(())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Missing {
    /// What the link pointed at, such as "customer".
    kind: String,
    /// True when it was removed for good. False when it is still in Trash.
    removed: bool,
    /// True when it could not come back because a live record has its place.
    duplicate: bool,
}

impl Missing {
    pub fn duplicate(kind: &str) -> Self {
        Self { kind: kind.into(), removed: false, duplicate: true }
    }
}

#[derive(Serialize, Debug)]
pub struct Restored {
    batch: String,
    id: Option<String>,
    missing: Vec<Missing>,
}

pub fn restore(db: &mut Connection, batch: &str) -> Result<Restored> {
    let (Receipt { batch: new, id }, mut missing) = super::restore(db, batch)?;
    missing.extend(self::missing(db, &new)?);
    Ok(Restored { batch: new, id, missing })
}

/// Links of just-restored records that lead nowhere.
fn missing(db: &Connection, restored: &str) -> Result<Vec<Missing>> {
    let mut out = vec![];
    let changes = rows(
        db,
        "SELECT tbl, row_id, json_extract(before, '$.deleted_at') AS since FROM change
         WHERE batch = ?1 AND action = 'restore'",
        [restored],
    )?;
    for change in &changes {
        let (Some(table), Some(id)) = (change["tbl"].as_str(), change["row_id"].as_str()) else { continue };
        let row = image(db, table, id)?;
        let mut look = |kind: &str, target: &str| -> Result<()> {
            match image(db, kind, target) {
                Ok(found) if found["deleted_at"].is_null() => {}
                Ok(_) => out.push(Missing { kind: kind.into(), removed: false, duplicate: false }),
                Err(AppError::NotFound) => {
                    out.push(Missing { kind: kind.into(), removed: true, duplicate: false })
                }
                Err(error) => return Err(error),
            }
            Ok(())
        };
        for (_, column, parent, _) in PARENTS.iter().filter(|p| p.0 == table) {
            if let Some(target) = row[*column].as_str() {
                look(parent, target)?;
            }
        }
        if table == "document_link"
            && let (Some(kind), Some(target)) = (row["kind"].as_str(), row["record_id"].as_str())
        {
            look(kind, target)?;
        }
        for gone in rows(
            db,
            "SELECT DISTINCT f.value AS column_name FROM change c, json_each(c.fields) f
             WHERE c.tbl = ?1 AND c.row_id = ?2 AND c.label = ?3 AND c.at >= ?4",
            params![table, id, LINK_GONE, change["since"].as_i64().unwrap_or(0)],
        )? {
            let column = gone["column_name"].as_str().unwrap_or_default();
            if row.get(column).is_some_and(|v| v.is_null())
                && let Some(kind) = parent_of(table, column)
            {
                out.push(Missing { kind: kind.into(), removed: true, duplicate: false });
            }
        }
    }
    Ok(out)
}

#[derive(Serialize, Debug)]
pub struct Item {
    /// The batch.
    id: String,
    title: String,
    /// The kind of the main records and how many there are.
    kind: &'static str,
    main: u64,
    /// Everything else that returns with them.
    others: u64,
    at: i64,
    days_left: i64,
}

pub fn list(db: &Connection, now: i64) -> Result<Vec<Item>> {
    let mut out: Vec<Item> = vec![];
    // The total covers the parts that Trash does not list on their own.
    let union = TABLES
        .iter()
        .map(|t| format!("SELECT deleted_batch AS b FROM {t} WHERE deleted_batch IS NOT NULL"))
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    let totals: std::collections::HashMap<String, u64> = db
        .prepare(&format!("SELECT b, count(*) FROM ({union}) GROUP BY b"))?
        .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut seen = std::collections::HashSet::new();
    for (kind, title) in SHOWN {
        for row in rows(
            db,
            &format!(
                "SELECT deleted_batch AS id, min({title}) AS title, count(*) AS main, max(deleted_at) AS at
                 FROM {kind} WHERE deleted_batch IS NOT NULL GROUP BY deleted_batch"
            ),
            [],
        )? {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            if !seen.insert(id.clone()) {
                continue;
            }
            let (main, at) = (row["main"].as_u64().unwrap_or(0), row["at"].as_i64().unwrap_or(0));
            out.push(Item {
                title: row["title"].as_str().unwrap_or_default().to_owned(),
                kind,
                main,
                others: totals.get(&id).copied().unwrap_or(main).saturating_sub(main),
                at,
                // A part of a day counts as a day, so "1 day left" is never already over.
                days_left: ((at + DAYS * 86_400 - now).max(0) + 86_399) / 86_400,
                id,
            });
        }
    }
    out.sort_by_key(|item| -item.at);
    Ok(out)
}

/// The kind word a record of `table` counts as in a Trash batch. An event of kind `meeting` is `meeting`,
/// since a meeting is with a client.
fn kind_word(table: &str, meeting: bool) -> &'static str {
    match table {
        "customer" | "customer_interest" | "status_history" | "consent_history" => "customer",
        "policy" | "policy_residual" | "policy_history" | "event_policy" => "policy",
        "plan" => "plan",
        "event" | "event_outcome" if meeting => "meeting",
        "event" | "event_outcome" => "event",
        "event_attendee" => "attendee",
        "appointment_proof" => "soa",
        "document" | "document_link" => "document",
        "folder" => "folder",
        "task" => "task",
        "activity" => "activity",
        "plan_type" => "plan_type",
        "activity_type" => "activity_type",
        _ => "conversation",
    }
}

/// One Trash batch as the assistant counts it: every kind of record it holds, so a batch is classed by
/// all it holds and not by its main record (`tools.md` §5.2). No title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub batch: String,
    /// The main record's kind, as Trash shows it.
    pub main_kind: &'static str,
    pub main: u64,
    /// Every kind word in the batch, sorted, each once.
    pub kinds: Vec<&'static str>,
    pub at: i64,
    pub days_left: i64,
}

pub fn held(db: &Connection, now: i64) -> Result<Vec<Held>> {
    let mut kinds: std::collections::HashMap<String, std::collections::BTreeSet<&'static str>> =
        Default::default();
    for table in TABLES {
        let meeting = if *table == "event" {
            "kind = 'meeting'"
        } else if *table == "event_outcome" {
            "EXISTS (SELECT 1 FROM event e WHERE e.id = event_outcome.event_id AND e.kind = 'meeting')"
        } else {
            "0"
        };
        let sql =
            format!("SELECT DISTINCT deleted_batch, {meeting} FROM {table} WHERE deleted_batch IS NOT NULL");
        let mut query = db.prepare(&sql)?;
        let found = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)))?;
        for row in found {
            let (batch, meeting) = row?;
            kinds.entry(batch).or_default().insert(kind_word(table, meeting));
        }
    }
    Ok(list(db, now)?
        .into_iter()
        .map(|item| Held {
            kinds: kinds.remove(&item.id).map(|k| k.into_iter().collect()).unwrap_or_default(),
            main_kind: if item.kind == "event_attendee" {
                "attendee"
            } else if item.kind == "appointment_proof" {
                "soa"
            } else {
                item.kind
            },
            main: item.main,
            at: item.at,
            days_left: item.days_left,
            batch: item.id,
        })
        .collect())
}

/// Purges what has been in Trash for 30 days and returns the files to delete.
/// A batch that something still depends on waits for a later run.
pub fn purge_expired(db: &mut Connection, now: i64) -> Result<Vec<String>> {
    let union = TABLES
        .iter()
        .map(|t| {
            format!("SELECT deleted_batch AS b, deleted_at AS at FROM {t} WHERE deleted_batch IS NOT NULL")
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    let due: Vec<String> = db
        .prepare(&format!("SELECT b FROM ({union}) GROUP BY b HAVING max(at) <= ?1 ORDER BY max(at)"))?
        .query_map([now - DAYS * 86_400], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    purge_all(db, due, false).map(|(files, _)| files)
}

/// Purges in rounds, since one batch can be held by another. Returns files and what is left.
fn purge_all(db: &mut Connection, mut batches: Vec<String>, passphrase: bool) -> Result<(Vec<String>, u64)> {
    let mut files = vec![];
    loop {
        let before = batches.len();
        let mut left = vec![];
        for batch in batches {
            match super::purge_as(db, &batch, passphrase) {
                Ok(found) => files.extend(found),
                Err(AppError::InUse { .. }) => left.push(batch),
                Err(error) => return Err(error),
            }
        }
        if left.is_empty() || left.len() == before {
            return Ok((files, left.len() as u64));
        }
        batches = left;
    }
}

#[tauri::command]
pub async fn trash_list(shared: App<'_>) -> Result<Vec<Item>> {
    read(&shared, |db| list(db, now() as i64)).await
}

#[tauri::command]
pub async fn trash_restore(shared: App<'_>, batch: String) -> Result<Restored> {
    write(&shared, move |db| restore(db, &batch)).await
}

/// Removes batches before their 30 days are over. Needs the passphrase. Returns how many stayed.
#[tauri::command]
pub async fn trash_purge(shared: App<'_>, batches: Vec<String>, passphrase: String) -> Result<u64> {
    let passphrase = Zeroizing::new(passphrase);
    if batches.is_empty() {
        return invalid("batches", Reason::Required);
    }
    blocking(&shared, move |s, _| s.vault().purge(batches, &passphrase)).await
}

impl crate::vault::Vault {
    pub fn purge(&mut self, batches: Vec<String>, passphrase: &str) -> Result<u64> {
        self.confirm_passphrase(passphrase)?;
        let (db, store, _) = self.workspace()?;
        let (_, left) = purge_all(db, batches, true)?;
        let removed = store.finish_purges(db);
        // Without this the WAL can still hold the deleted rows.
        let _ = vault_db::checkpoint(db);
        removed?;
        Ok(left)
    }

    /// Removes expired Trash, old snapshots and old replaced vaults. Problems here never stop an unlock.
    pub fn clean_up(&mut self) {
        let dir = self.dir();
        let Ok((db, store, _)) = self.workspace() else { return };
        vault_db::drop_old_snapshots(&dir, now());
        // Replaced records may still use a document that is in Trash here, so Trash waits for them.
        // Old assistant conversations go to Trash first, so their rows leave with the rest of it later.
        let _ = super::assistant::expire(db, now() as i64);
        // Ends what a lock or a quit left of the assistant's requests, and drops rows past their retention.
        let _ = crate::ai::sent::recover(db, now() as i64);
        // The names and notes the assistant's redactor and tripwire look for, while the vault is open.
        let _ = crate::ai::unlocked(db);
        // The assistant's snapshot copies for this week and this day, on a device that turned it on.
        // With both the assistant and the weekly insights off, nothing reads them, so none are kept.
        if crate::ai::enabled(db).unwrap_or(false) {
            let _ = crate::ai::agg::keep_copies(db, super::today());
        } else if !crate::ai::insights::on(db).unwrap_or(true) {
            let _ = super::assistant::drop_all_snapshots(db);
        }
        // This week's insights, with the assistant on or off. Another device may have built them already.
        let _ = crate::ai::insights::ensure(db, super::today());
        // This week's plan state, so every device shows one. It works with the assistant off.
        let _ = crate::ai::plan::ensure(db, super::today());
        if !vault_db::snapshots(&dir).iter().any(|s| s.replaced) {
            // Purges that fail now stay recorded, so the next unlock finishes them.
            let _ = purge_expired(db, now() as i64);
            // Going back to a copy stops file cleanup while those records are kept. From the next
            // unlock, files that nothing lists go to quarantine for 30 days first.
            let _ = std::fs::remove_file(dir.join(crate::vault::store::HOLD));
        }
        let _ = store.finish_purges(db);
        let _ = vault_db::checkpoint(db);
        self.drop_old_replaced(now());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        records::{customers, forget_images, live, undo},
        row,
        vault::{Vault, db::memory},
    };

    fn add(db: &mut Connection, table: &str, row: Row) -> String {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create(table, row).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn trash(db: &mut Connection, table: &str, id: &str) -> String {
        let batch = Batch::begin(db, "Delete").unwrap();
        batch.trash(table, id).unwrap();
        batch.commit(None).unwrap().batch
    }

    fn age(db: &Connection, table: &str, days: i64) {
        db.execute(
            &format!("UPDATE {table} SET deleted_at = ?1 WHERE deleted_at IS NOT NULL"),
            [now() as i64 - days * 86_400],
        )
        .unwrap();
    }

    fn policy(db: &mut Connection, customer: &str) -> String {
        add(
            db,
            "policy",
            row! { "customer_id" => customer, "plan_name" => "Gold", "plan_type" => "x", "carrier" => "y" },
        )
    }

    fn document(db: &mut Connection, file: &str) -> String {
        let id = add(db, "document", row! { "name" => "scan" });
        db.execute(
            "INSERT INTO document_version VALUES (?1, ?2, ?3, x'00', 1, 'h', 'm', 0)",
            [format!("v{file}"), id.clone(), file.into()],
        )
        .unwrap();
        id
    }

    #[test]
    fn a_restored_policy_that_ended_meanwhile_is_ended_and_one_undo_takes_it_back() {
        use crate::records::{policies, today};
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        let past = |n: u64| (today() - chrono::Days::new(n)).to_string();
        let policy = policy(&mut db, &customer);
        db.execute(
            "UPDATE policy SET status = 'active', ever_active = 1, effective_date = ?1, end_date = ?2",
            [past(40), today().to_string()],
        )
        .unwrap();
        customers::evaluate_all(&mut db).unwrap();
        let status = |db: &Connection| {
            let of = |table, id| live(db, table, id).unwrap()["status"].as_str().unwrap().to_owned();
            (of("policy", &policy), of("customer", &customer))
        };
        assert_eq!(status(&db).1, "client");
        let batch = policies::delete(&mut db, &policy).unwrap().batch;
        // Days go by in Trash.
        db.execute("UPDATE policy SET end_date = ?1", [past(1)]).unwrap();
        let restored = restore(&mut db, &batch).unwrap();
        assert_eq!(status(&db), ("ended".into(), "inactive".into()));
        undo(&mut db, &restored.batch).unwrap();
        assert!(live(&db, "policy", &policy).is_err());
    }

    #[test]
    fn restoring_a_customer_returns_records_and_links_even_after_a_lock() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        let policy = policy(&mut db, &customer);
        let event =
            add(&mut db, "event", row! { "name" => "e", "kind" => "seminar", "date" => "2026-01-01" });
        let attendee = add(
            &mut db,
            "event_attendee",
            row! { "event_id" => event, "customer_id" => customer, "name" => "Ann" },
        );
        let batch = customers::delete(&mut db, &customer).unwrap().batch;
        assert!(live(&db, "event_attendee", &attendee).unwrap()["customer_id"].is_null());
        forget_images(&db).unwrap();
        assert_eq!(undo(&mut db, &batch), Err(AppError::NotFound));
        let restored = restore(&mut db, &batch).unwrap();
        assert_eq!(restored.missing, []);
        assert!(live(&db, "policy", &policy).is_ok() && live(&db, "customer", &customer).is_ok());
        assert_eq!(live(&db, "event_attendee", &attendee).unwrap()["customer_id"], customer.as_str());
        undo(&mut db, &restored.batch).unwrap();
        assert!(live(&db, "customer", &customer).is_err());
        assert!(live(&db, "event_attendee", &attendee).unwrap()["customer_id"].is_null());
    }

    #[test]
    fn a_record_does_not_return_without_its_owner() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        let policy = policy(&mut db, &customer);
        let first = trash(&mut db, "policy", &policy);
        let second = trash(&mut db, "customer", &customer);
        assert_eq!(restore(&mut db, &first).unwrap_err(), AppError::ParentInTrash);
        restore(&mut db, &second).unwrap();
        restore(&mut db, &first).unwrap();
    }

    #[test]
    fn restore_reports_a_missing_link_target() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        let task = add(
            &mut db,
            "task",
            row! { "title" => "t", "due_date" => "2026-01-01", "customer_id" => customer },
        );
        let document = document(&mut db, "f1");
        let link = add(
            &mut db,
            "document_link",
            row! { "document_id" => document, "kind" => "customer", "record_id" => customer },
        );
        let batch = Batch::begin(&mut db, "Delete").unwrap();
        batch.trash("task", &task).unwrap();
        batch.trash("document", &document).unwrap();
        batch.trash("document_link", &link).unwrap();
        let kept = batch.commit(None).unwrap().batch;
        let owner = trash(&mut db, "customer", &customer);

        let gone = |removed| Missing { kind: "customer".into(), removed, duplicate: false };
        let restored = restore(&mut db, &kept).unwrap();
        assert_eq!(restored.missing, [gone(false), gone(false)]);
        undo(&mut db, &restored.batch).unwrap();
        super::super::purge(&mut db, &owner).unwrap();
        let restored = restore(&mut db, &kept).unwrap();
        assert_eq!(restored.missing, [gone(true), gone(true)]);
        assert!(live(&db, "task", &task).unwrap()["customer_id"].is_null());
        assert!(live(&db, "document", &document).is_ok());
    }

    #[test]
    fn an_event_returns_beside_the_one_that_took_its_place() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        let policy = policy(&mut db, &customer);
        let event = |db: &mut Connection| {
            add(db, "event", row! { "name" => "e", "kind" => "seminar", "date" => "2026-01-01" })
        };
        let (first, second) = (event(&mut db), event(&mut db));
        let link = |db: &mut Connection, event: &str| {
            add(
                db,
                "event_policy",
                row! { "event_id" => event, "policy_id" => policy, "kind" => "direct", "is_primary" => 1 },
            )
        };
        let seat = |db: &mut Connection| {
            add(
                db,
                "event_attendee",
                row! { "event_id" => first, "customer_id" => customer, "name" => "Ann" },
            )
        };
        let (old_link, old_seat) = (link(&mut db, &first), seat(&mut db));
        let removed = trash(&mut db, "event_attendee", &old_seat);
        seat(&mut db);
        let batch = Batch::begin(&mut db, "Delete").unwrap();
        batch.trash("event_policy", &old_link).unwrap();
        batch.trash("event", &first).unwrap();
        let batch = batch.commit(None).unwrap().batch;
        link(&mut db, &second);

        let restored = restore(&mut db, &batch).unwrap();
        assert_eq!(restored.missing, [Missing::duplicate("event_policy")]);
        assert!(live(&db, "event", &first).is_ok());
        assert_eq!(live(&db, "event_policy", &old_link).unwrap()["is_primary"], 0);
        assert_eq!(restore(&mut db, &removed).unwrap().missing, [Missing::duplicate("customer")]);
        assert!(live(&db, "event_attendee", &old_seat).unwrap()["customer_id"].is_null());
    }

    #[test]
    fn a_task_that_was_added_again_stays_in_trash_and_says_why() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        let task = |db: &mut Connection| {
            add(
                db,
                "task",
                row! { "title" => "t", "due_date" => "2026-01-01", "customer_id" => customer,
                "source_kind" => "plan", "source_ref" => "p", "purpose" => "service" },
            )
        };
        let old = task(&mut db);
        let batch = trash(&mut db, "task", &old);
        let new = task(&mut db);
        assert_eq!(restore(&mut db, &batch).unwrap_err(), AppError::Duplicate { kind: "task" });
        trash(&mut db, "task", &new);
        restore(&mut db, &batch).unwrap();
    }

    #[test]
    fn a_merged_customer_restored_after_a_lock_takes_everything_back() {
        use crate::records::{consent, merge, policies, today};
        let mut db = memory();
        let save = |db: &mut Connection, name: &str| {
            customers::save(db, None, row! { "name" => name }, None, None).unwrap().id.unwrap()
        };
        let (keep, other) = (save(&mut db, "Ann"), save(&mut db, "Ann"));
        consent::save(&mut db, &other, row! { "do_not_contact" => 1 }, None).unwrap();
        let sold = policy(&mut db, &other);
        db.execute(
            "UPDATE policy SET status = 'active', ever_active = 1, effective_date = ?1",
            [today().to_string()],
        )
        .unwrap();
        customers::evaluate_all(&mut db).unwrap();
        let document = document(&mut db, "f1");
        let link = row! { "document_id" => document, "kind" => "customer", "record_id" => other };
        add(&mut db, "document_link", link);
        let version =
            |db: &Connection, id: &str| live(db, "customer", id).unwrap()["version"].as_i64().unwrap();
        let versions = merge::Versions { keep: version(&db, &keep), other: version(&db, &other) };
        let choices =
            [("permission".to_owned(), "keep".to_owned()), ("status".to_owned(), "other".to_owned())];
        let batch = merge::merge(&mut db, &keep, &other, &choices.into(), &versions, None).unwrap().batch;
        assert_eq!(live(&db, "customer", &keep).unwrap()["status"], "client");
        forget_images(&db).unwrap();
        restore(&mut db, &batch).unwrap();
        assert_eq!(policies::list(&db, Some(("customer_id", &other))).unwrap()[0]["id"], sold.as_str());
        let of = |sql: &str| count(&db, sql, [&other]).unwrap();
        assert_eq!(of("SELECT count(*) FROM consent_history WHERE customer_id = ?1"), 1);
        assert_eq!(of("SELECT count(*) FROM document_link WHERE record_id = ?1"), 1);
        let kept = live(&db, "customer", &keep).unwrap();
        assert_eq!((&kept["status"], &kept["had_in_force"]), (&"inactive".into(), &0.into()));
        assert_eq!(live(&db, "customer", &other).unwrap()["had_in_force"], 1);
    }

    #[test]
    fn list_names_the_main_record_and_hides_bare_parts() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        policy(&mut db, &customer);
        let batch = customers::delete(&mut db, &customer).unwrap().batch;
        let other = add(&mut db, "customer", row! { "name" => "Bea" });
        let interest =
            add(&mut db, "customer_interest", row! { "customer_id" => other, "plan_type_id" => "pt-drug" });
        trash(&mut db, "customer_interest", &interest);
        let items = list(&db, now() as i64).unwrap();
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!((item.id.as_str(), item.title.as_str(), item.kind), (batch.as_str(), "Ann", "customer"));
        assert_eq!((item.main, item.others, item.days_left), (1, 1, 30));
    }

    #[test]
    fn expired_trash_is_purged_and_newer_trash_stays() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Wilhelmina Quill" });
        let policy = policy(&mut db, &customer);
        // The policy went to Trash after the customer, so the customer must wait a round.
        let batch = Batch::begin(&mut db, "Delete Wilhelmina Quill").unwrap();
        batch.trash("customer", &customer).unwrap();
        batch.commit(None).unwrap();
        trash(&mut db, "policy", &policy);
        let document = document(&mut db, "f1");
        trash(&mut db, "document", &document);
        db.execute("INSERT INTO draft VALUES ('customer:' || ?1, 'Wilhelmina Quill', 0)", [&customer])
            .unwrap();
        db.execute(
            "INSERT INTO draft VALUES ('view:last', '/documents/new?id=' || ?1 || '&title=Wilhelmina Quill', 0)",
            [&customer],
        )
        .unwrap();
        for table in ["customer", "policy", "document"] {
            age(&db, table, 29);
        }
        assert!(purge_expired(&mut db, now() as i64).unwrap().is_empty());
        assert_eq!(list(&db, now() as i64).unwrap()[0].days_left, 1);
        age(&db, "customer", 31);
        age(&db, "policy", 30);
        age(&db, "document", 30);
        let task = add(&mut db, "task", row! { "title" => "keep", "due_date" => "2026-01-01" });
        trash(&mut db, "task", &task);
        assert_eq!(purge_expired(&mut db, now() as i64).unwrap(), ["f1"]);
        assert_eq!(list(&db, now() as i64).unwrap().len(), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM document_version", []).unwrap(), 0);
        for sql in [
            "SELECT count(*) FROM customer",
            "SELECT count(*) FROM draft",
            "SELECT count(*) FROM change WHERE label LIKE '%Quill%' OR before LIKE '%Quill%' OR after LIKE '%Quill%'",
        ] {
            assert_eq!(count(&db, sql, []).unwrap(), 0, "{sql}");
        }
    }

    #[test]
    fn purging_a_customer_removes_saved_views_that_name_them() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Wilhelmina Quill" });
        for (key, body) in [("views:customers", "[\"wilhelmina quill\"]"), ("views:tasks", "[\"open\"]")] {
            db.execute("INSERT INTO draft VALUES (?1, ?2, 0)", [key, body]).unwrap();
        }
        let batch = trash(&mut db, "customer", &customer);
        super::super::purge(&mut db, &batch).unwrap();
        let left: String = db.query_row("SELECT group_concat(key) FROM draft", [], |r| r.get(0)).unwrap();
        assert_eq!(left, "views:tasks");
    }

    #[test]
    fn purging_a_record_takes_it_out_of_pinned_and_recent() {
        let mut db = memory();
        let gone = add(&mut db, "customer", row! { "name" => "Wilhelmina Quill" });
        let kept = add(&mut db, "customer", row! { "name" => "Otto Bramble" });
        let visit =
            |id: &str, name: &str| format!(r#"{{"kind":"customer","id":"{id}","name":"{name}","at":1}}"#);
        let both = format!("[{},{}]", visit(&gone, "Wilhelmina Quill"), visit(&kept, "Otto Bramble"));
        db.execute("INSERT INTO draft VALUES ('recent:v1', ?1, 0)", [&both]).unwrap();
        db.execute(
            "INSERT INTO draft VALUES ('pins:v1', ?1, 0)",
            [format!("[{}]", visit(&gone, "Wilhelmina Quill"))],
        )
        .unwrap();
        let batch = trash(&mut db, "customer", &gone);
        age(&db, "customer", DAYS + 1);
        purge_expired(&mut db, now() as i64).unwrap();
        let recent: String =
            db.query_row("SELECT body FROM draft WHERE key = 'recent:v1'", [], |r| r.get(0)).unwrap();
        assert!(!recent.contains(&gone) && !recent.contains("Wilhelmina"), "{recent}");
        assert!(recent.contains(&kept), "{recent}");
        assert_eq!(count(&db, "SELECT count(*) FROM draft WHERE key = 'pins:v1'", []).unwrap(), 0);
        assert!(live(&db, "customer", &gone).is_err(), "{batch}");
    }

    #[test]
    fn purging_a_customer_drops_the_assistants_copies_that_hold_them() {
        let mut db = memory();
        let gone = add(&mut db, "customer", row! { "name" => "Synthetic Gone", "county_fips" => "39049" });
        add(&mut db, "customer", row! { "name" => "Synthetic Kept", "county_fips" => "39061" });
        crate::ai::agg::keep_copies(&db, crate::records::parse_date("2026-11-30").unwrap()).unwrap();
        crate::records::assistant::keep_snapshot(&db, "2026-11-23", "week", "", "{\"customer\":[]}").unwrap();
        let copies = |db: &Connection| count(db, "SELECT count(*) FROM ai_snapshot", []).unwrap();
        assert_eq!(copies(&db), 3);
        trash(&mut db, "customer", &gone);
        assert_eq!(copies(&db), 3, "Trash can still be undone");
        age(&db, "customer", DAYS + 1);
        purge_expired(&mut db, now() as i64).unwrap();
        let left: Vec<String> = db
            .prepare("SELECT cut || ':' || cut_kind FROM ai_snapshot ORDER BY 1")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        // The day copy holds the book's projections too, so it goes with the Monday one.
        assert_eq!(left, ["2026-11-23:week"], "only copies without them are left");
    }

    #[test]
    fn with_the_assistant_and_insights_off_an_unlock_keeps_no_copies() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create("orchard teacup sunday").unwrap();
        let copies = |vault: &mut Vault| {
            let (db, _, _) = vault.workspace().unwrap();
            count(db, "SELECT count(*) FROM ai_snapshot", []).unwrap()
        };
        vault.clean_up();
        assert_eq!(copies(&mut vault), 2, "insights are on by default, so the week has copies");
        let (db, _, _) = vault.workspace().unwrap();
        crate::ai::insights::set_on(db, false).unwrap();
        vault.clean_up();
        assert_eq!(copies(&mut vault), 0);
    }

    #[test]
    fn file_cleanup_resumes_once_replaced_records_are_gone() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create("orchard teacup sunday").unwrap();
        let folder = dir.path().join("vault");
        let (hold, kept) =
            (folder.join(crate::vault::store::HOLD), folder.join(format!("records.replaced-{}.db", now())));
        fs::write(&hold, b"").unwrap();
        fs::write(&kept, b"kept").unwrap();
        vault.clean_up();
        assert!(hold.exists(), "replaced records are still kept");
        fs::remove_file(&kept).unwrap();
        vault.clean_up();
        assert!(!hold.exists());
    }

    #[test]
    fn something_in_use_is_not_purged() {
        let mut db = memory();
        let customer = add(&mut db, "customer", row! { "name" => "Ann" });
        policy(&mut db, &customer);
        trash(&mut db, "customer", &customer);
        age(&db, "customer", 40);
        assert!(purge_expired(&mut db, now() as i64).unwrap().is_empty());
        assert!(image(&db, "customer", &customer).is_ok());
    }

    #[test]
    fn early_purge_needs_the_passphrase_and_removes_files() {
        const FILE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create("orchard teacup sunday").unwrap();
        let files = dir.path().join("vault/files");
        fs::create_dir(&files).unwrap();
        fs::write(files.join(FILE), b"cipher").unwrap();
        let db = vault.require_open_mut().unwrap();
        let document = document(db, FILE);
        let batch = trash(db, "document", &document);
        assert!(matches!(
            vault.purge(vec![batch.clone()], "marble lantern tuesday"),
            Err(AppError::WrongPassphrase { .. })
        ));
        assert!(files.join(FILE).exists());
        assert_eq!(vault.purge(vec![batch.clone()], "orchard teacup sunday"), Ok(0));
        assert!(!files.join(FILE).exists());
        assert_eq!(fs::metadata(dir.path().join("vault/records.db-wal")).unwrap().len(), 0);
        vault.lock();
        assert_eq!(vault.purge(vec![batch], "orchard teacup sunday"), Err(AppError::Locked));
    }

    #[test]
    fn unlock_purges_expired_trash() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create("orchard teacup sunday").unwrap();
        let db = vault.require_open_mut().unwrap();
        let customer = add(db, "customer", row! { "name" => "Ann" });
        trash(db, "customer", &customer);
        age(db, "customer", 31);
        vault.lock();
        vault.unlock_passphrase("orchard teacup sunday").unwrap();
        assert_eq!(image(vault.require_open().unwrap(), "customer", &customer), Err(AppError::NotFound));
    }

    #[test]
    fn bulk_undo_returns_all_20_tasks_and_history_keeps_names_only() {
        let mut db = memory();
        let ids: Vec<String> = (0..20)
            .map(|n| add(&mut db, "task", row! { "title" => format!("t{n}"), "due_date" => "2026-01-01" }))
            .collect();
        let batch = Batch::begin(&mut db, "Complete tasks").unwrap();
        for id in &ids {
            batch.update("task", id, &row! { "state" => "completed" }, None).unwrap();
        }
        let batch = batch.commit(None).unwrap().batch;
        undo(&mut db, &batch).unwrap();
        assert!(ids.iter().all(|id| live(&db, "task", id).unwrap()["state"] == "open"));
        let fields: String = db
            .query_row("SELECT fields FROM change WHERE batch = ?1 LIMIT 1", [&batch], |r| r.get(0))
            .unwrap();
        assert_eq!(fields, r#"["state"]"#);
    }
}
