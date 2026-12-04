//! Plan types. Interests and plans point at a type by ID, so a rename reaches them all.

use rusqlite::Connection;
use serde_json::Value;

use super::{Batch, Receipt, Row, live, only, rows, text};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
};

/// A name in Trash can be used again. The first schema made names unique for the whole table, and
/// SQLite can only change that by building the table again.
pub const REUSABLE_NAMES: &str = "
CREATE TABLE plan_type_next (
    id TEXT PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE, description TEXT, active INTEGER NOT NULL DEFAULT 1,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
INSERT INTO plan_type_next (id, name, description, active, version, created_at, updated_at, deleted_at, deleted_batch)
    SELECT id, name, description, active, version, created_at, updated_at, deleted_at, deleted_batch FROM plan_type;
DROP TABLE plan_type;
ALTER TABLE plan_type_next RENAME TO plan_type;
CREATE UNIQUE INDEX plan_type_name ON plan_type (name) WHERE deleted_at IS NULL;
CREATE TABLE activity_type_next (
    id TEXT PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE, description TEXT, icon TEXT NOT NULL, color TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
INSERT INTO activity_type_next (id, name, description, icon, color, active, version, created_at, updated_at, deleted_at, deleted_batch)
    SELECT id, name, description, icon, color, active, version, created_at, updated_at, deleted_at, deleted_batch FROM activity_type;
DROP TABLE activity_type;
ALTER TABLE activity_type_next RENAME TO activity_type;
CREATE UNIQUE INDEX activity_type_name ON activity_type (name) WHERE deleted_at IS NULL;";

/// Amounts that reports use for a policy of this type when the policy and its plan have none. They are
/// estimates and are never written onto a policy.
pub const STAND_INS: &str = "
ALTER TABLE plan_type ADD COLUMN stand_in_commission INTEGER;
ALTER TABLE plan_type ADD COLUMN stand_in_residual INTEGER;
";

const LIST: &str = "SELECT t.*,
        (SELECT count(*) FROM plan p WHERE p.plan_type_id = t.id AND p.deleted_at IS NULL) AS plans,
        (SELECT count(*) FROM customer_interest i WHERE i.plan_type_id = t.id AND i.deleted_at IS NULL) AS interests
    FROM plan_type t WHERE t.deleted_at IS NULL ORDER BY t.created_at, t.name COLLATE NOCASE";

pub fn list(db: &Connection) -> Result<Vec<Row>> {
    rows(db, LIST, [])
}

pub fn save(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    only(&patch, &["name", "description", "active", "stand_in_commission", "stand_in_residual"])?;
    for field in ["stand_in_commission", "stand_in_residual"] {
        super::plans::amount(&patch, field)?;
    }
    if id.is_none() {
        patch.entry("name").or_insert(Value::Null);
    }
    text(&mut patch, "name", 100, true)?;
    text(&mut patch, "description", 500, false)?;
    if patch.get("active").is_some_and(|v| *v != 0 && *v != 1) {
        return invalid("active", Reason::NotAllowed);
    }
    let batch = Batch::begin(db, if id.is_some() { "Edit plan type" } else { "Add plan type" })?;
    let id = match id {
        Some(id) => {
            batch.update("plan_type", &id, &patch, expected)?;
            id
        }
        None => batch.create("plan_type", patch)?,
    };
    batch.commit(Some(id))
}

pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Delete plan type")?;
    live(&batch.tx, "plan_type", id)?;
    let count = super::count(
        &batch.tx,
        "SELECT (SELECT count(*) FROM plan WHERE plan_type_id = ?1 AND deleted_at IS NULL)
              + (SELECT count(*) FROM customer_interest WHERE plan_type_id = ?1 AND deleted_at IS NULL)",
        [id],
    )?;
    if count > 0 {
        return Err(AppError::InUse { count });
    }
    batch.trash("plan_type", id)?;
    batch.commit(Some(id.to_owned()))
}

#[tauri::command]
pub async fn plan_type_list(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, list).await
}

#[tauri::command]
pub async fn plan_type_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, id, patch, expected)).await
}

#[tauri::command]
pub async fn plan_type_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::undo, row, vault::db::memory};

    fn plan(db: &mut Connection, kind: &str) -> Result<String> {
        crate::records::plans::save(
            db,
            None,
            row! { "name" => "P", "plan_type_id" => kind, "carrier" => "C" },
            None,
            false,
        )
        .map(|r| r.id.unwrap())
    }

    #[test]
    fn starts_with_four_types_and_takes_more() {
        let mut db = memory();
        let names: Vec<_> =
            list(&db).unwrap().iter().map(|r| r["name"].as_str().unwrap().to_owned()).collect();
        for name in ["Medicare Advantage", "Medicare Supplement", "Prescription Drug Plan", "Long-Term Care"]
        {
            assert!(names.contains(&name.to_owned()));
        }
        save(&mut db, None, row! { "name" => "Dental" }, None).unwrap();
        assert_eq!(list(&db).unwrap().len(), 5);
        assert_eq!(save(&mut db, None, row! { "name" => "dental" }, None).unwrap_err(), AppError::Conflict);
        assert_eq!(
            save(&mut db, None, Row::new(), None).unwrap_err(),
            AppError::Invalid { field: "name", reason: Reason::Required }
        );
    }

    #[test]
    fn rename_keeps_the_link_and_a_used_type_is_not_deleted() {
        let mut db = memory();
        let id = plan(&mut db, "pt-ltc").unwrap();
        save(&mut db, Some("pt-ltc".into()), row! { "name" => "Extended care" }, Some(1)).unwrap();
        let shown = crate::records::plans::get(&db, &id).unwrap();
        assert_eq!(shown.record["type_name"], "Extended care");
        assert_eq!(delete(&mut db, "pt-ltc").unwrap_err(), AppError::InUse { count: 1 });
        let receipt = delete(&mut db, "pt-supplement").unwrap();
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(list(&db).unwrap().len(), 4);
    }

    #[test]
    fn a_trashed_name_is_free_and_restoring_never_makes_two() {
        let mut db = memory();
        let gone = delete(&mut db, "pt-ltc").unwrap().batch;
        let new = save(&mut db, None, row! { "name" => "long-term care" }, None).unwrap();
        assert_eq!(undo(&mut db, &gone), Err(AppError::Conflict));
        assert_eq!(crate::records::restore(&mut db, &gone).unwrap_err(), AppError::Conflict);
        assert_eq!(list(&db).unwrap().len(), 4);
        undo(&mut db, &new.batch).unwrap();
        crate::records::restore(&mut db, &gone).unwrap();
        assert_eq!(list(&db).unwrap().len(), 4);
    }

    #[test]
    fn stand_in_amounts_are_whole_cents_or_unknown() {
        let mut db = memory();
        let set = row! { "stand_in_commission" => 60000, "stand_in_residual" => 2500 };
        save(&mut db, Some("pt-advantage".into()), set, None).unwrap();
        let found = list(&db).unwrap().into_iter().find(|t| t["id"] == "pt-advantage").unwrap();
        assert_eq!(
            (&found["stand_in_commission"], &found["stand_in_residual"]),
            (&60000.into(), &2500.into())
        );
        for bad in [Value::from(-1), Value::from(1.5), Value::from("600")] {
            let patch = row! { "stand_in_commission" => bad };
            assert!(save(&mut db, Some("pt-advantage".into()), patch, None).is_err());
        }
        let clear = row! { "stand_in_residual" => Value::Null };
        save(&mut db, Some("pt-advantage".into()), clear, None).unwrap();
    }

    #[test]
    fn interest_blocks_deletion() {
        let mut db = memory();
        crate::records::customers::save(
            &mut db,
            None,
            row! { "name" => "Ann" },
            None,
            Some(vec!["pt-drug".into()]),
        )
        .unwrap();
        assert_eq!(delete(&mut db, "pt-drug").unwrap_err(), AppError::InUse { count: 1 });
    }

    #[test]
    fn inactive_type_is_refused_for_new_plans_and_stays_on_old_ones() {
        let mut db = memory();
        let id = plan(&mut db, "pt-ltc").unwrap();
        save(&mut db, Some("pt-ltc".into()), row! { "active" => 0 }, None).unwrap();
        assert!(plan(&mut db, "pt-ltc").is_err());
        crate::records::plans::save(&mut db, Some(id), row! { "name" => "Q" }, None, false).unwrap();
    }
}
