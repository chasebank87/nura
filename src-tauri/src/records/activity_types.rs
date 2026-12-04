//! Kinds of activity. Activities point at a type, so a rename shows everywhere at once.

use rusqlite::Connection;
use serde_json::Value;

use super::{Batch, Receipt, Row, count, live, one_of, only, rows, text};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
};

pub const ICONS: &[&str] =
    &["phone", "mail", "users", "calendar", "repeat", "message", "video", "home", "file", "star"];
pub const COLORS: &[&str] = &["blue", "teal", "mauve", "yellow", "pink", "green", "peach", "red"];

/// Accepts true, false, 1 or 0, and stores 1 or 0.
pub(super) fn flag(patch: &mut Row, field: &'static str) -> Result<()> {
    let Some(value) = patch.get_mut(field) else { return Ok(()) };
    let on = match value {
        Value::Bool(b) => *b,
        Value::Number(n) if n.as_i64() == Some(0) => false,
        Value::Number(n) if n.as_i64() == Some(1) => true,
        _ => return invalid(field, Reason::Format),
    };
    *value = i64::from(on).into();
    Ok(())
}

pub fn save(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    only(&patch, &["name", "description", "icon", "color", "active"])?;
    if id.is_none() {
        patch.entry("name").or_insert(Value::Null);
        patch.entry("icon").or_insert("star".into());
        patch.entry("color").or_insert("mauve".into());
    }
    text(&mut patch, "name", 100, true)?;
    text(&mut patch, "description", 500, false)?;
    one_of(&patch, "icon", ICONS)?;
    one_of(&patch, "color", COLORS)?;
    flag(&mut patch, "active")?;
    let batch = Batch::begin(db, if id.is_some() { "Edit activity type" } else { "Add activity type" })?;
    let id = match id {
        Some(id) => {
            live(&batch.tx, "activity_type", &id)?;
            batch.update("activity_type", &id, &patch, expected)?;
            id
        }
        None => batch.create("activity_type", patch)?,
    };
    batch.commit(Some(id))
}

/// Refuses while any activity uses the type. Trash counts too, because it can be restored.
pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    live(db, "activity_type", id)?;
    let used = count(db, "SELECT count(*) FROM activity WHERE type_id = ?1", [id])?;
    if used > 0 {
        return Err(AppError::InUse { count: used });
    }
    let batch = Batch::begin(db, "Delete activity type")?;
    batch.trash("activity_type", id)?;
    batch.commit(Some(id.to_owned()))
}

pub fn list(db: &Connection) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT t.id, t.name, t.description, t.icon, t.color, t.active, t.version,
            (SELECT count(*) FROM activity a WHERE a.type_id = t.id) AS used
         FROM activity_type t WHERE t.deleted_at IS NULL ORDER BY t.name COLLATE NOCASE",
        [],
    )
}

/// Saves nothing when the type is already in that state.
pub fn set_active(db: &mut Connection, id: &str, active: bool) -> Result<Receipt> {
    save(db, Some(id.to_owned()), row! { "active" => active }, None)
}

#[tauri::command]
pub async fn activity_type_list(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, list).await
}

#[tauri::command]
pub async fn activity_type_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, id, patch, expected)).await
}

#[tauri::command]
pub async fn activity_type_active(shared: App<'_>, id: String, active: bool) -> Result<Receipt> {
    write(&shared, move |db| set_active(db, &id, active)).await
}

#[tauri::command]
pub async fn activity_type_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{activities, undo},
        vault::db::memory,
    };

    fn log(db: &mut Connection, kind: &str) -> Result<String> {
        activities::save(db, None, row! { "type_id" => kind, "date" => "2026-01-05" }, None, None)
            .map(|r| r.id.unwrap())
    }

    #[test]
    fn a_new_vault_has_the_six_starting_types() {
        let names: Vec<String> =
            list(&memory()).unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(names, ["Call", "Consultation", "Email", "Event", "Follow-up", "Meeting"]);
    }

    #[test]
    fn a_renamed_type_shows_on_past_activities() {
        let mut db = memory();
        let id = log(&mut db, "at-call").unwrap();
        save(&mut db, Some("at-call".into()), row! { "name" => "Phone call" }, Some(1)).unwrap();
        assert_eq!(activities::get(&db, &id).unwrap()["type_name"], "Phone call");
    }

    #[test]
    fn a_used_type_stays_and_can_be_made_inactive() {
        let mut db = memory();
        let id = log(&mut db, "at-call").unwrap();
        assert_eq!(delete(&mut db, "at-call").unwrap_err(), AppError::InUse { count: 1 });
        activities::delete(&mut db, &id).unwrap();
        assert_eq!(delete(&mut db, "at-call").unwrap_err(), AppError::InUse { count: 1 }, "Trash counts");
        set_active(&mut db, "at-call", false).unwrap();
        assert_eq!(log(&mut db, "at-call"), invalid("type_id", Reason::NotAllowed));
        let gone = delete(&mut db, "at-email").unwrap().batch;
        assert_eq!(list(&db).unwrap().len(), 5);
        undo(&mut db, &gone).unwrap();
        assert_eq!(list(&db).unwrap().len(), 6);
    }

    #[test]
    fn a_trashed_name_can_be_used_again() {
        let mut db = memory();
        let gone = delete(&mut db, "at-email").unwrap().batch;
        let new = save(&mut db, None, row! { "name" => "email" }, None).unwrap().id.unwrap();
        assert_eq!(crate::records::restore(&mut db, &gone).unwrap_err(), AppError::Conflict);
        delete(&mut db, &new).unwrap();
        crate::records::restore(&mut db, &gone).unwrap();
        assert!(live(&db, "activity_type", "at-email").is_ok());
    }

    #[test]
    fn types_are_checked() {
        let mut db = memory();
        let add = |db: &mut Connection, patch| save(db, None, patch, None).map(|_| ());
        assert_eq!(add(&mut db, row! { "name" => " " }), invalid("name", Reason::Required));
        assert_eq!(
            add(&mut db, row! { "name" => "X", "color" => "url(x)" }),
            invalid("color", Reason::NotAllowed)
        );
        assert_eq!(add(&mut db, row! { "name" => "X", "active" => 5 }), invalid("active", Reason::Format));
        assert_eq!(add(&mut db, row! { "name" => "call" }), Err(AppError::Conflict));
        add(&mut db, row! { "name" => "Text message", "icon" => "message", "color" => "peach" }).unwrap();
    }
}
