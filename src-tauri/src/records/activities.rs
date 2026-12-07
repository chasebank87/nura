//! Logged contact, alone or together with a follow-up task.

use rusqlite::{Connection, named_params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Batch, Receipt, Row, date, image, like, live, only, rows,
    tasks::{self, check_links},
    text, time,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
};

const EDITABLE: &[&str] = &["type_id", "date", "time", "notes", "customer_id", "event_id", "policy_id"];

fn validate(patch: &mut Row) -> Result<()> {
    only(patch, EDITABLE)?;
    text(patch, "type_id", 64, true)?;
    text(patch, "date", 10, true)?;
    date(patch, "date")?;
    time(patch, "time")?;
    text(patch, "notes", 20_000, false)?;
    for field in ["customer_id", "event_id", "policy_id"] {
        text(patch, field, 64, false)?;
    }
    if let Some(notes) = patch.get_mut("notes")
        && notes.is_null()
    {
        *notes = "".into();
    }
    Ok(())
}

/// Saves an activity. With `follow_up`, the task is saved with it or neither is.
#[cfg(test)]
pub fn save(
    db: &mut Connection,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    follow_up: Option<Row>,
) -> Result<Receipt> {
    save_as(db, id, patch, expected, follow_up, false)
}

/// `save`, for a new activity Nura prefilled, such as a plan comparison saved from its card: the step is
/// labelled "Nura", and the Plan comparison type is made in the same step when the vault has none, so
/// nothing is written before Save and one undo takes both back (Nura assistant spec §7.6).
pub fn save_as(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
    follow_up: Option<Row>,
    nura: bool,
) -> Result<Receipt> {
    let nura = nura && id.is_none();
    let before = match &id {
        Some(id) => {
            let before = live(db, "activity", id)?;
            patch.retain(|k, v| before.get(k) != Some(v));
            before
        }
        None => {
            patch.entry("type_id").or_insert(Value::Null);
            patch.entry("date").or_insert(Value::Null);
            Row::new()
        }
    };
    validate(&mut patch)?;
    // The Plan comparison type may not exist yet; it is made below, in the same step.
    let comparison = nura
        && patch.get("type_id").and_then(Value::as_str) == Some(super::cms::compare::ACTIVITY_TYPE)
        && super::cms::compare::activity_type_id(db)?.is_none();
    if let Some(kind) = patch.get("type_id").and_then(Value::as_str).filter(|_| !comparison) {
        match live(db, "activity_type", kind) {
            Ok(kind) if kind["active"] == 1 => {}
            _ => return invalid("type_id", Reason::NotAllowed),
        }
    }
    check_links(db, &patch, &before)?;
    let label = match (&id, &follow_up) {
        _ if nura => "Nura",
        (Some(_), _) => "Edit activity",
        (None, None) => "Log activity",
        (None, Some(_)) => "Log activity and follow-up",
    };
    let batch = Batch::begin(db, label)?;
    if comparison {
        let kind = super::cms::compare::activity_type(&batch)?;
        patch.insert("type_id".into(), kind.into());
    }
    let id = match id {
        Some(id) => {
            batch.update("activity", &id, &patch, expected)?;
            id
        }
        None => batch.create("activity", patch)?,
    };
    if let Some(task) = follow_up {
        add_follow_up(&batch, &id, task)?;
    }
    batch.commit(Some(id))
}

fn add_follow_up(batch: &Batch, activity: &str, mut task: Row) -> Result<()> {
    only(&task, &["title", "due_date", "due_time"])?;
    let saved = live(&batch.tx, "activity", activity)?;
    for link in ["customer_id", "event_id", "policy_id"] {
        // A link to something in Trash is not worth copying.
        if let Some(id) = saved[link].as_str()
            && live(&batch.tx, link.trim_end_matches("_id"), id).is_ok()
        {
            task.insert(link.into(), id.into());
        }
    }
    task.insert("purpose".into(), "follow_up".into());
    task.insert("is_follow_up".into(), 1.into());
    tasks::create(batch, task, Some(("activity", activity))).map_err(|error| match error {
        // The form has its own names for the task's fields.
        AppError::Invalid { field: "title", reason } => AppError::Invalid { field: "follow_title", reason },
        AppError::Invalid { field: "due_date", reason } => AppError::Invalid { field: "follow_date", reason },
        AppError::Invalid { field: "due_time", reason } => AppError::Invalid { field: "follow_time", reason },
        other => other,
    })?;
    Ok(())
}

pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Delete activity")?;
    live(&batch.tx, "activity", id)?;
    batch.trash_where("document_link", "record_id", id)?;
    batch.trash("activity", id)?;
    batch.commit(Some(id.to_owned()))
}

const SELECT: &str =
    "SELECT a.id, a.type_id, a.date, a.time, a.notes, a.customer_id, a.event_id, a.policy_id, a.version,
        y.name AS type_name, y.icon, y.color, c.name AS customer, e.name AS event, p.plan_name AS policy";
const FROM: &str = "FROM activity a JOIN activity_type y ON y.id = a.type_id
        LEFT JOIN customer c ON c.id = a.customer_id AND c.deleted_at IS NULL
        LEFT JOIN event e ON e.id = a.event_id AND e.deleted_at IS NULL
        LEFT JOIN policy p ON p.id = a.policy_id AND p.deleted_at IS NULL";

pub fn get(db: &Connection, id: &str) -> Result<Row> {
    rows(db, &format!("{SELECT} {FROM} WHERE a.id = ?1 AND a.deleted_at IS NULL"), [id])?
        .pop()
        .ok_or(AppError::NotFound)
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Date,
    Type,
    Customer,
    Event,
    Notes,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    pub text: String,
    pub type_id: Option<String>,
    pub customer_id: Option<String>,
    pub oldest_first: bool,
    pub sort: Sort,
    pub limit: u32,
}

#[derive(Serialize)]
pub struct Found {
    pub rows: Vec<Row>,
    /// Every match, not only the rows sent.
    pub total: u64,
    /// Matches for each type, before the type filter.
    pub types: Vec<Row>,
    /// All activities, so an empty list and an empty search can be told apart.
    pub all: u64,
}

pub fn list(db: &Connection, search: &Search) -> Result<Found> {
    let base = r"a.deleted_at IS NULL AND (:customer IS NULL OR a.customer_id = :customer)
        AND (:text = '' OR a.notes LIKE :like ESCAPE '\' OR c.name LIKE :like ESCAPE '\'
             OR y.name LIKE :like ESCAPE '\' OR e.name LIKE :like ESCAPE '\')";
    let text = search.text.trim();
    let pattern = like(text);
    let types = rows(
        db,
        &format!(
            "SELECT y.id, y.name, count(*) AS count {FROM} WHERE {base} GROUP BY y.id ORDER BY y.name COLLATE NOCASE"
        ),
        named_params! { ":customer": search.customer_id, ":text": text, ":like": pattern },
    )?;
    let total = types
        .iter()
        .filter(|t| search.type_id.is_none() || t["id"].as_str() == search.type_id.as_deref())
        .filter_map(|t| t["count"].as_u64())
        .sum();
    let order = if search.oldest_first { "ASC" } else { "DESC" };
    // Empty values go last either way. Within one value the newest comes first.
    let by = |column: &str| format!("{column} IS NULL, {column} COLLATE NOCASE {order}, ");
    // "Oldest first" is A to Z for words.
    let (column, order) = match search.sort {
        Sort::Date => (String::new(), order),
        Sort::Type => (by("y.name"), "DESC"),
        Sort::Customer => (by("c.name"), "DESC"),
        Sort::Event => (by("e.name"), "DESC"),
        Sort::Notes => (by("nullif(a.notes, '')"), "DESC"),
    };
    let rows = rows(
        db,
        &format!(
            "{SELECT} {FROM} WHERE {base} AND (:type IS NULL OR a.type_id = :type)
             ORDER BY {column} a.date {order}, coalesce(a.time, '') {order}, a.created_at {order}, a.id LIMIT :limit"
        ),
        named_params! {
            ":customer": search.customer_id, ":text": text, ":like": pattern,
            ":type": search.type_id, ":limit": search.limit.max(1),
        },
    )?;
    let all = super::count(db, "SELECT count(*) FROM activity WHERE deleted_at IS NULL", [])?;
    Ok(Found { rows, total, types, all })
}

#[tauri::command]
pub async fn activity_list(shared: App<'_>, search: Search) -> Result<Found> {
    read(&shared, move |db| list(db, &search)).await
}

#[tauri::command]
pub async fn activity_get(shared: App<'_>, id: String) -> Result<Row> {
    read(&shared, move |db| get(db, &id)).await
}

#[tauri::command]
pub async fn activity_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    follow_up: Option<Row>,
    nura: Option<bool>,
) -> Result<Receipt> {
    write(&shared, move |db| save_as(db, id, patch, expected, follow_up, nura.unwrap_or(false))).await
}

#[tauri::command]
pub async fn activity_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

/// The tasks that came from this activity.
#[tauri::command]
pub async fn activity_follow_ups(shared: App<'_>, id: String) -> Result<Vec<Row>> {
    read(&shared, move |db| follow_ups(db, &id)).await
}

fn follow_ups(db: &Connection, id: &str) -> Result<Vec<Row>> {
    image(db, "activity", id)?;
    rows(
        db,
        "SELECT id, title, due_date, due_time, state FROM task
         WHERE source_kind = 'activity' AND source_ref = ?1 AND deleted_at IS NULL ORDER BY due_date",
        [id],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{count, customers, undo},
        row,
        vault::db::memory,
    };

    fn customer(db: &mut Connection, name: &str) -> String {
        customers::save(db, None, row! { "name" => name }, None, None).unwrap().id.unwrap()
    }

    fn call(db: &mut Connection, extra: Row, follow: Option<Row>) -> Result<Receipt> {
        let mut patch = row! { "type_id" => "at-call", "date" => "2026-12-03" };
        patch.extend(extra);
        save(db, None, patch, None, follow)
    }

    fn follow_up_date(db: &Connection, customer: &str) -> Value {
        serde_json::to_value(customers::get(db, customer).unwrap()).unwrap()["next_follow_up"].clone()
    }

    fn total(db: &Connection, table: &str) -> u64 {
        count(db, &format!("SELECT count(*) FROM {table} WHERE deleted_at IS NULL"), []).unwrap()
    }

    #[test]
    fn quick_log_saves_type_date_and_notes() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let extra = row! { "customer_id" => ann, "notes" => " Asked about cost. " };
        let id = call(&mut db, extra, None).unwrap().id.unwrap();
        let saved = get(&db, &id).unwrap();
        assert_eq!(saved["customer"], "Ann");
        assert_eq!(saved["notes"], "Asked about cost.");
        assert!(saved["time"].is_null() && saved["event"].is_null());
    }

    #[test]
    fn editing_changes_the_same_activity_and_can_clear_links() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let id = call(&mut db, row! { "customer_id" => ann, "time" => "09:20" }, None).unwrap().id.unwrap();
        let patch = row! { "date" => "2026-12-01", "time" => Value::Null, "customer_id" => Value::Null, "notes" => Value::Null };
        save(&mut db, Some(id.clone()), patch, Some(1), None).unwrap();
        let saved = get(&db, &id).unwrap();
        assert_eq!((saved["date"].as_str(), saved["notes"].as_str()), (Some("2026-12-01"), Some("")));
        assert!(saved["time"].is_null() && saved["customer_id"].is_null());
        assert_eq!(total(&db, "activity"), 1);
        let late = save(&mut db, Some(id), row! { "date" => "2026-12-02" }, Some(1), None);
        assert_eq!(late.unwrap_err(), AppError::Conflict);
    }

    #[test]
    fn bad_values_name_their_field() {
        let mut db = memory();
        let (ann, bea) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"));
        let batch = Batch::begin(&mut db, "Policy").unwrap();
        let policy = batch
            .create(
                "policy",
                row! { "customer_id" => bea, "plan_name" => "P", "plan_type" => "T", "carrier" => "C" },
            )
            .unwrap();
        batch.commit(None).unwrap();
        for (field, value) in [
            ("type_id", "gone"),
            ("date", "2026-2-1"),
            ("date", ""),
            ("time", "25:00"),
            ("customer_id", "gone"),
            ("event_id", "gone"),
        ] {
            let error = call(&mut db, row! { field => value }, None).unwrap_err();
            assert!(matches!(error, AppError::Invalid { field: f, .. } if f == field), "{field}");
        }
        assert_eq!(
            call(&mut db, row! { "customer_id" => ann, "policy_id" => policy }, None).unwrap_err(),
            AppError::Invalid { field: "policy_id", reason: Reason::NotAllowed }
        );
        call(&mut db, row! { "customer_id" => bea, "policy_id" => policy }, None).unwrap();
    }

    #[test]
    fn log_and_follow_up_saves_both_or_neither_and_undoes_both() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let links = row! { "customer_id" => ann };
        let bad = call(&mut db, links.clone(), Some(row! { "title" => "Call back", "due_date" => "soon" }));
        assert_eq!(bad.unwrap_err(), AppError::Invalid { field: "follow_date", reason: Reason::Format });
        let bad = call(&mut db, links.clone(), Some(row! { "due_date" => "2026-12-08" }));
        assert_eq!(bad.unwrap_err(), AppError::Invalid { field: "follow_title", reason: Reason::Required });
        assert_eq!((total(&db, "activity"), total(&db, "task")), (0, 0));

        let follow = row! { "title" => "Send drug costs", "due_date" => "2026-12-08" };
        let done = call(&mut db, links, Some(follow)).unwrap();
        let tasks = follow_ups(&db, done.id.as_deref().unwrap()).unwrap();
        assert_eq!((tasks.len(), tasks[0]["title"].as_str()), (1, Some("Send drug costs")));
        assert_eq!(follow_up_date(&db, &ann), "2026-12-08");
        undo(&mut db, &done.batch).unwrap();
        assert_eq!((total(&db, "activity"), total(&db, "task")), (0, 0));
    }

    #[test]
    fn lists_count_every_match_beyond_the_rows_sent() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann 50%");
        for day in 1..=9 {
            let extra = row! { "date" => format!("2026-01-0{day}"), "customer_id" => ann, "notes" => "x" };
            call(&mut db, extra, None).unwrap();
        }
        call(&mut db, row! { "type_id" => "at-email", "notes" => "it's (a, test)" }, None).unwrap();
        let find = |text: &str, kind: Option<&str>| {
            let search =
                Search { text: text.into(), type_id: kind.map(Into::into), limit: 2, ..Default::default() };
            list(&db, &search).unwrap()
        };
        let all = find("", None);
        assert_eq!((all.rows.len(), all.total, all.all, all.types.len()), (2, 10, 10, 2));
        assert_eq!(all.rows[0]["date"], "2026-12-03");
        assert_eq!(find("", Some("at-call")).total, 9);
        assert_eq!(find("50%", None).total, 9);
        assert_eq!(find("it's (a,", None).total, 1);
        assert_eq!(find("nothing", None).total, 0);
        let search = Search { oldest_first: true, limit: 1, ..Default::default() };
        assert_eq!(list(&db, &search).unwrap().rows[0]["date"], "2026-01-01");
    }

    #[test]
    fn every_column_sorts_both_ways_with_empty_values_last() {
        let mut db = memory();
        for name in ["bea", "Ann"] {
            let id = customer(&mut db, name);
            call(&mut db, row! { "customer_id" => id }, None).unwrap();
        }
        call(&mut db, Row::new(), None).unwrap();
        let names = |oldest_first| -> Vec<String> {
            let search = Search { sort: Sort::Customer, oldest_first, limit: 9, ..Search::default() };
            let found = list(&db, &search).unwrap().rows;
            found.iter().map(|r| r["customer"].as_str().unwrap_or("").to_owned()).collect()
        };
        assert_eq!(names(true), ["Ann", "bea", ""]);
        assert_eq!(names(false), ["bea", "Ann", ""]);
        for sort in [Sort::Date, Sort::Type, Sort::Event, Sort::Notes] {
            let search = Search { sort, limit: 9, ..Search::default() };
            assert_eq!(list(&db, &search).unwrap().rows.len(), 3);
        }
    }

    #[test]
    fn deleted_activities_leave_lists_and_undo_returns_them() {
        let mut db = memory();
        let id = call(&mut db, Row::new(), None).unwrap().id.unwrap();
        let batch = delete(&mut db, &id).unwrap().batch;
        assert_eq!(get(&db, &id), Err(AppError::NotFound));
        assert_eq!(delete(&mut db, &id).unwrap_err(), AppError::NotFound);
        undo(&mut db, &batch).unwrap();
        assert!(get(&db, &id).is_ok());
    }

    #[test]
    fn a_comparison_nura_prefilled_makes_its_type_in_the_same_nura_step_and_undo_takes_both() {
        let mut db = memory();
        let who = customer(&mut db, "Synthetic Compared");
        let types = |db: &Connection| {
            count(db, "SELECT count(*) FROM activity_type WHERE deleted_at IS NULL", []).unwrap()
        };
        let before = types(&db);
        let patch = row! {
            "type_id" => super::super::cms::compare::ACTIVITY_TYPE, "date" => "2026-12-05",
            "notes" => "Preparation only, not discussed with the client.", "customer_id" => who,
        };
        // Without Nura's flag, a missing type is refused as before.
        assert!(save(&mut db, None, patch.clone(), None, None).is_err());
        let receipt = save_as(&mut db, None, patch, None, None, true).unwrap();
        let labels: Vec<String> = db
            .prepare("SELECT DISTINCT label FROM change WHERE batch = ?1")
            .unwrap()
            .query_map([&receipt.batch], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(labels, ["Nura"]);
        assert_eq!(types(&db), before + 1);
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(types(&db), before);
        assert_eq!(count(&db, "SELECT count(*) FROM activity WHERE deleted_at IS NULL", []).unwrap(), 0);
    }
}
