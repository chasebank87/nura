//! What the customer page reads from other tables, and the dated timeline.

use chrono::{Local, TimeZone};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{Row, live, rows, today};
use crate::{
    app::{App, read},
    error::Result,
};

#[derive(Serialize, Default, Debug)]
pub struct Related {
    policies: Vec<Row>,
    tasks: Vec<Row>,
    documents: Vec<Row>,
    events: Vec<Row>,
}

/// Where a policy stands today: pending, scheduled, in_force, undated, cancelled or ended.
fn standing(p: &Row, day: &str) -> &'static str {
    let (start, end) = (p["effective_date"].as_str(), p["end_date"].as_str());
    let active = p["status"] == "active";
    match p["status"].as_str() {
        Some("pending") => "pending",
        _ if active && start.is_none() => "undated",
        _ if active && start > Some(day) => "scheduled",
        status if p["ever_active"] == 1 && start.is_some_and(|s| s <= day) => match end {
            Some(end) if end >= day => "in_force",
            Some(_) if status == Some("cancelled") => "cancelled",
            Some(_) => "ended",
            None if active => "in_force",
            None if status == Some("cancelled") => "cancelled",
            None => "ended",
        },
        Some("cancelled") => "cancelled",
        _ => "ended",
    }
}

pub fn related(db: &Connection, id: &str) -> Result<Related> {
    live(db, "customer", id)?;
    let day = today().to_string();
    let mut policies = rows(
        db,
        "SELECT id, plan_name, plan_type, carrier, plan_year, status, ever_active, sale_date, effective_date, end_date, policy_number,
            (SELECT r.amount FROM policy_residual r WHERE r.policy_id = p.id AND r.deleted_at IS NULL AND r.from_month <= ?2
                ORDER BY r.from_month DESC LIMIT 1) AS residual
         FROM policy p WHERE customer_id = ?1 AND deleted_at IS NULL
         ORDER BY coalesce(effective_date, sale_date, '9999') DESC, created_at DESC",
        [id, &day[..7]],
    )?;
    for p in &mut policies {
        let state = standing(p, &day);
        p.insert("standing".into(), state.into());
    }
    Ok(Related {
        policies,
        tasks: rows(
            db,
            "SELECT id, title, due_date, due_time, priority, purpose, state, completed_at, is_follow_up FROM task
             WHERE customer_id = ?1 AND deleted_at IS NULL
             ORDER BY state <> 'open', CASE WHEN state = 'open' THEN due_date END, due_date DESC, due_time",
            [id],
        )?,
        documents: rows(
            db,
            "SELECT d.id, d.name, d.category, v.size, l.created_at AS linked_at,
                EXISTS (SELECT 1 FROM appointment_proof p WHERE p.document_id = d.id AND p.customer_id = ?1 AND p.deleted_at IS NULL) AS is_proof
             FROM document_link l JOIN document d ON d.id = l.document_id AND d.deleted_at IS NULL
             LEFT JOIN document_version v ON v.id = d.current_version_id
             WHERE l.kind = 'customer' AND l.record_id = ?1 AND l.deleted_at IS NULL ORDER BY d.name COLLATE NOCASE",
            [id],
        )?,
        events: rows(
            db,
            "SELECT e.id, e.name, e.date, e.start_time, e.status, a.attended, a.registered, a.role
             FROM event_attendee a JOIN event e ON e.id = a.event_id AND e.deleted_at IS NULL
             WHERE a.customer_id = ?1 AND a.deleted_at IS NULL ORDER BY e.date DESC",
            [id],
        )?,
    })
}

#[derive(Serialize, Debug)]
pub struct Entry {
    kind: &'static str,
    /// Local calendar day, or null when it was never recorded.
    date: Option<String>,
    time: Option<String>,
    title: String,
    detail: Option<String>,
    href: Option<String>,
}

fn text(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

fn maybe(row: &Row, field: &str) -> Option<String> {
    row[field].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// An instant as the user's local day and time. Zero and null are unknown.
fn moment(value: &Value) -> (Option<String>, Option<String>) {
    match value.as_i64().filter(|at| *at > 0).and_then(|at| Local.timestamp_opt(at, 0).single()) {
        Some(at) => (Some(at.format("%Y-%m-%d").to_string()), Some(at.format("%H:%M").to_string())),
        None => (None, None),
    }
}

fn status_name(value: &str) -> &'static str {
    match value {
        "lead" => "Lead",
        "prospect" => "Prospect",
        "client" => "Client",
        _ => "Inactive",
    }
}

fn field_name(field: &str) -> Option<&'static str> {
    Some(match field {
        "name" => "name",
        "email" => "email",
        "phone" => "phone",
        "address" => "address",
        "zip" => "ZIP",
        "county_fips" => "county",
        "birth_date" => "birth date",
        "member_id" => "member ID",
        "current_coverage" => "current coverage",
        "notes" => "notes",
        "join_date" => "join date",
        "ssn" => "Social Security number",
        "medicare_id" => "Medicare ID",
        "status_pinned" => "status pin",
        // Status and permission have their own entries, and the rest is bookkeeping.
        _ => return None,
    })
}

pub fn timeline(db: &Connection, id: &str) -> Result<Vec<Entry>> {
    let linked = related(db, id)?;
    let mut out = vec![];
    let mut add =
        |kind, when: (Option<String>, Option<String>), title: String, detail, href: Option<String>| {
            out.push(Entry { kind, date: when.0, time: when.1, title, detail, href });
        };
    for r in rows(
        db,
        "SELECT t.name, a.date, a.time, a.notes FROM activity a JOIN activity_type t ON t.id = a.type_id
         WHERE a.customer_id = ?1 AND a.deleted_at IS NULL",
        [id],
    )? {
        add("contact", (maybe(&r, "date"), maybe(&r, "time")), text(&r, "name"), maybe(&r, "notes"), None);
    }
    for r in rows(
        db,
        "SELECT id, plan_name, carrier, sale_date, created_at FROM policy WHERE customer_id = ?1 AND deleted_at IS NULL",
        [id],
    )? {
        let sold = maybe(&r, "sale_date");
        let (title, when) = match sold {
            Some(day) => ("Policy sold", (Some(day), None)),
            None => ("Policy added", moment(&r["created_at"])),
        };
        let detail = format!("{}, {}", text(&r, "plan_name"), text(&r, "carrier"));
        add("policies", when, title.into(), Some(detail), Some(format!("/policies/{}", text(&r, "id"))));
    }
    for r in rows(
        db,
        "SELECT p.id, p.plan_name, h.new_status, h.effective_on, h.reason, h.recorded_at FROM policy_history h
         JOIN policy p ON p.id = h.policy_id AND p.deleted_at IS NULL
         WHERE p.customer_id = ?1 AND h.deleted_at IS NULL AND h.old_status IS NOT NULL",
        [id],
    )? {
        let when = match maybe(&r, "effective_on") {
            Some(day) => (Some(day), None),
            None => moment(&r["recorded_at"]),
        };
        let detail = match maybe(&r, "reason") {
            Some(reason) => format!("{}. {reason}", text(&r, "plan_name")),
            None => text(&r, "plan_name"),
        };
        let title = format!("Policy {}", text(&r, "new_status"));
        add("policies", when, title, Some(detail), Some(format!("/policies/{}", text(&r, "id"))));
    }
    for r in rows(
        db,
        "SELECT id, title, state, completed_at, created_at FROM task WHERE customer_id = ?1 AND deleted_at IS NULL",
        [id],
    )? {
        let href = Some(format!("/tasks/{}", text(&r, "id")));
        add("tasks", moment(&r["created_at"]), "Task added".into(), maybe(&r, "title"), href.clone());
        if r["state"] == "completed" {
            add("tasks", moment(&r["completed_at"]), "Task completed".into(), maybe(&r, "title"), href);
        }
    }
    for r in &linked.documents {
        let href = Some(format!("/documents/{}", text(r, "id")));
        add("documents", moment(&r["linked_at"]), "Document added".into(), maybe(r, "name"), href);
    }
    for r in &linked.events {
        let title = match r["attended"].as_i64() {
            Some(1) => "Attended event",
            Some(_) => "Did not attend event",
            None if r["registered"] == 1 => "Registered for event",
            None => "Listed for event",
        };
        add(
            "events",
            (maybe(r, "date"), maybe(r, "start_time")),
            title.into(),
            maybe(r, "name"),
            Some(format!("/events/{}", text(r, "id"))),
        );
    }
    for r in rows(
        db,
        "SELECT old_status, new_status, entered_at, reason, automatic FROM status_history
         WHERE customer_id = ?1 AND deleted_at IS NULL",
        [id],
    )? {
        let name = status_name(r["new_status"].as_str().unwrap_or_default());
        let title = match r["old_status"].as_str() {
            None => format!("Started as {name}"),
            Some(old) => format!("Status changed from {} to {name}", status_name(old)),
        };
        let detail = maybe(&r, "reason").or((r["automatic"] == 1).then(|| "Automatic".to_owned()));
        add("changes", moment(&r["entered_at"]), title, detail, None);
    }
    for r in rows(
        db,
        "SELECT permission, refused, channels, source, do_not_contact, entered_at FROM consent_history
         WHERE customer_id = ?1 AND deleted_at IS NULL",
        [id],
    )? {
        let list: Vec<String> =
            r["channels"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        let mut title = match r["permission"].as_str() {
            Some("granted") => format!("Permission granted for {}", list.join(", ")),
            Some("denied") if r["refused"] == 1 => "Permission refused, not verified".into(),
            Some("denied") => "Permission denied".into(),
            Some("unverified") => "Permission not verified".into(),
            _ => "Permission unknown".to_owned(),
        };
        if r["do_not_contact"] == 1 {
            title.push_str(", Do Not Contact on");
        }
        add("contact", moment(&r["entered_at"]), title, maybe(&r, "source"), None);
    }
    for r in rows(
        db,
        "SELECT p.date, d.name FROM appointment_proof p LEFT JOIN document d ON d.id = p.document_id AND d.deleted_at IS NULL
         WHERE p.customer_id = ?1 AND p.deleted_at IS NULL",
        [id],
    )? {
        add("contact", (maybe(&r, "date"), None), "Proof of Appointment".into(), maybe(&r, "name"), None);
    }
    for r in rows(
        db,
        "SELECT at, label, fields FROM change WHERE tbl = 'customer' AND row_id = ?1 AND action = 'update' AND undone = 0",
        [id],
    )? {
        let fields: Vec<String> =
            r["fields"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        let names: Vec<&str> = fields.iter().filter_map(|f| field_name(f)).collect();
        if !names.is_empty() {
            add(
                "changes",
                moment(&r["at"]),
                text(&r, "label"),
                Some(format!("Changed {}", names.join(", "))),
                None,
            );
        }
    }
    // Newest first. Entries with no recorded date go last.
    out.sort_by(|a, b| (&b.date, &b.time).cmp(&(&a.date, &a.time)));
    Ok(out)
}

#[tauri::command]
pub async fn customer_related(shared: App<'_>, id: String) -> Result<Related> {
    read(&shared, move |db| related(db, &id)).await
}

#[tauri::command]
pub async fn customer_timeline(shared: App<'_>, id: String) -> Result<Vec<Entry>> {
    read(&shared, move |db| timeline(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{Batch, customers},
        row,
        vault::db::memory,
    };

    #[test]
    fn one_timeline_has_every_kind_with_the_newest_first() {
        let mut db = memory();
        let id = customers::save(&mut db, None, row! { "name" => "Ann" }, None, None).unwrap().id.unwrap();
        customers::save(&mut db, Some(id.clone()), row! { "phone" => "555-010-0100" }, None, None).unwrap();
        let batch = Batch::begin(&mut db, "Seed").unwrap();
        let mk = |table: &str, row: Row| batch.create(table, row).unwrap();
        mk(
            "activity",
            row! { "type_id" => "at-call", "date" => "2020-05-01", "time" => "09:00", "notes" => "early", "customer_id" => id },
        );
        mk(
            "activity",
            row! { "type_id" => "at-call", "date" => "2020-05-01", "time" => "15:00", "notes" => "late", "customer_id" => id },
        );
        mk(
            "policy",
            row! { "customer_id" => id, "plan_name" => "P", "plan_type" => "T", "carrier" => "C", "sale_date" => "2020-06-01" },
        );
        mk(
            "task",
            row! { "title" => "t", "due_date" => "2020-01-01", "customer_id" => id, "state" => "completed" },
        );
        let event = mk("event", row! { "name" => "Fair", "kind" => "seminar", "date" => "2020-07-01" });
        mk(
            "event_attendee",
            row! { "event_id" => event, "customer_id" => id, "name" => "Ann", "attended" => 1 },
        );
        let document = mk("document", row! { "name" => "Rx.pdf" });
        mk("document_link", row! { "document_id" => document, "kind" => "customer", "record_id" => id });
        mk("appointment_proof", row! { "customer_id" => id });
        batch.commit(None).unwrap();
        let all = timeline(&db, &id).unwrap();
        for kind in ["contact", "policies", "tasks", "documents", "events", "changes"] {
            assert!(all.iter().any(|e| e.kind == kind), "{kind}");
        }
        let dates: Vec<_> = all.iter().filter_map(|e| e.date.clone()).collect();
        assert!(dates.windows(2).all(|w| w[0] >= w[1]));
        let calls: Vec<_> =
            all.iter().filter(|e| e.title == "Call").map(|e| e.detail.clone().unwrap()).collect();
        assert_eq!(calls, ["late", "early"]);
        assert!(all.iter().any(|e| e.detail.as_deref() == Some("Changed phone")));
        // Unknown dates stay unknown and come last.
        let last: Vec<_> = all.iter().rev().take(2).map(|e| (e.title.as_str(), e.date.is_none())).collect();
        assert!(last.contains(&("Task completed", true)) && last.contains(&("Proof of Appointment", true)));
    }

    #[test]
    fn tabs_read_only_live_rows_and_use_the_residual_for_this_month() {
        let mut db = memory();
        let id = customers::save(&mut db, None, row! { "name" => "Ann" }, None, None).unwrap().id.unwrap();
        let batch = Batch::begin(&mut db, "Seed").unwrap();
        let policy = batch
            .create(
                "policy",
                row! { "customer_id" => id, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                "status" => "active", "ever_active" => 1, "effective_date" => "2020-01-01" },
            )
            .unwrap();
        for (month, amount) in [("0000-00", 1000), ("2020-02", 1200), ("9999-01", 9900)] {
            batch
                .create(
                    "policy_residual",
                    row! { "policy_id" => policy, "from_month" => month, "amount" => amount },
                )
                .unwrap();
        }
        let task = batch
            .create("task", row! { "title" => "t", "due_date" => "2020-01-01", "customer_id" => id })
            .unwrap();
        batch.trash("task", &task).unwrap();
        batch.commit(None).unwrap();
        let found = related(&db, &id).unwrap();
        assert_eq!(found.policies[0]["residual"], 1200);
        assert_eq!(found.policies[0]["standing"], "in_force");
        assert!(found.tasks.is_empty());
        customers::delete(&mut db, &id).unwrap();
        assert!(related(&db, &id).is_err());
    }

    #[test]
    fn standing_follows_dates() {
        let p = |status: &str, ever: i64, start: Option<&str>, end: Option<&str>| {
            standing(
                &row! { "status" => status, "ever_active" => ever, "effective_date" => start, "end_date" => end },
                "2026-06-15",
            )
        };
        assert_eq!(p("pending", 0, Some("2026-01-01"), None), "pending");
        assert_eq!(p("active", 1, None, None), "undated");
        assert_eq!(p("active", 1, Some("2026-07-01"), None), "scheduled");
        assert_eq!(p("cancelled", 1, Some("2026-01-01"), Some("2026-06-15")), "in_force");
        assert_eq!(p("cancelled", 1, Some("2026-01-01"), Some("2026-06-14")), "cancelled");
        assert_eq!(p("active", 1, Some("2026-01-01"), Some("2026-06-14")), "ended");
        assert_eq!(p("cancelled", 0, Some("2026-01-01"), None), "cancelled");
    }
}
