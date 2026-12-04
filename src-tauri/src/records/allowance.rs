//! Healthy Options Allowance on a policy, as a printout says it. It can suggest a health condition, so it is never
//! part of a change image, a list, a search or a reminder.

use rusqlite::{Connection, OptionalExtension, params};

use super::{Batch, Row, image};
use crate::{
    error::{AppError, Reason, Result, invalid},
    row,
};

pub const COLUMNS: [&str; 2] = ["allowance", "allowance_on"];

/// Undo works on JSON images, which never hold this value. These rows keep it for as long as an undo can happen.
pub const MIGRATION: &str = "
ALTER TABLE policy ADD COLUMN allowance TEXT CHECK (allowance IN ('qualified', 'not_qualified'));
ALTER TABLE policy ADD COLUMN allowance_on TEXT;
CREATE TABLE allowance_undo (
    batch TEXT NOT NULL, policy_id TEXT NOT NULL REFERENCES policy ON DELETE CASCADE,
    before TEXT, before_on TEXT, after TEXT, after_on TEXT, PRIMARY KEY (batch, policy_id)
) STRICT;
CREATE TRIGGER allowance_undo_apply AFTER UPDATE OF undone ON change
    WHEN NEW.undone = 1 AND OLD.undone = 0 AND EXISTS (SELECT 1 FROM allowance_undo WHERE batch = NEW.batch)
BEGIN
    SELECT RAISE(ABORT, 'changed later') WHERE EXISTS (
        SELECT 1 FROM allowance_undo u JOIN policy p ON p.id = u.policy_id
        WHERE u.batch = NEW.batch AND (p.allowance IS NOT u.after OR p.allowance_on IS NOT u.after_on));
    UPDATE policy SET (allowance, allowance_on) =
        (SELECT before, before_on FROM allowance_undo WHERE batch = NEW.batch AND policy_id = policy.id)
        WHERE id IN (SELECT policy_id FROM allowance_undo WHERE batch = NEW.batch);
    DELETE FROM allowance_undo WHERE batch = NEW.batch;
END;
CREATE TRIGGER allowance_undo_forget AFTER UPDATE OF after ON change
    WHEN NEW.after IS NULL AND OLD.after IS NOT NULL
BEGIN
    DELETE FROM allowance_undo WHERE batch = NEW.batch;
END;";

/// The value and the day of the scan that it comes from.
pub fn get(db: &Connection, policy: &str) -> Result<(Option<String>, Option<String>)> {
    db.query_row("SELECT allowance, allowance_on FROM policy WHERE id = ?1", [policy], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()?
    .ok_or(AppError::NotFound)
}

/// Keeps what a printout says. History names the field and holds neither value.
pub fn set(batch: &Batch, policy: &str, value: Option<&str>, on: Option<&str>) -> Result<()> {
    if !value.is_none_or(|v| matches!(v, "qualified" | "not_qualified")) {
        return invalid("allowance", Reason::NotAllowed);
    }
    let before = get(&batch.tx, policy)?;
    let after = (value.map(str::to_owned), on.map(str::to_owned));
    if before == after {
        return Ok(());
    }
    batch.tx.execute(
        "UPDATE policy SET allowance = ?2, allowance_on = ?3 WHERE id = ?1",
        params![policy, after.0, after.1],
    )?;
    batch.tx.execute(
        "INSERT INTO allowance_undo VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT DO UPDATE SET after = excluded.after, after_on = excluded.after_on",
        params![batch.id, policy, before.0, before.1, after.0, after.1],
    )?;
    let image: Row = image(&batch.tx, "policy", policy)?;
    let json = serde_json::to_string(&image).map_err(|_| AppError::Storage)?;
    batch.tx.execute(
        "INSERT INTO change (batch, at, label, tbl, row_id, action, fields, before, after)
         VALUES (?1, ?2, ?3, 'policy', ?4, 'update', '[\"allowance\"]', ?5, ?5)",
        params![batch.id, batch.now, batch.label, policy, json],
    )?;
    Ok(())
}

/// For the page of one policy, and nowhere else.
pub fn show(db: &Connection, policy: &str) -> Result<Row> {
    let (value, on) = get(db, policy)?;
    Ok(row! { "value" => value, "on" => on })
}
