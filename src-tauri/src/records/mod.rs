//! Rules shared by every record: change images, undo, Trash, history and validation.

pub mod activities;
pub mod activity_types;
pub mod ai_index;
pub mod ai_mcp;
pub mod ai_sent;
pub mod allowance;
// The assistant uses it, and it is off in builds without the assistant's tools.
#[cfg_attr(not(test), allow(dead_code))]
pub mod assistant;
// The canary vault for the assistant's sweep.
#[cfg(test)]
pub mod canary;
pub mod cms;
pub mod commands;
pub mod consent;
pub mod counties;
pub mod csv;
pub mod customers;
pub mod documents;
pub mod events;
#[cfg(any(test, target_os = "ios"))]
pub mod handoff;
pub mod linking;
pub mod market;
pub mod matching;
pub mod merge;
pub mod money;
pub mod plan_types;
pub mod plans;
pub mod policies;
pub mod protected;
pub mod render_draft;
pub mod render_show;
pub mod render_token;
pub mod reports;
pub mod settings;
pub mod tasks;
pub mod timeline;
pub mod today;
pub mod trash;
pub mod visits;

use chrono::NaiveDate;
use rusqlite::{Connection, Transaction, types::Value as Sql};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{
    error::{AppError, Reason, Result, invalid},
    vault::attempts::now,
};

pub type Row = Map<String, Value>;

/// Tables that hold undoable records, parents before children.
pub const TABLES: &[&str] = &[
    "plan_type",
    "activity_type",
    "customer",
    "customer_interest",
    "status_history",
    "consent_history",
    "appointment_proof",
    "plan",
    "policy",
    "policy_residual",
    "policy_history",
    "event",
    "event_attendee",
    "event_policy",
    "event_outcome",
    "activity",
    "task",
    "folder",
    "document",
    "document_link",
    "ai_conversation",
    "ai_message",
    "ai_handle",
    "ai_chart",
    "ai_release",
    "ai_insight",
    "ai_digest",
    "ai_tpmo_count",
    "ai_plan",
    "ai_comparison",
];

/// What a change returns, so the interface can offer undo.
#[derive(Serialize, Debug)]
pub struct Receipt {
    pub batch: String,
    /// The main record, when there is one.
    pub id: Option<String>,
}

/// One user action. All its changes are saved, undone and restored together.
pub struct Batch<'a> {
    pub tx: Transaction<'a>,
    pub id: String,
    label: String,
    now: i64,
}

impl<'a> Batch<'a> {
    /// `label` names the action for undo and Trash, such as "Delete customer".
    pub fn begin(db: &'a mut Connection, label: &str) -> Result<Self> {
        let tx = db.transaction()?;
        let id = uuid::Uuid::new_v4().to_string();
        crate::sync::begin_batch(&tx, &id, label)?;
        Ok(Self { tx, id, label: label.to_owned(), now: now() as i64 })
    }

    /// The batch of records fetched from another device. It keeps the sender's batch id and label, so Trash
    /// here restores by the same `deleted_batch`. Records sent before batches were stamped have neither,
    /// and get an id of their own for the receipts.
    pub fn begin_remote(db: &'a mut Connection, id: Option<&str>, label: Option<&str>) -> Result<Self> {
        let tx = db.transaction()?;
        crate::sync::begin_remote_batch(&tx, id, label)?;
        let id = id.map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_owned);
        Ok(Self { tx, id, label: label.unwrap_or_default().to_owned(), now: now() as i64 })
    }

    /// Seconds since 1970 when the batch began, as every row it writes records.
    pub fn now(&self) -> i64 {
        self.now
    }

    pub fn create(&self, table: &str, mut row: Row) -> Result<String> {
        let id = match row.get("id").and_then(Value::as_str) {
            Some(id) => id.to_owned(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        if table == "customer" {
            customers::settle_names(&mut row, None)?;
        }
        row.insert("id".into(), id.clone().into());
        row.insert("version".into(), 1.into());
        row.insert("created_at".into(), self.now.into());
        row.insert("updated_at".into(), self.now.into());
        insert(&self.tx, table, &row)?;
        self.log(table, &id, "create", None)?;
        Ok(id)
    }

    /// Changes only the given columns. A null clears one. `expected` is the version the user saw.
    /// Returns false when nothing differs.
    pub fn update(&self, table: &str, id: &str, patch: &Row, expected: Option<i64>) -> Result<bool> {
        let before = image(&self.tx, table, id)?;
        if !before["deleted_at"].is_null() {
            return Err(AppError::NotFound);
        }
        if expected.is_some_and(|v| before["version"] != v) {
            return Err(AppError::Conflict);
        }
        let mut patch = std::borrow::Cow::Borrowed(patch);
        if table == "customer" && customers::NAMES.iter().any(|f| patch.contains_key(*f)) {
            customers::settle_names(patch.to_mut(), Some(&before))?;
        }
        let mut changed: Row = patch
            .iter()
            .filter(|(k, v)| before.get(*k) != Some(v))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if changed.is_empty() {
            return Ok(false);
        }
        self.stamp(&mut changed, &before);
        assign(&self.tx, table, id, &changed)?;
        self.log(table, id, "update", Some(before))?;
        Ok(true)
    }

    pub fn trash(&self, table: &str, id: &str) -> Result<()> {
        let before = image(&self.tx, table, id)?;
        if !before["deleted_at"].is_null() {
            return Ok(());
        }
        let mut patch = Row::new();
        patch.insert("deleted_at".into(), self.now.into());
        patch.insert("deleted_batch".into(), self.id.clone().into());
        self.stamp(&mut patch, &before);
        assign(&self.tx, table, id, &patch)?;
        self.log(table, id, "trash", Some(before))
    }

    /// Trashes every live row whose `column` equals `value`.
    pub fn trash_where(&self, table: &str, column: &str, value: &str) -> Result<usize> {
        let ids = ids(&self.tx, table, column, value)?;
        for id in &ids {
            self.trash(table, id)?;
        }
        Ok(ids.len())
    }

    pub fn commit(self, id: Option<String>) -> Result<Receipt> {
        let batch = self.id.clone();
        crate::sync::end_batch(&self.tx)?;
        self.tx.commit()?;
        Ok(Receipt { batch, id })
    }

    fn stamp(&self, patch: &mut Row, before: &Row) {
        patch.insert("version".into(), (before["version"].as_i64().unwrap_or(0) + 1).into());
        patch.insert("updated_at".into(), self.now.into());
    }

    fn log(&self, table: &str, id: &str, action: &str, before: Option<Row>) -> Result<()> {
        log(&self.tx, (&self.id, &self.label, self.now), table, id, action, before)
    }
}

/// Writes the `change` row of one record: batch id, label and time, with the images for undo.
fn log(
    tx: &Connection,
    (batch, label, at): (&str, &str, i64),
    table: &str,
    id: &str,
    action: &str,
    before: Option<Row>,
) -> Result<()> {
    let after = image(tx, table, id)?;
    let fields: Vec<&String> = after
        .iter()
        .filter(|(k, v)| !is_system(k) && before.as_ref().is_none_or(|b| b.get(*k) != Some(v)))
        .map(|(k, _)| k)
        .collect();
    let json = |row: &Row| serde_json::to_string(row).map_err(|_| AppError::Storage);
    tx.prepare_cached(
        "INSERT INTO change (batch, at, label, tbl, row_id, action, fields, before, after)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(rusqlite::params![
        batch,
        at,
        label,
        table,
        id,
        action,
        serde_json::to_string(&fields).map_err(|_| AppError::Storage)?,
        before.as_ref().map(json).transpose()?,
        json(&after)?,
    ])?;
    Ok(())
}

/// Writes the `change` row of a row that a restore kept over a newer copy from another device (ticket 12).
/// `before` holds that newer copy, so undo of the restore batch puts it back.
pub(crate) fn log_restored(
    tx: &Connection,
    batch: (&str, &str, i64),
    table: &str,
    id: &str,
    before: Row,
) -> Result<()> {
    log(tx, batch, table, id, "update", Some(before))
}

/// Puts a live row into the Trash batch of another record, with `deleted_at` as that record has it.
/// Sync does this with a child that a merge left live under a trashed owner (spec, "Trash and purge"):
/// the child joins the owner's batch, so restoring the batch brings both back, and undo of the batch on
/// the device that made it takes the child back too. Returns false when the row is already in Trash.
pub fn trash_into(
    tx: &Connection,
    table: &str,
    id: &str,
    batch: &str,
    deleted_at: i64,
    label: &str,
) -> Result<bool> {
    let before = image(tx, table, id)?;
    if !before["deleted_at"].is_null() {
        return Ok(false);
    }
    let at = now() as i64;
    let mut patch = Row::new();
    patch.insert("deleted_at".into(), deleted_at.into());
    patch.insert("deleted_batch".into(), batch.into());
    patch.insert("version".into(), (before["version"].as_i64().unwrap_or(0) + 1).into());
    patch.insert("updated_at".into(), at.into());
    assign(tx, table, id, &patch)?;
    log(tx, (batch, label, at), table, id, "trash", Some(before))?;
    Ok(true)
}

/// Puts every record in a batch back as it was. Refuses if any of them changed later.
pub fn undo(db: &mut Connection, batch: &str) -> Result<()> {
    let undoing = Batch::begin(db, "Undo")?;
    let tx = &undoing.tx;
    let mut customers = std::collections::BTreeSet::new();
    let changes: Vec<(String, String, Option<String>, Option<String>)> = {
        let mut query = tx.prepare(
            "SELECT tbl, row_id, before, after FROM change
             WHERE batch = ?1 AND undone = 0 ORDER BY id DESC",
        )?;
        query
            .query_map([batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    if changes.is_empty() {
        return Err(AppError::NotFound);
    }
    let at = now() as i64;
    for (table, id, before, after) in changes {
        let Some(after) = after else { return Err(AppError::NotFound) };
        let current = image(tx, &table, &id)?;
        let before = before.as_deref().map(parse).transpose()?;
        if !unchanged(&table, &current, &parse(&after)?, before.as_ref()) {
            return Err(AppError::Conflict);
        }
        let mut target = match before {
            Some(before) => before,
            None => {
                // Children from this batch were undone already, so any that is left came later.
                if trash::has_children(tx, &table, &id)? {
                    return Err(AppError::Conflict);
                }
                // Undoing a create. Keep the row in Trash, because other rows may point at it.
                let mut row = current.clone();
                row.insert("deleted_at".into(), at.into());
                row.insert("deleted_batch".into(), format!("undo:{batch}").into());
                row
            }
        };
        target.insert("version".into(), (current["version"].as_i64().unwrap_or(0) + 1).into());
        target.insert("updated_at".into(), at.into());
        target.remove("id");
        assign(tx, &table, &id, &target)?;
        match table.as_str() {
            "customer" => drop(customers.insert(id)),
            "policy" => customers.extend(
                [&current, &target].iter().filter_map(|r| r["customer_id"].as_str().map(str::to_owned)),
            ),
            _ => {}
        }
    }
    // A folder put back under its old parent can close a loop when that parent has since moved below it.
    if folder_cycle(tx)? {
        return Err(AppError::Conflict);
    }
    tx.execute("UPDATE change SET undone = 1 WHERE batch = ?1", [batch])?;
    if !customers.is_empty() {
        policies::end_passed_in(&undoing, today())?;
    }
    for customer in customers {
        customers::evaluate_after_undo(&undoing, &customer)?;
    }
    undoing.commit(None)?;
    Ok(())
}

/// Whether a folder is its own ancestor. Folders in Trash count: a restore puts them back as they are.
fn folder_cycle(db: &Connection) -> Result<bool> {
    let parents: std::collections::BTreeMap<String, String> = db
        .prepare_cached("SELECT id, parent_id FROM folder WHERE parent_id IS NOT NULL")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for start in parents.keys() {
        let mut at = parents.get(start);
        for _ in 0..parents.len() {
            match at {
                Some(folder) if folder == start => return Ok(true),
                Some(folder) => at = parents.get(folder),
                None => break,
            }
        }
    }
    Ok(false)
}

/// True when undoing overwrites nothing that came later. The automatic rule may have put a customer's
/// columns back already.
fn unchanged(table: &str, current: &Row, after: &Row, before: Option<&Row>) -> bool {
    const AUTOMATIC: [&str; 3] = ["status", "had_in_force", "was_client"];
    current.iter().all(|(k, v)| {
        matches!(k.as_str(), "version" | "updated_at")
            || after.get(k) == Some(v)
            || (table == "customer"
                && AUTOMATIC.contains(&k.as_str())
                && before.is_some_and(|b| b.get(k) == Some(v)))
    })
}

/// Undo lasts until the app locks, so old images go away when it opens.
pub fn forget_images(db: &Connection) -> Result<()> {
    // A deletion can also clear links on records that stay. Restoring it needs those images. A restore that
    // is still taking in iCloud's copy keeps its images too, so it undoes as one batch once it is done.
    db.execute(
        &format!(
            "UPDATE change SET before = NULL, after = NULL WHERE after IS NOT NULL
             AND NOT (action = 'update' AND batch IN ({}))
             AND batch NOT IN (SELECT batch FROM sync_restore WHERE done = 0)",
            trash::BATCHES.as_str()
        ),
        [],
    )?;
    Ok(())
}

/// Also returns what could not come back because something took its place.
pub fn restore(db: &mut Connection, batch: &str) -> Result<(Receipt, Vec<trash::Missing>)> {
    let restored = Batch::begin(db, "Restore from Trash")?;
    trash::check_parents(&restored.tx, batch)?;
    let mut dated = false;
    let mut count = 0;
    let mut taken = vec![];
    let mut kept_out = None;
    for table in TABLES {
        for id in ids_any(&restored.tx, table, "deleted_batch", batch)? {
            let before = image(&restored.tx, table, &id)?;
            let mut patch = Row::new();
            patch.insert("deleted_at".into(), Value::Null);
            patch.insert("deleted_batch".into(), Value::Null);
            match trash::collision(&restored.tx, table, &before)? {
                None => {}
                Some(trash::Collision::Stays(kind)) => {
                    taken.push(trash::Missing::duplicate(kind));
                    kept_out = Some(kind);
                    continue;
                }
                Some(trash::Collision::Without(column, value, kind)) => {
                    taken.push(trash::Missing::duplicate(kind));
                    patch.insert(column.into(), value);
                }
            }
            restored.stamp(&mut patch, &before);
            assign(&restored.tx, table, &id, &patch)?;
            dated |= matches!(*table, "policy" | "customer");
            restored.log(table, &id, "restore", Some(before))?;
            count += 1;
        }
    }
    if count == 0 {
        return Err(kept_out.map_or(AppError::NotFound, |kind| AppError::Duplicate { kind }));
    }
    trash::relink(&restored, batch)?;
    // A day may have passed in Trash, so apply what the dates mean now. Undo takes it all back together.
    if dated {
        policies::end_passed_in(&restored, today())?;
        customers::evaluate_all_in(&restored)?;
    }
    Ok((restored.commit(None)?, taken))
}

/// Removes trashed rows for good and returns the encrypted files that nothing uses any more, as the expiry
/// purge does. Call `Store::finish_purges` next to remove those files. An unlock does it too.
#[cfg(test)]
pub fn purge(db: &mut Connection, batch: &str) -> Result<Vec<String>> {
    purge_as(db, batch, false)
}

/// Removes trashed rows for good, saying whether the passphrase purge asked for it. With sync on, each removed row leaves a
/// tombstone that says so, because a passphrase purge wins over a restore on another device and an
/// expiry purge doesn't (spec, "Trash and purge").
pub fn purge_as(db: &mut Connection, batch: &str, passphrase: bool) -> Result<Vec<String>> {
    let tx = db.transaction()?;
    let syncing = crate::sync::enabled(&tx)?;
    let files = {
        let mut query = tx.prepare(
            "SELECT v.file FROM document_version v JOIN document d ON d.id = v.document_id
             WHERE d.deleted_batch = ?1",
        )?;
        query.query_map([batch], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?
    };
    for file in &files {
        crate::vault::store::note_purge(&tx, file)?;
    }
    // Something else in Trash may still name a folder that goes now.
    for (table, column) in [("document", "folder_id"), ("folder", "parent_id")] {
        tx.execute(
            &format!(
                "UPDATE {table} SET {column} = NULL WHERE {column} IN (SELECT id FROM folder WHERE deleted_batch = ?1)"
            ),
            [batch],
        )?;
    }
    for table in TABLES.iter().rev() {
        let rows = ids_any(&tx, table, "deleted_batch", batch)?;
        for id in rows {
            trash::forget_row(&tx, table, &id, batch)?;
            tx.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [&id])
                .map_err(|_| AppError::InUse { count: 1 })?;
            if syncing {
                crate::sync::note_tombstone(&tx, table, &id, passphrase)?;
            }
        }
    }
    tx.execute(
        "UPDATE change SET before = NULL, after = NULL, label = ?2 WHERE batch = ?1",
        [batch, trash::PURGED],
    )?;
    tx.commit()?;
    Ok(files)
}

/// Nura's namespace for ids that every device works out the same way.
const AUTOMATIC: uuid::Uuid = uuid::Uuid::from_u128(0x3c1d_9a4e_5b7f_4e02_8d61_f0a2_c47e_9b15);

/// The id of a row an automatic rule writes. Every device that sees the same event writes the same id,
/// so a synced history has one row for it (spec, "Derived columns and automatic rules").
pub fn automatic_id(parts: &[&str]) -> String {
    uuid::Uuid::new_v5(&AUTOMATIC, parts.join("\u{1f}").as_bytes()).to_string()
}

/// Writes the row of an automatic rule under its `automatic_id`. A row that exists already stays as it is,
/// because this device or another one wrote it for the same event. One in Trash, such as after an undo,
/// comes back with the new values, so the event shows again when it happens again.
pub fn create_automatic(batch: &Batch, table: &str, row: Row) -> Result<()> {
    let id = row.get("id").and_then(Value::as_str).ok_or(AppError::Storage)?;
    let found = rows(&batch.tx, &format!("SELECT deleted_at FROM {} WHERE id = ?1", known(table)?), [id])?;
    match found.first() {
        None => batch.create(table, row).map(drop),
        Some(existing) if existing["deleted_at"].is_null() => Ok(()),
        Some(_) => {
            let id = id.to_owned();
            let before = image(&batch.tx, table, &id)?;
            let mut patch = row;
            patch.remove("id");
            patch.insert("deleted_at".into(), Value::Null);
            patch.insert("deleted_batch".into(), Value::Null);
            batch.stamp(&mut patch, &before);
            assign(&batch.tx, table, &id, &patch)?;
            batch.log(table, &id, "restore", Some(before))
        }
    }
}

pub fn image(db: &Connection, table: &str, id: &str) -> Result<Row> {
    let mut query = db.prepare_cached(&format!("SELECT * FROM {} WHERE id = ?1", known(table)?))?;
    let names: Vec<String> = query.column_names().map(str::to_owned).collect();
    let mut rows = query.query([id])?;
    let row = rows.next()?.ok_or(AppError::NotFound)?;
    let mut out = Row::new();
    for (index, name) in names.into_iter().enumerate() {
        // Health information stays out of history, undo and everything that shows a whole record.
        if table == "policy" && allowance::COLUMNS.contains(&name.as_str()) {
            continue;
        }
        out.insert(name, to_json(row.get(index)?)?);
    }
    Ok(out)
}

/// A live row, or `NotFound` when it is missing or in Trash.
pub fn live(db: &Connection, table: &str, id: &str) -> Result<Row> {
    let row = image(db, table, id)?;
    if row["deleted_at"].is_null() { Ok(row) } else { Err(AppError::NotFound) }
}

/// Runs a query and returns each row as JSON.
pub fn rows(db: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Row>> {
    let mut query = db.prepare_cached(sql)?;
    let names: Vec<String> = query.column_names().map(str::to_owned).collect();
    let mut found = query.query(params)?;
    let mut out = vec![];
    while let Some(row) = found.next()? {
        let mut map = Row::new();
        for (index, name) in names.iter().enumerate() {
            map.insert(name.clone(), to_json(row.get(index)?)?);
        }
        out.push(map);
    }
    Ok(out)
}

pub fn ids(db: &Connection, table: &str, column: &str, value: &str) -> Result<Vec<String>> {
    let sql =
        format!("SELECT id FROM {} WHERE {} = ?1 AND deleted_at IS NULL", known(table)?, plain(column)?);
    Ok(db.prepare(&sql)?.query_map([value], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn ids_any(db: &Connection, table: &str, column: &str, value: &str) -> Result<Vec<String>> {
    let sql = format!("SELECT id FROM {} WHERE {} = ?1", known(table)?, plain(column)?);
    Ok(db.prepare(&sql)?.query_map([value], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

pub fn count(db: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<u64> {
    Ok(db.query_row(sql, params, |r| r.get::<_, i64>(0))? as u64)
}

fn insert(db: &Connection, table: &str, row: &Row) -> Result<()> {
    let columns = row.keys().map(|k| plain(k)).collect::<Result<Vec<_>>>()?.join(", ");
    let marks = vec!["?"; row.len()].join(", ");
    let sql = format!("INSERT INTO {} ({columns}) VALUES ({marks})", known(table)?);
    db.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(row.values().map(to_sql)))?;
    Ok(())
}

fn assign(db: &Connection, table: &str, id: &str, patch: &Row) -> Result<()> {
    let sets = patch.keys().map(|k| Ok(format!("{} = ?", plain(k)?))).collect::<Result<Vec<_>>>()?.join(", ");
    let sql = format!("UPDATE {} SET {sets} WHERE id = ?", known(table)?);
    let values = patch.values().map(to_sql).chain([Sql::Text(id.to_owned())]);
    db.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(values))?;
    Ok(())
}

fn known(table: &str) -> Result<&str> {
    if TABLES.contains(&table) { Ok(table) } else { Err(AppError::Storage) }
}

/// Column names come from our own code. This is a second guard against injection.
fn plain(column: &str) -> Result<&str> {
    if !column.is_empty() && column.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
    {
        Ok(column)
    } else {
        Err(AppError::Storage)
    }
}

pub(crate) fn to_json(value: Sql) -> Result<Value> {
    Ok(match value {
        Sql::Null => Value::Null,
        Sql::Integer(n) => n.into(),
        Sql::Real(n) => n.into(),
        Sql::Text(text) => text.into(),
        Sql::Blob(_) => return Err(AppError::Storage),
    })
}

pub(crate) fn to_sql(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => n.as_i64().map_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0)), Sql::Integer),
        Value::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

fn parse(json: &str) -> Result<Row> {
    serde_json::from_str(json).map_err(|_| AppError::Storage)
}

fn is_system(column: &str) -> bool {
    matches!(column, "id" | "version" | "created_at" | "updated_at" | "deleted_at" | "deleted_batch")
}

/// Equal apart from the bookkeeping that undo itself changes.
#[cfg(test)]
fn same(a: &Row, b: &Row) -> bool {
    a.iter().all(|(k, v)| matches!(k.as_str(), "version" | "updated_at") || b.get(k) == Some(v))
}

// Validation. Every rule names its field, and an empty string means "not set".

/// Checks one text column of a patch, trims it and turns an empty value into null.
pub fn text(patch: &mut Row, field: &'static str, max: usize, required: bool) -> Result<()> {
    let Some(value) = patch.get_mut(field) else { return Ok(()) };
    let trimmed = match value {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_owned(),
        _ => return invalid(field, Reason::Format),
    };
    if trimmed.chars().count() > max {
        return invalid(field, Reason::TooLong);
    }
    if trimmed.is_empty() && required {
        return invalid(field, Reason::Required);
    }
    *value = if trimmed.is_empty() { Value::Null } else { trimmed.into() };
    Ok(())
}

pub fn date(patch: &mut Row, field: &'static str) -> Result<()> {
    text(patch, field, 10, false)?;
    match patch.get(field) {
        Some(Value::String(s)) if parse_date(s).is_none() => invalid(field, Reason::Format),
        _ => Ok(()),
    }
}

pub fn time(patch: &mut Row, field: &'static str) -> Result<()> {
    text(patch, field, 5, false)?;
    match patch.get(field) {
        Some(Value::String(s)) if s.len() != 5 || chrono::NaiveTime::parse_from_str(s, "%H:%M").is_err() => {
            invalid(field, Reason::Format)
        }
        _ => Ok(()),
    }
}

/// Integer cents, or null for unknown. Never a fraction.
pub fn money(patch: &Row, field: &'static str) -> Result<()> {
    match patch.get(field) {
        None | Some(Value::Null) => Ok(()),
        Some(value) => match value.as_i64() {
            Some(n) if n < 0 => invalid(field, Reason::Negative),
            Some(_) => Ok(()),
            None => invalid(field, Reason::Format),
        },
    }
}

pub fn one_of(patch: &Row, field: &'static str, allowed: &[&str]) -> Result<()> {
    match patch.get(field) {
        None => Ok(()),
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => Ok(()),
        Some(_) => invalid(field, Reason::NotAllowed),
    }
}

/// Refuses any column the caller may not set.
pub fn only(patch: &Row, allowed: &[&str]) -> Result<()> {
    if patch.keys().all(|k| allowed.contains(&k.as_str())) {
        Ok(())
    } else {
        invalid("record", Reason::NotAllowed)
    }
}

pub fn parse_date(text: &str) -> Option<NaiveDate> {
    // chrono also accepts "2026-1-1", padding and signs. Dates are compared as text, so only one form may pass.
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok().filter(|day| day.to_string() == text)
}

/// The user's local calendar date.
pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// Makes a `LIKE` pattern that treats the user's text literally. Use with `ESCAPE '\'`.
pub fn like(text: &str) -> String {
    let escaped = text.trim().replace('\\', r"\\").replace('%', r"\%").replace('_', r"\_");
    format!("%{escaped}%")
}

/// Builds a row from literals: `row! { "name" => "A", "active" => true }`.
#[macro_export]
macro_rules! row {
    ($($key:expr => $value:expr),* $(,)?) => {{
        let mut map = $crate::records::Row::new();
        $(map.insert($key.into(), serde_json::json!($value));)*
        map
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::db::memory;

    fn customer(db: &mut Connection, name: &str) -> (String, String) {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create("customer", row! { "name" => name }).unwrap();
        (id.clone(), batch.commit(Some(id)).unwrap().batch)
    }

    #[test]
    fn update_touches_only_changed_fields_and_detects_conflict() {
        let mut db = memory();
        let (id, _) = customer(&mut db, "Ann");
        let batch = Batch::begin(&mut db, "Edit").unwrap();
        assert!(batch.update("customer", &id, &row! { "phone" => "1" }, Some(1)).unwrap());
        assert!(!batch.update("customer", &id, &row! { "phone" => "1" }, Some(2)).unwrap());
        assert_eq!(batch.update("customer", &id, &row! { "phone" => "2" }, Some(1)), Err(AppError::Conflict));
        batch.commit(None).unwrap();
        let row = live(&db, "customer", &id).unwrap();
        assert_eq!((row["name"].as_str(), row["phone"].as_str()), (Some("Ann"), Some("1")));
    }

    #[test]
    fn undo_restores_batches_in_turn_and_refuses_after_a_later_change() {
        let mut db = memory();
        let (id, created) = customer(&mut db, "Ann");
        let mut edit = |name: &str| {
            let batch = Batch::begin(&mut db, "Edit").unwrap();
            batch.update("customer", &id, &row! { "name" => name }, None).unwrap();
            batch.commit(None).unwrap().batch
        };
        let (first, second) = (edit("Bea"), edit("Cy"));
        assert_eq!(undo(&mut db, &first), Err(AppError::Conflict));
        undo(&mut db, &second).unwrap();
        undo(&mut db, &first).unwrap();
        assert_eq!(live(&db, "customer", &id).unwrap()["name"], "Ann");
        undo(&mut db, &created).unwrap();
        assert_eq!(live(&db, "customer", &id), Err(AppError::NotFound));
        assert_eq!(undo(&mut db, &created), Err(AppError::NotFound));
    }

    #[test]
    fn trash_restore_and_purge_move_a_whole_batch() {
        let mut db = memory();
        let (id, _) = customer(&mut db, "Ann");
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        let task = batch
            .create("task", row! { "title" => "t", "due_date" => "2026-01-01", "customer_id" => id })
            .unwrap();
        batch.commit(None).unwrap();
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        assert_eq!(batch.trash_where("task", "customer_id", &id).unwrap(), 1);
        batch.trash("customer", &id).unwrap();
        let trashed = batch.commit(None).unwrap().batch;
        assert!(live(&db, "task", &task).is_err());
        restore(&mut db, &trashed).unwrap();
        assert!(live(&db, "task", &task).is_ok() && live(&db, "customer", &id).is_ok());
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &id).unwrap();
        let trashed = batch.commit(None).unwrap().batch;
        purge(&mut db, &trashed).unwrap();
        assert_eq!(image(&db, "customer", &id), Err(AppError::NotFound));
        assert!(live(&db, "task", &task).unwrap()["customer_id"].is_null());
    }

    /// Folder B is moved out of A, then A into B. Undoing the first move would put B back inside A, which
    /// is inside B. Found by the sync convergence suite (ticket 08), where the next folder move then hung.
    #[test]
    fn undoing_a_folder_move_that_would_close_a_loop_is_refused() {
        let mut db = memory();
        let a = documents::save_folder(&mut db, None, row! { "name" => "A" }, None).unwrap().id.unwrap();
        let b = documents::save_folder(&mut db, None, row! { "name" => "B", "parent_id" => a.clone() }, None)
            .unwrap()
            .id
            .unwrap();
        let out =
            documents::save_folder(&mut db, Some(b.clone()), row! { "parent_id" => None::<String> }, None)
                .unwrap()
                .batch;
        documents::save_folder(&mut db, Some(a.clone()), row! { "parent_id" => b.clone() }, None).unwrap();
        assert_eq!(undo(&mut db, &out), Err(AppError::Conflict));
        assert!(live(&db, "folder", &b).unwrap()["parent_id"].is_null());
        assert!(!folder_cycle(&db).unwrap());
    }

    #[test]
    fn undoing_a_create_is_refused_while_later_records_depend_on_it() {
        let mut db = memory();
        let mut make = |table: &str, row: Row| {
            let batch = Batch::begin(&mut db, "Add").unwrap();
            let id = batch.create(table, row).unwrap();
            (id, batch.commit(None).unwrap().batch)
        };
        let (customer, made) = make("customer", row! { "name" => "Ann" });
        let (event, held) =
            make("event", row! { "name" => "E", "kind" => "seminar", "date" => "2026-01-01" });
        let (document, added) = make("document", row! { "name" => "d" });
        let children = [
            make(
                "policy",
                row! { "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C" },
            ),
            make(
                "document_link",
                row! { "document_id" => document, "kind" => "customer", "record_id" => customer },
            ),
            make("event_attendee", row! { "event_id" => event, "name" => "Walk-in" }),
        ];
        for batch in [&made, &held, &added] {
            assert_eq!(undo(&mut db, batch), Err(AppError::Conflict));
        }
        for (_, batch) in &children {
            undo(&mut db, batch).unwrap();
        }
        for batch in [&made, &held, &added] {
            undo(&mut db, batch).unwrap();
        }
    }

    #[test]
    fn a_batch_that_creates_a_parent_and_its_children_can_be_undone() {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let customer = batch.create("customer", row! { "name" => "Ann" }).unwrap();
        batch
            .create("task", row! { "title" => "t", "due_date" => "2026-01-01", "customer_id" => customer })
            .unwrap();
        let batch = batch.commit(None).unwrap().batch;
        undo(&mut db, &batch).unwrap();
        assert!(live(&db, "customer", &customer).is_err());
    }

    #[test]
    fn a_failed_batch_changes_nothing() {
        let mut db = memory();
        {
            let batch = Batch::begin(&mut db, "Add").unwrap();
            batch.create("customer", row! { "name" => "Ann" }).unwrap();
            assert!(batch.create("customer", row! { "name" => "B", "status" => "bogus" }).is_err());
        }
        assert_eq!(count(&db, "SELECT count(*) FROM customer", []).unwrap(), 0);
        assert_eq!(count(&db, "SELECT count(*) FROM change", []).unwrap(), 0);
    }

    #[test]
    fn validation_clears_trims_and_refuses() {
        let mut patch = row! { "name" => "  Ann ", "phone" => " ", "d" => "2026-02-30" };
        text(&mut patch, "name", 100, true).unwrap();
        text(&mut patch, "phone", 100, false).unwrap();
        assert_eq!((patch["name"].as_str(), patch["phone"].is_null()), (Some("Ann"), true));
        assert_eq!(date(&mut patch, "d"), invalid("d", Reason::Format));
        for bad in ["2026- 1- 1", "+026-01-01", " 026-01-01", "2026-1-1", "12026-01-01"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert!(parse_date("2026-01-01").is_some());
        assert_eq!(money(&row! { "m" => 1.5 }, "m"), invalid("m", Reason::Format));
        assert_eq!(money(&row! { "m" => -1 }, "m"), invalid("m", Reason::Negative));
        assert!(only(&row! { "deleted_at" => 1 }, &["name"]).is_err());
        assert!(plain("name; DROP").is_err());
        assert_eq!(like("50%_\\"), r"%50\%\_\\%");
    }
}
