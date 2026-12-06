//! Reminders on the Mac, iPhone and iPad. Every notice has fixed text, so nothing about a record leaves the
//! vault except a time.
//!
//! The app replaces the whole schedule after each change, after each unlock and after each batch it applies
//! from another device. The system keeps it while the app is locked or closed.

use std::{
    collections::BTreeSet,
    ffi::{CString, c_char},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use chrono::{DateTime, Days, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    records::{parse_date, rows, tasks},
};

// SAFETY: these match the `@_cdecl` functions in swift/shared/Reminders.swift. The text is copied before return.
unsafe extern "C" {
    fn ns_notify_start();
    fn ns_notify_state() -> i32;
    fn ns_notify_allow() -> i32;
    fn ns_notify_sync(plan: *const c_char);
}

const TITLE: &str = "Nura";
const TIMED: &str = "Something on your list is coming up.";
const DAILY: &str = "Your list for today is ready.";
const INSIGHTS: &str = crate::ai::insights::READY;
/// macOS and iOS keep at most 64 for each app. The rest leaves room for snoozed ones.
const MAX_TIMED: usize = 44;
const DAILY_DAYS: u64 = 14;
const LEADS: &[i64] = &[0, 5, 10, 15, 30, 60, 120];

static STARTED: AtomicBool = AtomicBool::new(false);
static LAST: Mutex<String> = Mutex::new(String::new());

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Prefs {
    pub tasks: bool,
    pub task_lead: i64,
    pub events: bool,
    pub event_lead: i64,
    pub daily: bool,
    pub daily_time: String,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            tasks: false,
            task_lead: 0,
            events: false,
            event_lead: 60,
            daily: false,
            daily_time: "09:00".into(),
        }
    }
}

#[derive(Serialize, PartialEq, Debug)]
struct Notice {
    /// Holds a time and nothing else.
    id: String,
    /// Local wall clock, `YYYY-MM-DDTHH:MM`.
    at: String,
    body: &'static str,
}

#[derive(Serialize, PartialEq, Debug)]
struct Plan {
    title: &'static str,
    notices: Vec<Notice>,
    /// Notices that still mean something. Any other one, snoozed or not, is removed.
    valid: BTreeSet<String>,
}

fn clock(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

fn stamp(at: NaiveDateTime) -> String {
    at.format("%Y-%m-%dT%H:%M").to_string()
}

/// Timed open tasks and planned events, each with its date and time.
const TIMED_TASKS: &str = "SELECT id, due_date AS date, due_time AS time FROM task
    WHERE state = 'open' AND due_time IS NOT NULL AND deleted_at IS NULL";
const TIMED_EVENTS: &str = "SELECT id, date, start_time AS time FROM event
    WHERE status = 'planned' AND start_time IS NOT NULL AND deleted_at IS NULL";

/// When a notice for this row goes: its day and time less the lead.
fn notice_at(row: &crate::records::Row, lead: i64) -> Option<NaiveDateTime> {
    let day = row["date"].as_str().and_then(parse_date)?;
    let time = row["time"].as_str().and_then(clock)?;
    Duration::try_minutes(lead).and_then(|l| day.and_time(time).checked_sub_signed(l))
}

/// When the reminder for one task or event goes, as the schedule plans it, or `None` when reminders of
/// its kind are off or it has no time. `kind` is `task` or `event`. The record pages and the assistant's
/// display path show it; nothing about it is sent.
pub fn next_for(db: &Connection, kind: &str, id: &str) -> Result<Option<NaiveDateTime>> {
    let prefs = load(db)?;
    let (on, sql, lead) = match kind {
        "task" => (prefs.tasks, TIMED_TASKS, prefs.task_lead),
        "event" => (prefs.events, TIMED_EVENTS, prefs.event_lead),
        _ => return invalid("kind", Reason::NotAllowed),
    };
    if !on {
        return Ok(None);
    }
    let found = rows(db, &format!("SELECT * FROM ({sql}) WHERE id = ?1"), [id])?;
    Ok(found.first().and_then(|row| notice_at(row, lead)))
}

fn plan(db: &Connection, prefs: &Prefs, now: NaiveDateTime) -> Result<Plan> {
    let mut times = BTreeSet::new();
    let mut add = |sql: &str, lead: i64| -> Result<()> {
        times.extend(rows(db, sql, [])?.iter().filter_map(|row| notice_at(row, lead)));
        Ok(())
    };
    if prefs.tasks {
        add(TIMED_TASKS, prefs.task_lead)?;
    }
    if prefs.events {
        add(TIMED_EVENTS, prefs.event_lead)?;
    }
    let mut out = Plan { title: TITLE, notices: vec![], valid: BTreeSet::new() };
    // A notice that already appeared may be snoozed, so recent ones stay valid for a week.
    for at in times.into_iter().filter(|at| *at > now - Duration::days(7)) {
        let id = format!("timed-{}", stamp(at));
        if at > now && out.notices.len() < MAX_TIMED {
            out.notices.push(Notice { id: id.clone(), at: stamp(at), body: TIMED });
        }
        out.valid.insert(id);
    }
    if prefs.daily
        && let Some(time) = clock(&prefs.daily_time)
    {
        for offset in 0..DAILY_DAYS {
            let day = now.date() + Days::new(offset);
            if !anything_due(db, day)? {
                continue;
            }
            let id = format!("daily-{day}");
            if day.and_time(time) > now {
                out.notices.push(Notice { id: id.clone(), at: stamp(day.and_time(time)), body: DAILY });
            }
            out.valid.insert(id);
        }
    }
    // The week's insights, once, when the user has reminders on: at the minute after next from when the
    // digest was written, so the notice is always at least a minute ahead while the unlock that wrote it
    // goes on to purge Trash and plan the reminders.
    if (prefs.tasks || prefs.events || prefs.daily)
        && let Some((week, made)) = crate::ai::insights::ready(db, now.date())?
        && let Some(made) = DateTime::from_timestamp(made, 0)
    {
        let made = made.with_timezone(&Local).naive_local();
        let at = made.with_second(0).unwrap_or(made) + Duration::minutes(2);
        let id = format!("insights-{week}");
        if at > now {
            out.notices.push(Notice { id: id.clone(), at: stamp(at), body: INSIGHTS });
        }
        if at > now - Duration::days(7) {
            out.valid.insert(id);
        }
    }
    Ok(out)
}

/// Whether a task is due by then, or an event is planned that day.
fn anything_due(db: &Connection, day: NaiveDate) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM task WHERE state = 'open' AND deleted_at IS NULL AND due_date <= ?1)
             OR EXISTS (SELECT 1 FROM event WHERE status = 'planned' AND deleted_at IS NULL AND date = ?1)",
        [day.to_string()],
        |r| r.get(0),
    )?)
}

/// The saved reminder settings, for `app_status(reminders)`.
pub fn prefs(db: &Connection) -> Result<Prefs> {
    load(db)
}

/// Whether the plan for now leaves timed reminders out, because more are due than the system keeps.
pub fn capped(db: &Connection, now: NaiveDateTime) -> Result<bool> {
    let prefs = load(db)?;
    let plan = plan(db, &prefs, now)?;
    Ok(plan.notices.iter().filter(|n| n.body == TIMED).count() >= MAX_TIMED)
}

/// What the system allows: `unavailable`, `ask`, `denied` or `allowed`. Asks Swift, which answers at once
/// for a state already known.
pub fn permission() -> &'static str {
    state(unsafe { ns_notify_state() })
}

fn load(db: &Connection) -> Result<Prefs> {
    let text: Option<String> =
        db.query_row("SELECT value FROM setting WHERE name = 'reminders'", [], |r| r.get(0)).optional()?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

fn store(db: &Connection, prefs: &Prefs) -> Result<()> {
    if prefs.daily_time.len() != 5 || clock(&prefs.daily_time).is_none() {
        return invalid("daily_time", Reason::Format);
    }
    for (field, lead) in [("task_lead", prefs.task_lead), ("event_lead", prefs.event_lead)] {
        if !LEADS.contains(&lead) {
            return invalid(field, Reason::NotAllowed);
        }
    }
    let text = serde_json::to_string(prefs).map_err(|_| AppError::Storage)?;
    db.execute(
        "INSERT INTO setting VALUES ('reminders', ?1) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
        [text],
    )?;
    Ok(())
}

/// Call once from `setup`, so a snooze works even when macOS opened the app for it.
pub fn start() {
    STARTED.store(true, Ordering::SeqCst);
    unsafe { ns_notify_start() }
}

#[cfg(test)]
thread_local! {
    /// Plans this test thread would have handed to the system, when it listens for them.
    pub static HEARD: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// Matches the device's schedule to the open vault. A problem here never fails the change that caused it.
/// Every device runs this after an unlock and after it applies changes from another device, so a reminder
/// set on the Mac reaches an iPhone at its next unlock (owner decision 7).
pub fn sync(db: &Connection, force: bool) {
    #[cfg(test)]
    if HEARD.with(|h| h.borrow().is_some()) {
        if let Ok(text) = load(db)
            .and_then(|prefs| plan(db, &prefs, tasks::local_now()))
            .map(|p| serde_json::to_string(&p).unwrap_or_default())
        {
            HEARD.with(|h| h.borrow_mut().as_mut().map(|all| all.push(text)));
        }
        return;
    }
    if !STARTED.load(Ordering::SeqCst) {
        return;
    }
    let Ok(plan) = load(db).and_then(|prefs| plan(db, &prefs, tasks::local_now())) else { return };
    let Ok(text) = serde_json::to_string(&plan) else { return };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if !force && *last == text {
        return;
    }
    let Ok(native) = CString::new(text.as_str()) else { return };
    // Returns at once. Swift does the work on its own queue.
    unsafe { ns_notify_sync(native.as_ptr()) }
    *last = text;
}

#[derive(Serialize)]
pub struct Reminders {
    /// `unavailable`, `ask`, `denied` or `allowed`.
    state: &'static str,
    prefs: Prefs,
}

fn state(code: i32) -> &'static str {
    match code {
        1 => "ask",
        2 => "denied",
        3 => "allowed",
        _ => "unavailable",
    }
}

async fn native(work: fn() -> i32) -> Result<&'static str> {
    // macOS may wait for the user here, so this holds neither the vault nor the interface thread.
    tauri::async_runtime::spawn_blocking(move || state(work())).await.map_err(|_| AppError::Storage)
}

#[tauri::command]
pub async fn reminder_status(shared: App<'_>) -> Result<Reminders> {
    let state = native(|| unsafe { ns_notify_state() }).await?;
    let prefs = read(&shared, |db| {
        // The user may have changed permission in System Settings.
        sync(db, true);
        load(db)
    })
    .await?;
    Ok(Reminders { state, prefs })
}

#[tauri::command]
pub async fn reminder_save(shared: App<'_>, prefs: Prefs) -> Result<()> {
    write(&shared, move |db| store(db, &prefs)).await
}

#[tauri::command]
pub async fn reminder_allow(shared: App<'_>) -> Result<&'static str> {
    read(&shared, |_| Ok(())).await?;
    let state = native(|| unsafe { ns_notify_allow() }).await?;
    read(&shared, |db| {
        sync(db, true);
        Ok(())
    })
    .await?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{Batch, Row},
        row,
        vault::db::memory,
    };

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    fn add(db: &mut Connection, table: &str, row: Row) -> String {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create(table, row).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn timed(db: &mut Connection, day: &str, time: Option<&str>) -> String {
        add(db, "task", row! { "title" => "Wilhelmina Quill", "due_date" => day, "due_time" => time })
    }

    fn all() -> Prefs {
        Prefs { tasks: true, events: true, daily: true, ..Prefs::default() }
    }

    fn ids(plan: &Plan) -> Vec<&str> {
        plan.notices.iter().map(|n| n.id.as_str()).collect()
    }

    const NOW: &str = "2026-12-03 08:00";

    #[test]
    fn notice_text_is_fixed_and_holds_no_count_or_record() {
        let mut db = memory();
        let id = timed(&mut db, "2026-12-03", Some("14:00"));
        let text = serde_json::to_string(&plan(&db, &all(), at(NOW)).unwrap()).unwrap();
        assert!(!text.contains("Wilhelmina") && !text.contains(&id));
        for body in [TITLE, TIMED, DAILY, INSIGHTS] {
            assert!(!body.chars().any(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn the_weekly_insights_notice_has_fixed_text_and_only_comes_with_reminders_on() {
        assert_eq!(INSIGHTS, "Nura's weekly insights are ready.");
        let mut db = memory();
        let today = tasks::local_now().date();
        let week = crate::ai::insights::week_of(crate::ai::agg::week_cut(today));
        let before = tasks::local_now() - Duration::hours(1);
        let insights = |db: &Connection, prefs: &Prefs| -> Vec<String> {
            let plan = plan(db, prefs, before).unwrap();
            plan.notices.iter().filter(|n| n.body == INSIGHTS).map(|n| n.id.clone()).collect()
        };
        let finding = serde_json::json!([{ "id": "turning_sixty_five", "text": "Wilhelmina Quill" }]);
        let batch = Batch::begin(&mut db, "Nura's week").unwrap();
        crate::records::assistant::add_digest(&batch, &week, &finding).unwrap();
        batch.commit(None).unwrap();
        assert_eq!(insights(&db, &all()), [format!("insights-{week}")]);
        let text = serde_json::to_string(&plan(&db, &all(), before).unwrap()).unwrap();
        assert!(!text.contains("Wilhelmina"));
        assert!(insights(&db, &Prefs::default()).is_empty(), "reminders off");
        crate::ai::insights::set_on(&db, false).unwrap();
        assert!(insights(&db, &all()).is_empty(), "insights off");
    }

    #[test]
    fn the_weekly_insights_notice_is_still_ahead_a_minute_after_the_digest() {
        let mut db = memory();
        let week = crate::ai::insights::week_of(crate::ai::agg::week_cut(tasks::local_now().date()));
        let batch = Batch::begin(&mut db, "Nura's week").unwrap();
        let finding = serde_json::json!([{ "id": "calendar" }]);
        crate::records::assistant::add_digest(&batch, &week, &finding).unwrap();
        batch.commit(None).unwrap();
        // An unlock that takes 59 seconds between writing the digest and planning still schedules it.
        let later = tasks::local_now() + Duration::seconds(59);
        let plan = plan(&db, &all(), later).unwrap();
        let at: Vec<&str> =
            plan.notices.iter().filter(|n| n.body == INSIGHTS).map(|n| n.at.as_str()).collect();
        assert_eq!(at.len(), 1, "{:?}", plan.notices);
        assert!(at[0] > stamp(later).as_str());
    }

    #[test]
    fn only_open_timed_work_ahead_is_scheduled() {
        let mut db = memory();
        let call = timed(&mut db, "2026-12-03", Some("14:00"));
        timed(&mut db, "2026-12-03", Some("07:00"));
        timed(&mut db, "2026-12-04", None);
        let event =
            row! { "name" => "E", "kind" => "seminar", "date" => "2026-12-05", "start_time" => "10:00" };
        let event = add(&mut db, "event", event);
        let prefs = Prefs { daily: false, ..all() };
        assert_eq!(
            ids(&plan(&db, &prefs, at(NOW)).unwrap()),
            ["timed-2026-12-03T14:00", "timed-2026-12-05T09:00"]
        );
        tasks::set_state(&mut db, std::slice::from_ref(&call), "completed").unwrap();
        let batch = Batch::begin(&mut db, "Cancel").unwrap();
        batch.update("event", &event, &row! { "status" => "cancelled" }, None).unwrap();
        batch.commit(None).unwrap();
        let after = plan(&db, &prefs, at(NOW)).unwrap();
        assert!(after.notices.is_empty(), "completed and cancelled work leaves the schedule");
        assert!(!after.valid.contains("timed-2026-12-03T14:00"));
        tasks::set_state(&mut db, std::slice::from_ref(&call), "open").unwrap();
        assert_eq!(ids(&plan(&db, &prefs, at(NOW)).unwrap()).len(), 1);
        tasks::delete(&mut db, &[call]).unwrap();
        assert!(plan(&db, &prefs, at(NOW)).unwrap().notices.is_empty(), "Trash removes reminders");
    }

    #[test]
    fn a_snoozed_notice_stays_valid_until_its_task_is_done_or_moved() {
        let mut db = memory();
        let id = timed(&mut db, "2026-12-03", Some("07:00"));
        let valid =
            |db: &Connection| plan(db, &all(), at(NOW)).unwrap().valid.contains("timed-2026-12-03T07:00");
        assert!(valid(&db));
        tasks::reschedule(&mut db, std::slice::from_ref(&id), "2026-12-09").unwrap();
        assert!(!valid(&db));
        tasks::reschedule(&mut db, std::slice::from_ref(&id), "2026-12-03").unwrap();
        tasks::set_state(&mut db, &[id], "completed").unwrap();
        assert!(!valid(&db));
    }

    #[test]
    fn the_daily_notice_appears_only_on_days_with_something_due() {
        let mut db = memory();
        let prefs = Prefs { tasks: false, events: false, ..all() };
        assert!(plan(&db, &prefs, at(NOW)).unwrap().notices.is_empty());
        let event = row! { "name" => "E", "kind" => "seminar", "date" => "2026-12-05" };
        add(&mut db, "event", event);
        assert_eq!(ids(&plan(&db, &prefs, at(NOW)).unwrap()), ["daily-2026-12-05"]);
        let id = timed(&mut db, "2026-12-02", None);
        let every = plan(&db, &prefs, at(NOW)).unwrap();
        assert_eq!((every.notices.len(), &*every.notices[0].at), (14, "2026-12-03T09:00"));
        // Today's has appeared, and may be snoozed.
        let later = plan(&db, &prefs, at("2026-12-03 09:30")).unwrap();
        assert_eq!(ids(&later)[0], "daily-2026-12-04");
        assert!(later.valid.contains("daily-2026-12-03"));
        tasks::set_state(&mut db, &[id], "completed").unwrap();
        assert!(!plan(&db, &prefs, at("2026-12-03 09:30")).unwrap().valid.contains("daily-2026-12-03"));
    }

    #[test]
    fn the_schedule_fits_the_system_limit_and_off_means_empty() {
        let mut db = memory();
        for minute in 0..60 {
            timed(&mut db, "2026-12-04", Some(&format!("10:{minute:02}")));
            timed(&mut db, "2026-12-04", Some(&format!("10:{minute:02}")));
        }
        let full = plan(&db, &all(), at(NOW)).unwrap();
        assert!(full.notices.len() <= 58);
        assert_eq!(full.notices[0].id, "timed-2026-12-04T10:00");
        let unique: BTreeSet<_> = ids(&full).into_iter().collect();
        assert_eq!(unique.len(), full.notices.len(), "one minute makes one notice");
        let off = plan(&db, &Prefs::default(), at(NOW)).unwrap();
        assert!(off.notices.is_empty() && off.valid.is_empty());
    }

    #[test]
    fn preferences_are_checked_and_kept() {
        let db = memory();
        assert_eq!(load(&db).unwrap(), Prefs::default());
        let bad = |prefs| store(&db, &prefs).unwrap_err();
        assert!(matches!(
            bad(Prefs { daily_time: "9:00".into(), ..all() }),
            AppError::Invalid { field: "daily_time", .. }
        ));
        assert!(matches!(bad(Prefs { task_lead: 7, ..all() }), AppError::Invalid { field: "task_lead", .. }));
        store(&db, &all()).unwrap();
        assert_eq!(load(&db).unwrap(), all());
    }

    #[test]
    fn an_unbundled_binary_reports_unavailable_without_crashing() {
        assert_eq!(state(unsafe { ns_notify_state() }), "unavailable");
        assert_eq!(state(unsafe { ns_notify_allow() }), "unavailable");
        let empty = c"{\"title\":\"\",\"notices\":[],\"valid\":[]}";
        unsafe {
            ns_notify_start();
            ns_notify_sync(empty.as_ptr());
        }
        // Without `start`, a change in a test or a tool never reaches macOS.
        sync(&memory(), true);
    }
}
