//! Events, their calendar, and what deleting one does.

pub mod attendees;
pub mod results;

use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Batch, Receipt, Row, commands::linked, count, date, live, money, one_of, only, parse_date, rows, text,
    time, today,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
};

const KINDS: &[&str] = &["seminar", "workshop", "exhibition", "meeting", "other"];
const STATUSES: &[&str] = &["planned", "in_progress", "completed", "cancelled"];
pub const COSTS: &[&str] = &["cost_marketing", "cost_booth", "cost_giveaway", "cost_other"];
const EDITABLE: &[&str] = &[
    "name",
    "kind",
    "description",
    "status",
    "date",
    "start_time",
    "end_time",
    "location",
    "capacity",
    "registration",
    "cost_marketing",
    "cost_booth",
    "cost_giveaway",
    "cost_other",
    "notes",
];
/// Ten million dollars, in cents.
const MOST: i64 = 1_000_000_000;

/// A whole number of at least `min`, or null.
fn whole(patch: &Row, field: &'static str, min: i64) -> Result<()> {
    match patch.get(field) {
        None | Some(Value::Null) => Ok(()),
        Some(value) => match value.as_i64() {
            Some(n) if n < 0 => invalid(field, Reason::Negative),
            Some(n) if n < min => invalid(field, Reason::Format),
            Some(n) if n > 1_000_000 => invalid(field, Reason::TooLong),
            Some(_) => Ok(()),
            None => invalid(field, Reason::Format),
        },
    }
}

/// Stores yes or no as 1 or 0.
fn flag(patch: &mut Row, field: &'static str) -> Result<()> {
    let Some(value) = patch.get_mut(field) else { return Ok(()) };
    let on = match value {
        Value::Bool(on) => *on,
        _ => match value.as_i64() {
            Some(0) => false,
            Some(1) => true,
            _ => return invalid(field, Reason::Format),
        },
    };
    *value = i64::from(on).into();
    Ok(())
}

fn validate(patch: &mut Row) -> Result<()> {
    only(patch, EDITABLE)?;
    text(patch, "name", 255, true)?;
    text(patch, "description", 20_000, false)?;
    text(patch, "location", 500, false)?;
    text(patch, "notes", 20_000, false)?;
    one_of(patch, "kind", KINDS)?;
    one_of(patch, "status", STATUSES)?;
    date(patch, "date")?;
    if patch.get("date").is_some_and(Value::is_null) {
        return invalid("date", Reason::Required);
    }
    time(patch, "start_time")?;
    time(patch, "end_time")?;
    whole(patch, "capacity", 1)?;
    flag(patch, "registration")?;
    for cost in COSTS {
        money(patch, cost)?;
        if patch.get(*cost).and_then(Value::as_i64).is_some_and(|n| n > MOST) {
            return invalid(cost, Reason::TooLong);
        }
        // An emptied cost is zero.
        if let Some(value) = patch.get_mut(*cost)
            && value.is_null()
        {
            *value = 0.into();
        }
    }
    Ok(())
}

/// Checks both times as they will be stored.
fn check_times(before: Option<&Row>, patch: &Row) -> Result<()> {
    if !patch.contains_key("start_time") && !patch.contains_key("end_time") {
        return Ok(());
    }
    let after =
        |field: &str| patch.get(field).or_else(|| before.and_then(|b| b.get(field))).and_then(Value::as_str);
    match (after("start_time"), after("end_time")) {
        (None, Some(_)) => invalid("start_time", Reason::Required),
        (Some(start), Some(end)) if end < start => invalid("end_time", Reason::Order),
        _ => Ok(()),
    }
}

pub fn save(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    // A marked value that a new form would refuse may stay while it is untouched.
    let before = match &id {
        Some(id) => {
            let before = live(db, "event", id)?;
            patch.retain(|k, v| before.get(k) != Some(v));
            Some(before)
        }
        None => {
            patch.entry("name").or_insert(Value::Null);
            patch.entry("date").or_insert(Value::Null);
            patch.entry("kind").or_insert("seminar".into());
            None
        }
    };
    validate(&mut patch)?;
    check_times(before.as_ref(), &patch)?;
    let batch = Batch::begin(db, if id.is_some() { "Edit event" } else { "Add event" })?;
    let id = match id {
        Some(id) => {
            batch.update("event", &id, &patch, expected)?;
            id
        }
        None => batch.create("event", patch)?,
    };
    batch.commit(Some(id))
}

/// A timed event as minutes of its day. With no end time it takes one minute.
fn span(start: Option<&str>, end: Option<&str>) -> Option<(u32, u32)> {
    let minutes = |t: &str| {
        let (h, m) = t.split_once(':')?;
        Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?)
    };
    let start = minutes(start?)?;
    let end = end.and_then(minutes).unwrap_or(start);
    Some((start, end.max(start + 1)))
}

fn overlap(a: &Row, b: &Row) -> bool {
    let spans = |r: &Row| span(r["start_time"].as_str(), r["end_time"].as_str());
    a["date"] == b["date"]
        && a["status"] != "cancelled"
        && b["status"] != "cancelled"
        && matches!((spans(a), spans(b)), (Some(x), Some(y)) if x.0 < y.1 && y.0 < x.1)
}

const LIST: &str = "SELECT e.id, e.name, e.kind, e.status, e.date, e.start_time, e.end_time, e.location, e.capacity,
        e.registration, e.review, e.version, e.cost_marketing + e.cost_booth + e.cost_giveaway + e.cost_other AS total_cost,
        e.date < ?1 AND e.status IN ('planned', 'in_progress') AS past_due,
        (SELECT count(*) FROM event_attendee a WHERE a.event_id = e.id AND a.registered = 1 AND a.deleted_at IS NULL) AS registered,
        (SELECT count(*) FROM event_attendee a WHERE a.event_id = e.id AND a.attended = 1 AND a.deleted_at IS NULL) AS attended,
        (SELECT count(*) FROM event_policy l JOIN policy p ON p.id = l.policy_id AND p.deleted_at IS NULL
            WHERE l.event_id = e.id AND l.deleted_at IS NULL) AS policies
    FROM event e WHERE e.deleted_at IS NULL ORDER BY e.date, e.start_time, e.name COLLATE NOCASE";

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    record: Row,
    /// Events at the same time on the same day.
    overlaps: Vec<Row>,
}

pub fn list(db: &Connection) -> Result<Vec<Listed>> {
    let all = rows(db, LIST, [today().to_string()])?;
    Ok(all
        .iter()
        .map(|event| {
            let from = all.partition_point(|o| o["date"].as_str() < event["date"].as_str());
            let same_day = all[from..].iter().take_while(|o| o["date"] == event["date"]);
            Listed {
                record: event.clone(),
                overlaps: same_day
                    .filter(|o| o["id"] != event["id"] && overlap(event, o))
                    .map(|o| row! { "id" => o["id"], "name" => o["name"] })
                    .collect(),
            }
        })
        .collect())
}

/// Other events on a day, each saying whether it overlaps the given times.
pub fn day(
    db: &Connection,
    day: &str,
    start: Option<&str>,
    end: Option<&str>,
    except: Option<&str>,
) -> Result<Vec<Row>> {
    let mine = row! { "date" => day, "start_time" => start, "end_time" => end, "status" => "planned" };
    Ok(rows(
        db,
        "SELECT id, name, status, date, start_time, end_time FROM event
         WHERE date = ?1 AND id IS NOT ?2 AND deleted_at IS NULL ORDER BY start_time, name COLLATE NOCASE",
        rusqlite::params![day, except],
    )?
    .into_iter()
    .map(|mut other| {
        other.insert("overlaps".into(), overlap(&mine, &other).into());
        other
    })
    .collect())
}

#[derive(Serialize)]
pub struct Event {
    record: Row,
    attendees: Vec<Row>,
    policies: Vec<Row>,
    results: results::Results,
    overlaps: Vec<Row>,
    past_due: bool,
}

pub fn get(db: &Connection, id: &str) -> Result<Event> {
    let record = live(db, "event", id)?;
    let overlaps = if record["status"] == "cancelled" {
        vec![]
    } else {
        day(
            db,
            record["date"].as_str().unwrap_or_default(),
            record["start_time"].as_str(),
            record["end_time"].as_str(),
            Some(id),
        )?
        .into_iter()
        .filter(|o| o["overlaps"] == true)
        .collect()
    };
    Ok(Event {
        attendees: attendees::list(db, id)?,
        policies: results::links(db, id)?,
        results: results::get(db, &record)?,
        overlaps,
        past_due: record["date"].as_str().and_then(parse_date).is_some_and(|d| d < today())
            && matches!(record["status"].as_str(), Some("planned" | "in_progress")),
        record,
    })
}

const FOLLOW_UP: &str =
    "SELECT * FROM task WHERE source_kind = 'event' AND source_ref = ?1 AND purpose = 'follow_up'
    AND deleted_at IS NULL ORDER BY state = 'open' DESC, created_at, id";

/// What deleting an event would do.
pub fn preview(db: &Connection, id: &str) -> Result<Value> {
    live(db, "event", id)?;
    let follow_up = rows(db, FOLLOW_UP, [id])?.len() as u64;
    Ok(json!({
        "attendees": linked(db, "event_attendee", "event_id", id)?,
        "policies": linked(db, "event_policy", "event_id", id)?,
        "outcomes": linked(db, "event_outcome", "event_id", id)?,
        "follow_up": follow_up,
        "tasks": linked(db, "task", "event_id", id)?.saturating_sub(follow_up),
        "activities": linked(db, "activity", "event_id", id)?,
        "documents": count(db, "SELECT count(*) FROM document_link WHERE kind = 'event' AND record_id = ?1
            AND deleted_at IS NULL", [id])?,
    }))
}

/// Trashes the event with its own lists. Policies, documents, other tasks and activities stay.
pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let name = live(db, "event", id)?["name"].as_str().unwrap_or_default().to_owned();
    let batch = Batch::begin(db, &format!("Delete {name}"))?;
    for table in ["event_attendee", "event_policy", "event_outcome"] {
        batch.trash_where(table, "event_id", id)?;
    }
    for task in rows(&batch.tx, FOLLOW_UP, [id])? {
        batch.trash("task", task["id"].as_str().unwrap_or_default())?;
    }
    for link in rows(
        &batch.tx,
        "SELECT id FROM document_link WHERE kind = 'event' AND record_id = ?1 AND deleted_at IS NULL",
        [id],
    )? {
        batch.trash("document_link", link["id"].as_str().unwrap_or_default())?;
    }
    batch.trash("event", id)?;
    batch.commit(Some(id.to_owned()))
}

#[tauri::command]
pub async fn event_list(shared: App<'_>) -> Result<Vec<Listed>> {
    read(&shared, list).await
}

#[tauri::command]
pub async fn event_day(
    shared: App<'_>,
    date: String,
    start: Option<String>,
    end: Option<String>,
    except: Option<String>,
) -> Result<Vec<Row>> {
    if parse_date(&date).is_none() {
        return Err(AppError::Invalid { field: "date", reason: Reason::Format });
    }
    read(&shared, move |db| day(db, &date, start.as_deref(), end.as_deref(), except.as_deref())).await
}

#[tauri::command]
pub async fn event_get(shared: App<'_>, id: String) -> Result<Event> {
    read(&shared, move |db| get(db, &id)).await
}

#[tauri::command]
pub async fn event_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, id, patch, expected)).await
}

#[tauri::command]
pub async fn event_delete_preview(shared: App<'_>, id: String) -> Result<Value> {
    read(&shared, move |db| preview(db, &id)).await
}

#[tauri::command]
pub async fn event_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::undo, vault::db::memory};
    use chrono::Days;

    pub fn event(db: &mut Connection, patch: Row) -> String {
        let mut full = row! { "name" => "Medicare 101", "date" => "2026-12-05" };
        full.extend(patch);
        save(db, None, full, None).unwrap().id.unwrap()
    }

    fn edit(db: &mut Connection, id: &str, patch: Row) -> Result<Receipt> {
        save(db, Some(id.to_owned()), patch, None)
    }

    #[test]
    fn editing_changes_one_event_and_undo_puts_it_back() {
        let mut db = memory();
        let id = event(&mut db, row! { "location" => "Library" });
        let receipt = edit(&mut db, &id, row! { "name" => "Medicare 102", "location" => "" }).unwrap();
        assert_eq!(list(&db).unwrap().len(), 1);
        let record = get(&db, &id).unwrap().record;
        assert_eq!((record["name"].as_str(), record["location"].is_null()), (Some("Medicare 102"), true));
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(get(&db, &id).unwrap().record["location"], "Library");
        assert!(matches!(save(&mut db, Some(id), row! { "name" => "X" }, Some(1)), Err(AppError::Conflict)));
    }

    #[test]
    fn conflicting_times_are_refused() {
        let mut db = memory();
        let id = event(&mut db, row! { "start_time" => "10:00", "end_time" => "11:00" });
        let refused = |db: &mut Connection, patch: Row| edit(db, &id, patch).unwrap_err();
        let order = AppError::Invalid { field: "end_time", reason: Reason::Order };
        assert_eq!(refused(&mut db, row! { "end_time" => "09:59" }), order);
        assert_eq!(refused(&mut db, row! { "start_time" => "11:01" }), order);
        assert_eq!(
            refused(&mut db, row! { "start_time" => "" }),
            AppError::Invalid { field: "start_time", reason: Reason::Required }
        );
        assert_eq!(get(&db, &id).unwrap().record["end_time"], "11:00");
        edit(&mut db, &id, row! { "start_time" => "", "end_time" => "" }).unwrap();
    }

    #[test]
    fn bad_values_name_their_field() {
        let mut db = memory();
        for (field, value) in [
            ("name", json!(" ")),
            ("date", json!("2026-02-30")),
            ("date", json!("")),
            ("kind", json!("party")),
            ("status", json!("done")),
            ("capacity", json!(0)),
            ("capacity", json!("ten")),
            ("registration", json!(2)),
            ("cost_booth", json!(1.5)),
            ("cost_other", json!(-1)),
            ("cost_other", json!(i64::MAX)),
        ] {
            let mut patch = row! { "name" => "E", "date" => "2026-01-01" };
            patch.insert(field.into(), value);
            let error = save(&mut db, None, patch, None).unwrap_err();
            assert!(matches!(error, AppError::Invalid { field: f, .. } if f == field), "{field}");
        }
        assert!(save(&mut db, None, row! { "name" => "E" }, None).is_err());
        assert!(
            save(&mut db, None, row! { "name" => "E", "date" => "2026-01-01", "review" => "[]" }, None)
                .is_err()
        );
    }

    #[test]
    fn capacity_and_costs_can_be_cleared() {
        let mut db = memory();
        let id = event(&mut db, row! { "capacity" => 20, "cost_booth" => 500 });
        edit(&mut db, &id, row! { "capacity" => Value::Null, "cost_booth" => Value::Null }).unwrap();
        let record = get(&db, &id).unwrap().record;
        assert!(record["capacity"].is_null());
        assert_eq!(record["cost_booth"], 0);
    }

    #[test]
    fn cancelled_and_todays_events_are_not_past_due() {
        let mut db = memory();
        let past = (today() - Days::new(1)).to_string();
        let id = event(&mut db, row! { "date" => past });
        event(&mut db, row! { "date" => today().to_string() });
        let due = |db: &Connection| -> Vec<bool> {
            list(db).unwrap().iter().map(|e| e.record["past_due"] == 1).collect()
        };
        assert_eq!(due(&db), [true, false]);
        assert!(get(&db, &id).unwrap().past_due);
        edit(&mut db, &id, row! { "status" => "cancelled" }).unwrap();
        assert_eq!(due(&db), [false, false]);
        assert!(!get(&db, &id).unwrap().past_due);
    }

    #[test]
    fn overlaps_are_named_on_both_events() {
        let mut db = memory();
        let a = event(&mut db, row! { "name" => "A", "start_time" => "10:00", "end_time" => "11:30" });
        let b = event(&mut db, row! { "name" => "B", "start_time" => "11:00", "end_time" => "12:00" });
        event(&mut db, row! { "name" => "Touches", "start_time" => "12:00", "end_time" => "13:00" });
        event(&mut db, row! { "name" => "Untimed" });
        event(&mut db, row! { "name" => "Other day", "date" => "2026-12-06", "start_time" => "10:00" });
        let names = |db: &Connection, name: &str| -> Vec<String> {
            let all = list(db).unwrap();
            let found = all.iter().find(|e| e.record["name"] == name).unwrap();
            found.overlaps.iter().map(|o| o["name"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(list(&db).unwrap().len(), 5);
        assert_eq!((names(&db, "A"), names(&db, "B")), (vec!["B".to_owned()], vec!["A".to_owned()]));
        assert!(names(&db, "Touches").is_empty() && names(&db, "Untimed").is_empty());
        assert_eq!(get(&db, &a).unwrap().overlaps[0]["name"], "B");
        let day = day(&db, "2026-12-05", Some("11:15"), None, Some(&b)).unwrap();
        let hit: Vec<_> = day.iter().filter(|o| o["overlaps"] == true).map(|o| &o["name"]).collect();
        assert_eq!(hit, ["A"]);
        edit(&mut db, &b, row! { "status" => "cancelled" }).unwrap();
        assert!(names(&db, "A").is_empty());
    }

    #[test]
    fn deleting_takes_its_own_lists_and_undo_returns_them() {
        let mut db = memory();
        let id = event(&mut db, Row::new());
        attendees::save(&mut db, &id, None, row! { "name" => "Ann" }, None, false).unwrap();
        results::outcome_save(&mut db, &id, None, row! { "follow_up" => 1 }, None, Some("2026-12-10".into()))
            .unwrap();
        let batch = Batch::begin(&mut db, "Task").unwrap();
        let task = batch
            .create("task", row! { "title" => "Book room", "due_date" => "2026-12-01", "event_id" => id })
            .unwrap();
        batch.commit(None).unwrap();
        let expected = json!({ "attendees": 1, "policies": 0, "outcomes": 1, "follow_up": 1, "tasks": 1,
            "activities": 0, "documents": 0 });
        assert_eq!(preview(&db, &id).unwrap(), expected);
        let receipt = delete(&mut db, &id).unwrap();
        assert!(list(&db).unwrap().is_empty());
        assert!(matches!(get(&db, &id), Err(AppError::NotFound)));
        assert!(live(&db, "task", &task).is_ok());
        assert!(rows(&db, FOLLOW_UP, [&id]).unwrap().is_empty());
        super::super::restore(&mut db, &receipt.batch).unwrap();
        assert_eq!(preview(&db, &id).unwrap(), expected);
    }
}
