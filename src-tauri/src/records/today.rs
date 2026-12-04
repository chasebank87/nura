//! What needs attention now. Every figure here is a count of stored records.

use chrono::{DateTime, Local, NaiveDateTime};
use rusqlite::Connection;
use serde::Serialize;

use super::{Row, count, rows, tasks};
use crate::{
    app::{App, read},
    error::Result,
};

#[derive(Serialize)]
pub struct Today {
    date: String,
    /// Open tasks that are overdue or due today, soonest first.
    needs_you: Vec<Row>,
    overdue: usize,
    /// Tasks completed on this local day.
    done: usize,
    /// Open follow-ups in the next 7 days.
    follow_ups: Vec<Row>,
    /// Events today and in the next 14 days.
    events: Vec<Row>,
    /// A few records to review of each kind, with the full count.
    review: Vec<Review>,
}

#[derive(Serialize)]
pub struct Review {
    kind: &'static str,
    reason: &'static str,
    count: u64,
    first: Vec<Row>,
}

/// (kind, reason, columns, table and condition)
const REVIEWS: &[(&str, &str, &str, &str)] = &[
    (
        "policy",
        "no_effective_date",
        "p.id, p.plan_name || ', ' || c.name AS name",
        "policy p JOIN customer c ON c.id = p.customer_id
         WHERE p.deleted_at IS NULL AND p.status = 'active' AND p.effective_date IS NULL",
    ),
    ("customer", "review", "id, name", "customer WHERE deleted_at IS NULL AND review <> '[]'"),
    (
        "policy",
        "review",
        "p.id, p.plan_name || ', ' || c.name AS name",
        "policy p JOIN customer c ON c.id = p.customer_id WHERE p.deleted_at IS NULL AND p.review <> '[]'
         AND NOT (p.status = 'active' AND p.effective_date IS NULL)",
    ),
    ("plan", "review", "id, name", "plan WHERE deleted_at IS NULL AND review <> '[]'"),
    ("event", "review", "id, name", "event WHERE deleted_at IS NULL AND review <> '[]'"),
];

pub fn get(db: &Connection, now: NaiveDateTime) -> Result<Today> {
    let today = now.date();
    let mut needs_you = vec![];
    let mut follow_ups = vec![];
    let mut overdue = 0;
    for task in tasks::list(db, None, true, now)? {
        match tasks::due(&task, now) {
            tasks::Due::Overdue => {
                overdue += 1;
                needs_you.push(task);
            }
            tasks::Due::Today => needs_you.push(task),
            tasks::Due::Week if task["is_follow_up"] == 1 => follow_ups.push(task),
            _ => {}
        }
    }
    // Overdue first, even when an untimed task from this morning sorts before a late timed one.
    needs_you.sort_by_key(|t| tasks::due(t, now) != tasks::Due::Overdue);
    let done = rows(
        db,
        "SELECT completed_at FROM task WHERE deleted_at IS NULL AND state = 'completed' AND completed_at IS NOT NULL
         ORDER BY completed_at DESC LIMIT 5000",
        [],
    )?
    .iter()
    .filter_map(|t| DateTime::from_timestamp(t["completed_at"].as_i64()?, 0))
    .filter(|at| at.with_timezone(&Local).date_naive() == today)
    .count();
    let until = (today + chrono::Days::new(14)).to_string();
    let events = rows(
        db,
        "SELECT e.id, e.name, e.date, e.start_time, e.end_time, e.location, e.status,
            (SELECT count(*) FROM event_attendee a WHERE a.event_id = e.id AND a.registered = 1 AND a.deleted_at IS NULL) AS registered,
            e.capacity
         FROM event e WHERE e.deleted_at IS NULL AND e.status IN ('planned', 'in_progress') AND e.date BETWEEN ?1 AND ?2
         ORDER BY e.date, e.start_time IS NULL, e.start_time",
        [today.to_string(), until],
    )?;
    let mut review = vec![];
    for (kind, reason, columns, from) in REVIEWS {
        let total = count(db, &format!("SELECT count(*) FROM {from}"), [])?;
        if total > 0 {
            let first = rows(db, &format!("SELECT {columns} FROM {from} ORDER BY name LIMIT 3"), [])?;
            review.push(Review { kind, reason, count: total, first });
        }
    }
    Ok(Today { date: today.to_string(), needs_you, overdue, done, follow_ups, events, review })
}

#[tauri::command]
pub async fn today_get(shared: App<'_>) -> Result<Today> {
    read(&shared, |db| get(db, tasks::local_now())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{Batch, undo},
        row,
        vault::db::memory,
    };
    use chrono::Days;

    fn add(db: &mut Connection, table: &str, row: Row) -> String {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create(table, row).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn day(offset: i64) -> String {
        let today = crate::records::today();
        let n = Days::new(offset.unsigned_abs());
        (if offset < 0 { today - n } else { today + n }).to_string()
    }

    fn noon() -> NaiveDateTime {
        crate::records::today().and_hms_opt(12, 0, 0).unwrap()
    }

    #[test]
    fn completing_a_task_moves_it_out_and_undo_brings_it_back() {
        let mut db = memory();
        add(&mut db, "task", row! { "title" => "Untimed", "due_date" => day(0) });
        add(&mut db, "task", row! { "title" => "Morning", "due_date" => day(0), "due_time" => "09:00" });
        let old = add(&mut db, "task", row! { "title" => "Old", "due_date" => day(-2) });
        add(&mut db, "task", row! { "title" => "Soon", "due_date" => day(3), "is_follow_up" => 1 });
        add(&mut db, "task", row! { "title" => "Soon, not a follow-up", "due_date" => day(3) });
        let now = get(&db, noon()).unwrap();
        let titles: Vec<_> = now.needs_you.iter().map(|t| t["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["Old", "Morning", "Untimed"]);
        assert_eq!((now.overdue, now.done, now.follow_ups.len()), (2, 0, 1));
        let batch = tasks::set_state(&mut db, &[old], "completed").unwrap().batch;
        let now = get(&db, noon()).unwrap();
        assert_eq!((now.needs_you.len(), now.overdue, now.done), (2, 1, 1));
        undo(&mut db, &batch).unwrap();
        let now = get(&db, noon()).unwrap();
        assert_eq!((now.needs_you.len(), now.done), (3, 0));
    }

    #[test]
    fn nothing_due_has_no_figures() {
        let now = get(&memory(), noon()).unwrap();
        assert!(now.needs_you.is_empty() && now.follow_ups.is_empty());
        assert!(now.events.is_empty() && now.review.is_empty());
        assert_eq!((now.overdue, now.done), (0, 0));
    }

    #[test]
    fn events_are_upcoming_and_not_cancelled() {
        let mut db = memory();
        for (name, date, status) in [
            ("Next", day(2), "planned"),
            ("Now", day(0), "in_progress"),
            ("Off", day(2), "cancelled"),
            ("Past", day(-1), "planned"),
            ("Far", day(30), "planned"),
        ] {
            add(
                &mut db,
                "event",
                row! { "name" => name, "kind" => "seminar", "date" => date, "status" => status },
            );
        }
        let names: Vec<_> = get(&db, noon()).unwrap().events.iter().map(|e| e["name"].clone()).collect();
        assert_eq!(names, ["Now", "Next"]);
    }

    #[test]
    fn review_counts_every_record_once() {
        let mut db = memory();
        let ann = add(&mut db, "customer", row! { "name" => "Ann", "review" => "[\"permission\"]" });
        for n in 0..5 {
            let policy = row! {
                "customer_id" => ann, "plan_name" => format!("P{n}"), "plan_type" => "T", "carrier" => "C",
                "status" => "active", "review" => "[\"x\"]",
            };
            add(&mut db, "policy", policy);
        }
        let review = get(&db, noon()).unwrap().review;
        let seen: Vec<_> = review.iter().map(|r| (r.kind, r.reason, r.count, r.first.len())).collect();
        assert_eq!(seen, [("policy", "no_effective_date", 5, 3), ("customer", "review", 1, 1)]);
    }
}
