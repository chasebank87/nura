//! Tasks, their local due state, and tasks for a group of customers.

use chrono::{Days, NaiveDateTime, NaiveTime};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Batch, Receipt, Row, activity_types::flag, date, image, live, one_of, only, parse_date, rows, text, time,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
    vault::attempts::now,
};

const EDITABLE: &[&str] = &[
    "title",
    "notes",
    "due_date",
    "due_time",
    "priority",
    "purpose",
    "is_follow_up",
    "customer_id",
    "event_id",
    "policy_id",
];
const STATES: &[&str] = &["open", "completed", "cancelled"];
const PURPOSES: &[&str] = &["service", "outreach", "follow_up", "other"];
const CHANNELS: &[&str] = &["call", "text", "email", "mail"];
/// More than any list the app is built for.
const MAX_GROUP: usize = 20_000;

fn validate(patch: &mut Row) -> Result<()> {
    only(patch, EDITABLE)?;
    text(patch, "title", 200, true)?;
    text(patch, "notes", 20_000, false)?;
    text(patch, "due_date", 10, true)?;
    date(patch, "due_date")?;
    time(patch, "due_time")?;
    one_of(patch, "priority", &["low", "medium", "high"])?;
    one_of(patch, "purpose", PURPOSES)?;
    flag(patch, "is_follow_up")?;
    for field in ["customer_id", "event_id", "policy_id"] {
        text(patch, field, 64, false)?;
    }
    Ok(())
}

/// Every new link must be live, and a policy must belong to the linked customer.
pub(super) fn check_links(db: &Connection, patch: &Row, before: &Row) -> Result<()> {
    for (field, table) in [("customer_id", "customer"), ("event_id", "event"), ("policy_id", "policy")] {
        if let Some(id) = patch.get(field).and_then(Value::as_str)
            && live(db, table, id).is_err()
        {
            return invalid(field, Reason::NotAllowed);
        }
    }
    if patch.contains_key("customer_id") || patch.contains_key("policy_id") {
        let after = |field| patch.get(field).or(before.get(field)).and_then(Value::as_str);
        if let (Some(customer), Some(policy)) = (after("customer_id"), after("policy_id"))
            && image(db, "policy", policy)?["customer_id"] != customer
        {
            return invalid("policy_id", Reason::NotAllowed);
        }
    }
    Ok(())
}

/// Adds a task inside another change. `source` says which record asked for it.
pub fn create(batch: &Batch, task: Row, source: Option<(&str, &str)>) -> Result<String> {
    batch.create("task", checked(batch, task, source)?)
}

fn checked(batch: &Batch, mut task: Row, source: Option<(&str, &str)>) -> Result<Row> {
    task.entry("title").or_insert(Value::Null);
    task.entry("due_date").or_insert(Value::Null);
    validate(&mut task)?;
    check_links(&batch.tx, &task, &Row::new())?;
    if let Some((kind, id)) = source {
        task.insert("source_kind".into(), kind.into());
        task.insert("source_ref".into(), id.into());
    }
    Ok(task)
}

/// Adds a task under an id the caller worked out, such as one every device works out the same for the
/// same plan row, so two devices that add it offline write one row. A row with that id that is already
/// live stays as it is, and the answer is false. One in Trash, such as after an undo, comes back open with
/// these values, whatever state it was deleted in.
pub fn create_as(batch: &Batch, id: &str, task: Row, source: Option<(&str, &str)>) -> Result<bool> {
    let mut task = checked(batch, task, source)?;
    task.insert("state".into(), "open".into());
    task.insert("completed_at".into(), Value::Null);
    task.entry("due_time").or_insert(Value::Null);
    for field in ["notes", "event_id", "policy_id"] {
        task.entry(field).or_insert(Value::Null);
    }
    match live(&batch.tx, "task", id) {
        Ok(_) => return Ok(false),
        Err(AppError::NotFound) => {}
        Err(e) => return Err(e),
    }
    task.insert("id".into(), id.into());
    super::create_automatic(batch, "task", task)?;
    Ok(true)
}

pub fn save(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    let Some(id) = id else {
        let batch = Batch::begin(db, "Add task")?;
        let id = create(&batch, patch, None)?;
        return batch.commit(Some(id));
    };
    let before = live(db, "task", &id)?;
    patch.retain(|k, v| before.get(k) != Some(v));
    validate(&mut patch)?;
    check_links(db, &patch, &before)?;
    let batch = Batch::begin(db, "Edit task")?;
    batch.update("task", &id, &patch, expected)?;
    batch.commit(Some(id))
}

fn some(ids: &[String]) -> Result<()> {
    if ids.is_empty() || ids.len() > MAX_GROUP { invalid("record", Reason::NotAllowed) } else { Ok(()) }
}

/// Completes, cancels or reopens tasks as one action.
pub fn set_state(db: &mut Connection, ids: &[String], state: &str) -> Result<Receipt> {
    if !STATES.contains(&state) {
        return invalid("state", Reason::NotAllowed);
    }
    some(ids)?;
    let label = match state {
        "completed" => "Complete task",
        "cancelled" => "Cancel task",
        _ => "Reopen task",
    };
    let batch = Batch::begin(db, label)?;
    for id in ids {
        if live(&batch.tx, "task", id)?["state"] == state {
            continue;
        }
        let at = (state == "completed").then(now);
        batch.update("task", id, &row! { "state" => state, "completed_at" => at }, None)?;
    }
    batch.commit(None)
}

/// Moves tasks to another day as one action. Times stay as they are.
pub fn reschedule(db: &mut Connection, ids: &[String], day: &str) -> Result<Receipt> {
    if parse_date(day).is_none() {
        return invalid("due_date", Reason::Format);
    }
    some(ids)?;
    let batch = Batch::begin(db, "Move task")?;
    for id in ids {
        batch.update("task", id, &row! { "due_date" => day }, None)?;
    }
    batch.commit(None)
}

pub fn delete(db: &mut Connection, ids: &[String]) -> Result<Receipt> {
    some(ids)?;
    let batch = Batch::begin(db, "Delete task")?;
    for id in ids {
        live(&batch.tx, "task", id)?;
        batch.trash_where("document_link", "record_id", id)?;
        batch.trash("task", id)?;
    }
    batch.commit(None)
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Due {
    Overdue,
    Today,
    Week,
    Later,
    Completed,
    Cancelled,
}

/// Where a task belongs, by the user's own calendar and clock. Never by UTC.
pub fn due(task: &Row, now: NaiveDateTime) -> Due {
    match task["state"].as_str() {
        Some("completed") => return Due::Completed,
        Some("cancelled") => return Due::Cancelled,
        _ => {}
    }
    // Dates are checked on save. One that doesn't parse needs attention now.
    let Some(day) = task["due_date"].as_str().and_then(parse_date) else { return Due::Overdue };
    let at = task["due_time"].as_str().and_then(|t| NaiveTime::parse_from_str(t, "%H:%M").ok());
    let today = now.date();
    let late = day < today || (day == today && at.is_some_and(|at| at < now.time()));
    match day {
        _ if late => Due::Overdue,
        day if day == today => Due::Today,
        day if day <= today + Days::new(7) => Due::Week,
        _ => Due::Later,
    }
}

pub fn local_now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

const SELECT: &str =
    "SELECT t.id, t.title, t.notes, t.due_date, t.due_time, t.priority, t.purpose, t.state, t.completed_at,
        t.is_follow_up, t.customer_id, t.event_id, t.policy_id, t.source_kind, t.source_ref, t.version,
        c.name AS customer, e.name AS event, p.plan_name AS policy
    FROM task t
        LEFT JOIN customer c ON c.id = t.customer_id AND c.deleted_at IS NULL
        LEFT JOIN event e ON e.id = t.event_id AND e.deleted_at IS NULL
        LEFT JOIN policy p ON p.id = t.policy_id AND p.deleted_at IS NULL
    WHERE t.deleted_at IS NULL";
/// Soonest first. A task with no time is due all day, so it follows the timed ones.
const ORDER: &str = "ORDER BY t.due_date, t.due_time IS NULL, t.due_time, t.created_at, t.id";

pub fn list(db: &Connection, customer: Option<&str>, open_only: bool, at: NaiveDateTime) -> Result<Vec<Row>> {
    let state = if open_only { "AND t.state = 'open'" } else { "" };
    let mut found =
        rows(db, &format!("{SELECT} {state} AND (?1 IS NULL OR t.customer_id = ?1) {ORDER}"), [customer])?;
    for task in &mut found {
        let due = due(task, at);
        task.insert("due".into(), serde_json::json!(due));
    }
    Ok(found)
}

pub fn get(db: &Connection, id: &str, at: NaiveDateTime) -> Result<Row> {
    let mut task = rows(db, &format!("{SELECT} AND t.id = ?1"), [id])?.pop().ok_or(AppError::NotFound)?;
    let due = due(&task, at);
    task.insert("due".into(), serde_json::json!(due));
    let from = match (task["source_kind"].as_str(), task["source_ref"].as_str()) {
        (Some("activity"), Some(source)) => live(db, "activity", source).is_ok(),
        _ => false,
    };
    task.insert("source_live".into(), from.into());
    Ok(task)
}

/// Records a task or activity can point at.
#[derive(Serialize)]
pub struct Links {
    customers: Vec<Row>,
    events: Vec<Row>,
    policies: Vec<Row>,
}

pub fn links(db: &Connection) -> Result<Links> {
    Ok(Links {
        customers: rows(
            db,
            "SELECT id, name, email, phone, do_not_contact, permission, permission_refused, permission_channels
             FROM customer WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE",
            [],
        )?,
        events: rows(
            db,
            "SELECT id, name, date FROM event WHERE deleted_at IS NULL ORDER BY date DESC, name",
            [],
        )?,
        policies: rows(
            db,
            "SELECT id, customer_id, plan_name AS name, carrier FROM policy WHERE deleted_at IS NULL ORDER BY plan_name",
            [],
        )?,
    })
}

// Tasks for a group of customers.

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub customers: Vec<String>,
    /// The fields every task shares.
    pub task: Row,
    /// Needed for outreach, because permission is given for each channel.
    pub channel: Option<String>,
    /// The plan, policy or event that asked for these tasks. Without one, the title is the source.
    pub source_kind: Option<String>,
    pub source_ref: Option<String>,
}

#[derive(Serialize, PartialEq, Debug)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub included: bool,
    /// Why someone is left out, or a warning for someone who is included.
    pub reason: Option<&'static str>,
}

#[derive(Serialize)]
pub struct Added {
    pub batch: String,
    pub id: Option<String>,
    pub created: usize,
    pub left_out: usize,
}

/// Why outreach on this channel is not allowed.
fn outreach_block(customer: &Row, channel: &str) -> Option<&'static str> {
    use super::consent::{Channel, Verdict, Why, decide};
    let channel = match channel {
        "call" => Channel::Call,
        "text" => Channel::Text,
        "email" => Channel::Email,
        _ => Channel::Mail,
    };
    let decision = decide(customer, channel);
    if decision.verdict == Verdict::Allowed {
        return None;
    }
    Some(match decision.why {
        Why::DoNotContact => "do_not_contact",
        Why::ChannelNotAllowed => "channel",
        Why::Unknown => "unknown",
        Why::Unverified => "unverified",
        _ => "denied",
    })
}

fn source(db: &Connection, group: &Group) -> Result<(String, String)> {
    match (group.source_kind.as_deref(), group.source_ref.as_deref()) {
        (Some(kind @ ("plan" | "policy" | "event")), Some(id)) => {
            if live(db, kind, id).is_err() {
                return invalid("source", Reason::NotAllowed);
            }
            Ok((kind.to_owned(), id.to_owned()))
        }
        (None, None) => {
            let title = group.task.get("title").and_then(Value::as_str).unwrap_or_default();
            Ok(("batch".to_owned(), title.trim().to_lowercase()))
        }
        // Nura's plan: the playbook and the ISO week, such as `welcome:2026-W50`.
        (Some("nura"), Some(at)) if nura_ref(at) => Ok(("nura".to_owned(), at.to_owned())),
        _ => invalid("source", Reason::NotAllowed),
    }
}

/// Whether a source ref is one Nura's plan writes: a playbook name, a colon and an ISO week.
pub fn nura_ref(at: &str) -> bool {
    let Some((playbook, week)) = at.split_once(':') else { return false };
    let (year, number) = week.split_once("-W").unwrap_or_default();
    !playbook.is_empty()
        && playbook.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && year.len() == 4
        && year.bytes().all(|b| b.is_ascii_digit())
        && number.parse::<u8>().is_ok_and(|n| (1..=53).contains(&n))
        && number.len() == 2
}

/// An open task from the same source, for the same purpose.
pub fn has_open(db: &Connection, customer: &str, kind: &str, id: &str, purpose: &str) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT 1 FROM task WHERE customer_id = ?1 AND source_kind = ?2 AND source_ref = ?3 AND purpose = ?4
             AND state = 'open' AND deleted_at IS NULL",
        )?
        .query_row([customer, kind, id, purpose], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Says who would get a task and who would not, with the reason.
pub fn preview(db: &Connection, group: &Group) -> Result<Vec<Choice>> {
    some(&group.customers)?;
    let purpose = group.task.get("purpose").and_then(Value::as_str).unwrap_or("other");
    if !PURPOSES.contains(&purpose) {
        return invalid("purpose", Reason::NotAllowed);
    }
    let channel = match group.channel.as_deref() {
        _ if purpose != "outreach" => None,
        None => return invalid("channel", Reason::Required),
        Some(channel) if CHANNELS.contains(&channel) => Some(channel),
        Some(_) => return invalid("channel", Reason::NotAllowed),
    };
    let (kind, id) = source(db, group)?;
    let mut ids = group.customers.clone();
    ids.sort();
    ids.dedup();
    let mut out = vec![];
    for customer in ids {
        let record = live(db, "customer", &customer)?;
        let duplicate = has_open(db, &customer, &kind, &id, purpose)?.then_some("duplicate");
        let blocked = duplicate.or_else(|| channel.and_then(|c| outreach_block(&record, c)));
        // Work that isn't outreach goes ahead, and the user still sees the restriction.
        let warning = || match () {
            () if record["do_not_contact"] != 0 => Some("do_not_contact"),
            () if record["permission"] == "denied" || record["permission_refused"] != 0 => Some("denied"),
            () => None,
        };
        out.push(Choice {
            name: record["name"].as_str().unwrap_or_default().to_owned(),
            id: customer,
            included: blocked.is_none(),
            reason: blocked.or_else(warning),
        });
    }
    out.sort_by_key(|c| c.name.to_lowercase());
    Ok(out)
}

/// Adds one task for each customer that the rules allow now, all in one undoable action.
pub fn add_group(db: &mut Connection, group: &Group) -> Result<Added> {
    let batch = Batch::begin(db, "Add tasks for a group")?;
    let added = add_group_in(&batch, group)?;
    let receipt = batch.commit(None)?;
    Ok(Added { batch: receipt.batch, ..added })
}

/// The same rules inside another change, such as retiring a plan.
pub fn add_group_in(batch: &Batch, group: &Group) -> Result<Added> {
    // Check the shared fields first, so the form can mark one even if nobody is included.
    let mut shared = group.task.clone();
    shared.entry("title").or_insert(Value::Null);
    shared.entry("due_date").or_insert(Value::Null);
    validate(&mut shared)?;
    let choices = preview(&batch.tx, group)?;
    let (kind, id) = source(&batch.tx, group)?;
    let mut created = 0;
    for choice in choices.iter().filter(|c| c.included) {
        let mut task = shared.clone();
        task.insert("customer_id".into(), choice.id.clone().into());
        if kind == "event" || kind == "policy" {
            task.entry(format!("{kind}_id")).or_insert(id.clone().into());
        }
        create(batch, task, Some((&kind, &id)))?;
        created += 1;
    }
    Ok(Added { batch: batch.id.clone(), id: None, created, left_out: choices.len() - created })
}

#[tauri::command]
pub async fn task_list(shared: App<'_>, customer: Option<String>) -> Result<Vec<Row>> {
    read(&shared, move |db| list(db, customer.as_deref(), false, local_now())).await
}

#[tauri::command]
pub async fn task_get(shared: App<'_>, id: String) -> Result<Row> {
    read(&shared, move |db| get(db, &id, local_now())).await
}

#[tauri::command]
pub async fn task_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, id, patch, expected)).await
}

#[tauri::command]
pub async fn task_set_state(shared: App<'_>, ids: Vec<String>, state: String) -> Result<Receipt> {
    write(&shared, move |db| set_state(db, &ids, &state)).await
}

#[tauri::command]
pub async fn task_reschedule(shared: App<'_>, ids: Vec<String>, day: String) -> Result<Receipt> {
    write(&shared, move |db| reschedule(db, &ids, &day)).await
}

#[tauri::command]
pub async fn task_delete(shared: App<'_>, ids: Vec<String>) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &ids)).await
}

#[tauri::command]
pub async fn task_links(shared: App<'_>) -> Result<Links> {
    read(&shared, links).await
}

#[tauri::command]
pub async fn task_group_preview(shared: App<'_>, group: Group) -> Result<Vec<Choice>> {
    read(&shared, move |db| preview(db, &group)).await
}

#[tauri::command]
pub async fn task_group_add(shared: App<'_>, group: Group) -> Result<Added> {
    write(&shared, move |db| add_group(db, &group)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{count, customers, undo},
        vault::db::memory,
    };

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    fn customer(db: &mut Connection, name: &str, consent: Row) -> String {
        let id = customers::save(db, None, row! { "name" => name }, None, None).unwrap().id.unwrap();
        let batch = Batch::begin(db, "Consent").unwrap();
        batch.update("customer", &id, &consent, None).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn add(db: &mut Connection, title: &str, day: &str, time: Option<&str>) -> String {
        let patch = row! { "title" => title, "due_date" => day, "due_time" => time };
        save(db, None, patch, None).unwrap().id.unwrap()
    }

    fn open_tasks(db: &Connection) -> u64 {
        count(db, "SELECT count(*) FROM task WHERE state = 'open' AND deleted_at IS NULL", []).unwrap()
    }

    #[test]
    fn notes_stay_and_a_removed_customer_is_empty() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann", Row::new());
        let patch = row! {
            "title" => " Review ", "due_date" => "2026-12-03", "notes" => "Two new prescriptions",
            "customer_id" => ann, "purpose" => "service", "priority" => "high", "is_follow_up" => true,
        };
        let id = save(&mut db, None, patch, None).unwrap().id.unwrap();
        let task = get(&db, &id, at("2026-12-03 08:00")).unwrap();
        assert_eq!((task["title"].as_str(), task["customer"].as_str()), (Some("Review"), Some("Ann")));
        assert_eq!(
            (task["notes"].as_str(), task["is_follow_up"].as_i64()),
            (Some("Two new prescriptions"), Some(1))
        );
        save(&mut db, Some(id.clone()), row! { "customer_id" => Value::Null }, Some(1)).unwrap();
        let task = get(&db, &id, at("2026-12-03 08:00")).unwrap();
        assert!(task["customer_id"].is_null() && task["customer"].is_null());
        assert_eq!(task["notes"], "Two new prescriptions");
    }

    #[test]
    fn notes_survive_a_restart() {
        use crate::vault::{crypto::Key, db};
        let dir = tempfile::tempdir().unwrap();
        let (path, key) = (dir.path().join("v.db"), Key::random());
        let mut open = db::create(&path, &key).unwrap();
        let patch = row! { "title" => "T", "due_date" => "2026-12-03", "notes" => "Kept" };
        let id = save(&mut open, None, patch, None).unwrap().id.unwrap();
        db::close(open).unwrap();
        let open = db::open(&path, &key).unwrap();
        assert_eq!(get(&open, &id, at("2026-12-03 08:00")).unwrap()["notes"], "Kept");
    }

    #[test]
    fn bad_values_name_their_field() {
        let mut db = memory();
        for (field, value) in [
            ("title", ""),
            ("due_date", "tomorrow"),
            ("due_time", "9:00"),
            ("priority", "urgent"),
            ("purpose", "sales"),
            ("customer_id", "gone"),
            ("is_follow_up", "yes"),
        ] {
            let mut patch = row! { "title" => "T", "due_date" => "2026-12-03" };
            patch.insert(field.into(), value.into());
            let error = save(&mut db, None, patch, None).unwrap_err();
            assert!(matches!(error, AppError::Invalid { field: f, .. } if f == field), "{field}");
        }
        assert!(save(&mut db, None, row! { "title" => "T" }, None).is_err());
        assert!(
            save(
                &mut db,
                None,
                row! { "title" => "T", "due_date" => "2026-12-03", "state" => "completed" },
                None
            )
            .is_err()
        );
    }

    #[test]
    fn completing_records_the_time_and_every_change_reverses() {
        let mut db = memory();
        let id = add(&mut db, "T", "2026-12-03", None);
        let ids = [id.clone()];
        let done = set_state(&mut db, &ids, "completed").unwrap().batch;
        let first = live(&db, "task", &id).unwrap();
        assert!(first["completed_at"].as_i64().unwrap() > 0);
        // Completing again must not move the time.
        set_state(&mut db, &ids, "completed").unwrap();
        assert_eq!(live(&db, "task", &id).unwrap(), first);
        undo(&mut db, &done).unwrap();
        assert!(live(&db, "task", &id).unwrap()["completed_at"].is_null());
        for state in ["cancelled", "completed", "cancelled", "open"] {
            set_state(&mut db, &ids, state).unwrap();
            let task = live(&db, "task", &id).unwrap();
            assert_eq!(task["state"], state);
            assert_eq!(task["completed_at"].is_null(), state != "completed");
        }
        assert!(set_state(&mut db, &ids, "done").is_err());
        assert!(set_state(&mut db, &[], "completed").is_err());
    }

    #[test]
    fn undo_reverses_a_change_to_twenty_tasks() {
        let mut db = memory();
        let ids: Vec<String> = (0..20).map(|n| add(&mut db, &format!("T{n}"), "2026-12-03", None)).collect();
        let batch = set_state(&mut db, &ids, "completed").unwrap().batch;
        assert_eq!(open_tasks(&db), 0);
        undo(&mut db, &batch).unwrap();
        assert_eq!(open_tasks(&db), 20);
        let batch = reschedule(&mut db, &ids, "2027-01-04").unwrap().batch;
        assert_eq!(live(&db, "task", &ids[7]).unwrap()["due_date"], "2027-01-04");
        undo(&mut db, &batch).unwrap();
        assert_eq!(live(&db, "task", &ids[7]).unwrap()["due_date"], "2026-12-03");
        let batch = delete(&mut db, &ids).unwrap().batch;
        assert!(list(&db, None, false, at("2026-12-03 08:00")).unwrap().is_empty());
        undo(&mut db, &batch).unwrap();
        assert_eq!(open_tasks(&db), 20);
    }

    #[test]
    fn due_state_follows_the_local_day_and_clock() {
        let state = |day: &str, time: Option<&str>, now: &str| {
            due(&row! { "state" => "open", "due_date" => day, "due_time" => time }, at(now))
        };
        // No time zone takes part: the same local wall clock always gives the same answer.
        for now in ["2026-12-03 00:00", "2026-12-03 12:00", "2026-12-03 23:59"] {
            assert_eq!(state("2026-12-03", None, now), Due::Today);
        }
        assert_eq!(state("2026-12-03", None, "2026-12-04 00:00"), Due::Overdue);
        assert_eq!(state("2026-12-03", Some("14:00"), "2026-12-03 14:00"), Due::Today);
        assert_eq!(state("2026-12-03", Some("14:00"), "2026-12-03 14:01"), Due::Overdue);
        assert_eq!(state("2026-12-04", None, "2026-12-03 23:59"), Due::Week);
        assert_eq!(state("2026-12-10", None, "2026-12-03 08:00"), Due::Week);
        assert_eq!(state("2026-12-11", None, "2026-12-03 08:00"), Due::Later);
    }

    #[test]
    fn two_tasks_on_one_date_keep_their_own_state() {
        let mut db = memory();
        let (a, b) = (add(&mut db, "A", "2026-12-01", None), add(&mut db, "B", "2026-12-01", None));
        set_state(&mut db, std::slice::from_ref(&a), "completed").unwrap();
        let now = at("2026-12-03 08:00");
        assert_eq!(get(&db, &a, now).unwrap()["due"], "completed");
        assert_eq!(get(&db, &b, now).unwrap()["due"], "overdue");
    }

    #[test]
    fn lists_put_overdue_and_soonest_first_and_count_the_full_set() {
        let mut db = memory();
        add(&mut db, "Later", "2027-03-01", None);
        add(&mut db, "Today", "2026-12-03", None);
        add(&mut db, "Today at 2", "2026-12-03", Some("14:00"));
        add(&mut db, "Overdue", "2026-11-30", None);
        add(&mut db, "Week", "2026-12-08", None);
        for n in 0..200 {
            add(&mut db, &format!("Far {n}"), "2027-04-01", None);
        }
        let found = list(&db, None, true, at("2026-12-03 08:00")).unwrap();
        let titles: Vec<_> = found.iter().take(5).map(|t| t["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["Overdue", "Today at 2", "Today", "Week", "Later"]);
        assert_eq!(found.iter().filter(|t| t["due"] == "later").count(), 201);
    }

    fn group(customers: &[&String], purpose: &str, channel: Option<&str>) -> Group {
        Group {
            customers: customers.iter().map(|c| c.to_string()).collect(),
            task: row! { "title" => "Invite", "due_date" => "2026-12-04", "purpose" => purpose },
            channel: channel.map(Into::into),
            source_kind: None,
            source_ref: None,
        }
    }

    #[test]
    fn a_batch_submitted_twice_leaves_one_open_task_each() {
        let mut db = memory();
        let (ann, bea) = (customer(&mut db, "Ann", Row::new()), customer(&mut db, "Bea", Row::new()));
        let mut batch = group(&[&ann, &bea, &ann], "service", None);
        let first = add_group(&mut db, &batch).unwrap();
        assert_eq!((first.created, first.left_out), (2, 0));
        batch.task.insert("title".into(), " INVITE ".into());
        let again = add_group(&mut db, &batch).unwrap();
        assert_eq!((again.created, again.left_out), (0, 2));
        assert_eq!(preview(&db, &batch).unwrap()[0].reason, Some("duplicate"));
        assert_eq!(open_tasks(&db), 2);
        // A different purpose, or a finished task, is not a duplicate.
        assert_eq!(add_group(&mut db, &group(&[&ann], "other", None)).unwrap().created, 1);
        undo(&mut db, &first.batch).unwrap();
        assert_eq!(add_group(&mut db, &batch).unwrap().created, 2);
    }

    #[test]
    fn a_source_record_is_checked_and_linked() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann", Row::new());
        let step = Batch::begin(&mut db, "Event").unwrap();
        let event = step
            .create("event", row! { "name" => "E", "kind" => "seminar", "date" => "2026-12-05" })
            .unwrap();
        step.commit(None).unwrap();
        let mut batch = group(&[&ann], "service", None);
        batch.source_kind = Some("event".into());
        batch.source_ref = Some("gone".into());
        assert!(add_group(&mut db, &batch).is_err());
        batch.source_ref = Some(event.clone());
        assert_eq!(add_group(&mut db, &batch).unwrap().created, 1);
        assert_eq!(list(&db, Some(&ann), true, at("2026-12-03 08:00")).unwrap()[0]["event_id"], event);
        // The title no longer matters, because the event is the source.
        batch.task.insert("title".into(), "Another title".into());
        assert_eq!(add_group(&mut db, &batch).unwrap().created, 0);
    }

    #[test]
    fn outreach_leaves_out_everyone_without_permission_for_the_channel() {
        let mut db = memory();
        let granted = row! { "permission" => "granted", "permission_channels" => "[\"call\"]" };
        let mut blocked = granted.clone();
        blocked.insert("do_not_contact".into(), 1.into());
        let mut refused = granted.clone();
        refused.insert("permission_refused".into(), 1.into());
        let people = [
            ("A ok", granted, None),
            ("B blocked", blocked, Some("do_not_contact")),
            ("C denied", row! { "permission" => "denied" }, Some("denied")),
            (
                "D email",
                row! { "permission" => "granted", "permission_channels" => "[\"email\"]" },
                Some("channel"),
            ),
            ("E refused", refused, Some("denied")),
            ("F unknown", Row::new(), Some("unknown")),
            ("G unverified", row! { "permission" => "unverified" }, Some("unverified")),
        ];
        let mut ids = vec![];
        for (name, consent, _) in &people {
            ids.push(customer(&mut db, name, consent.clone()));
        }
        let all: Vec<&String> = ids.iter().collect();
        assert!(preview(&db, &group(&all, "outreach", None)).is_err(), "a channel is needed");
        assert!(preview(&db, &group(&all, "outreach", Some("fax"))).is_err());
        let shown = preview(&db, &group(&all, "outreach", Some("call"))).unwrap();
        assert_eq!(shown.len(), 7);
        for (choice, (name, _, reason)) in shown.iter().zip(&people) {
            assert_eq!((&*choice.name, choice.reason, choice.included), (*name, *reason, reason.is_none()));
        }
        assert_eq!(open_tasks(&db), 0, "a preview creates nothing");
        let added = add_group(&mut db, &group(&all, "outreach", Some("call"))).unwrap();
        assert_eq!((added.created, added.left_out), (1, 6));
        // Service work warns and goes ahead.
        let shown = preview(&db, &group(&all, "service", None)).unwrap();
        assert!(shown.iter().all(|c| c.included));
        assert_eq!(shown[1].reason, Some("do_not_contact"));
    }

    #[test]
    fn a_bad_shared_field_adds_nothing() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann", Row::new());
        let mut batch = group(&[&ann], "service", None);
        batch.task.insert("due_date".into(), "".into());
        assert_eq!(
            add_group(&mut db, &batch).err(),
            Some(AppError::Invalid { field: "due_date", reason: Reason::Required })
        );
        batch = group(&[], "service", None);
        assert!(add_group(&mut db, &batch).is_err());
        assert_eq!(open_tasks(&db), 0);
    }

    #[test]
    fn reopening_into_a_duplicate_is_refused() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann", Row::new());
        let batch = group(&[&ann], "service", None);
        add_group(&mut db, &batch).unwrap();
        let first =
            list(&db, None, true, at("2026-12-03 08:00")).unwrap()[0]["id"].as_str().unwrap().to_owned();
        set_state(&mut db, std::slice::from_ref(&first), "completed").unwrap();
        add_group(&mut db, &batch).unwrap();
        assert_eq!(set_state(&mut db, &[first], "open").unwrap_err(), AppError::Conflict);
        assert_eq!(open_tasks(&db), 1);
    }
}
