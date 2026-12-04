//! Policy links, the outcome, its follow-up task, and cost beside expected money.

use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{
    super::{Batch, Receipt, Row, count, date, live, money, one_of, only, policies, rows, text, today},
    COSTS, FOLLOW_UP, flag, whole,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
};

const LINK_KINDS: &[&str] = &["direct", "follow_up", "referral"];

pub fn links(db: &Connection, event: &str) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT l.*, p.plan_name, p.carrier, p.status AS policy_status, p.effective_date, p.customer_id, c.name AS customer_name,
            (SELECT o.event_id FROM event_policy o JOIN event e ON e.id = o.event_id AND e.deleted_at IS NULL
                WHERE o.policy_id = l.policy_id AND o.is_primary = 1 AND o.deleted_at IS NULL) AS primary_event_id,
            (SELECT e.name FROM event_policy o JOIN event e ON e.id = o.event_id AND e.deleted_at IS NULL
                WHERE o.policy_id = l.policy_id AND o.is_primary = 1 AND o.deleted_at IS NULL) AS primary_event
         FROM event_policy l JOIN policy p ON p.id = l.policy_id AND p.deleted_at IS NULL
         JOIN customer c ON c.id = p.customer_id
         WHERE l.event_id = ?1 AND l.deleted_at IS NULL ORDER BY c.name COLLATE NOCASE, p.plan_name",
        [event],
    )
}

/// Policies that can be linked. Those of people on the attendee list come first.
pub fn choices(db: &Connection, event: &str) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT p.id, p.plan_name, p.carrier, p.status, p.sale_date, p.effective_date, c.name AS customer_name,
            c.do_not_contact, c.permission, c.permission_refused, c.permission_channels,
            EXISTS (SELECT 1 FROM event_attendee a WHERE a.event_id = ?1 AND a.customer_id = p.customer_id
                AND a.deleted_at IS NULL) AS here,
            (SELECT e.name FROM event_policy o JOIN event e ON e.id = o.event_id AND e.deleted_at IS NULL
                WHERE o.policy_id = p.id AND o.is_primary = 1 AND o.deleted_at IS NULL) AS primary_event
         FROM policy p JOIN customer c ON c.id = p.customer_id
         WHERE p.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM event_policy l WHERE l.event_id = ?1
            AND l.policy_id = p.id AND l.deleted_at IS NULL)
         ORDER BY here DESC, c.name COLLATE NOCASE, p.sale_date DESC",
        [event],
    )
}

/// Links a policy or edits a link. A policy has one main event, and `take` moves that from another event.
pub fn link_save(
    db: &mut Connection,
    event: &str,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    take: bool,
) -> Result<Receipt> {
    let batch = Batch::begin(db, if id.is_some() { "Edit policy link" } else { "Link policy" })?;
    let id = link_in(&batch, event, id, patch, expected, take)?;
    batch.commit(Some(id))
}

/// Adds a policy that this event led to. The policy and its link are saved together or not at all.
pub fn policy_create(db: &mut Connection, event: &str, patch: Row, kind: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Add policy from event")?;
    live(&batch.tx, "event", event)?;
    let policy = policies::create_in(&batch, patch)?;
    let link = row! { "policy_id" => policy, "kind" => kind, "is_primary" => 1 };
    link_in(&batch, event, None, link, None, false)?;
    batch.commit(Some(policy))
}

fn link_in(
    batch: &Batch,
    event: &str,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
    take: bool,
) -> Result<String> {
    live(&batch.tx, "event", event)?;
    let policy = match &id {
        Some(id) => {
            let before = live(&batch.tx, "event_policy", id)?;
            if before["event_id"] != event {
                return Err(AppError::NotFound);
            }
            patch.retain(|k, v| before.get(k) != Some(v));
            only(&patch, &["kind", "is_primary", "source", "notes"])?;
            before["policy_id"].as_str().unwrap_or_default().to_owned()
        }
        None => {
            patch.entry("kind").or_insert("direct".into());
            only(&patch, &["policy_id", "kind", "is_primary", "source", "notes"])?;
            let Some(policy) = patch.get("policy_id").and_then(Value::as_str) else {
                return invalid("policy_id", Reason::Required);
            };
            policy.to_owned()
        }
    };
    live(&batch.tx, "policy", &policy)?;
    one_of(&patch, "kind", LINK_KINDS)?;
    flag(&mut patch, "is_primary")?;
    text(&mut patch, "source", 200, false)?;
    text(&mut patch, "notes", 20_000, false)?;
    if patch.get("is_primary").is_some_and(|v| v == 1) {
        for other in rows(
            &batch.tx,
            "SELECT id FROM event_policy WHERE policy_id = ?1 AND is_primary = 1 AND deleted_at IS NULL",
            [&policy],
        )? {
            if !take {
                return Err(AppError::Conflict);
            }
            let other = other["id"].as_str().unwrap_or_default();
            batch.update("event_policy", other, &row! { "is_primary" => 0 }, None)?;
        }
    }
    let id = match id {
        Some(id) => {
            batch.update("event_policy", &id, &patch, expected)?;
            id
        }
        None => {
            patch.insert("event_id".into(), event.into());
            batch.create("event_policy", patch)?
        }
    };
    Ok(id)
}

pub fn link_delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    live(db, "event_policy", id)?;
    let batch = Batch::begin(db, "Remove policy link")?;
    batch.trash("event_policy", id)?;
    batch.commit(Some(id.to_owned()))
}

/// Expected money from policies that have the event as their main one.
#[derive(Serialize, Default, Debug, PartialEq)]
pub struct Money {
    primary: u64,
    commission: i64,
    started: u64,
    commission_missing: u64,
    /// No effective date, so it can't be placed.
    commission_undated: u64,
    /// Counted with a plan type's stand-in amount.
    commission_estimated: u64,
    residual: i64,
    in_force: u64,
    residual_missing: u64,
    residual_undated: u64,
    residual_estimated: u64,
}

fn expected(db: &Connection, event: &str) -> Result<Money> {
    let ids: Vec<String> = rows(
        db,
        "SELECT p.id FROM event_policy l JOIN policy p ON p.id = l.policy_id AND p.deleted_at IS NULL
         WHERE l.event_id = ?1 AND l.is_primary = 1 AND l.deleted_at IS NULL",
        [event],
    )?
    .iter()
    .filter_map(|r| r["id"].as_str().map(str::to_owned))
    .collect();
    let policies = money::load_only(db, &ids)?;
    let day = today();
    let commission = money::commission(&policies, chrono::NaiveDate::MIN, day, day);
    let residual = money::run_rate(&policies, day);
    Ok(Money {
        primary: ids.len() as u64,
        started: (commission.policy_ids.len() + commission.missing) as u64,
        commission: commission.cents,
        commission_missing: commission.missing as u64,
        commission_undated: commission.undated as u64,
        commission_estimated: commission.estimated as u64,
        in_force: (residual.policy_ids.len() + residual.missing) as u64,
        residual: residual.cents,
        residual_missing: residual.missing as u64,
        residual_undated: residual.undated as u64,
        residual_estimated: residual.estimated as u64,
    })
}

/// Null when there is nothing to divide by, or no cost.
pub fn ratio(top: i64, bottom: i64, cost: i64) -> Option<i64> {
    (cost > 0 && bottom > 0)
        .then(|| ((i128::from(top) * 2 + i128::from(bottom)) / (i128::from(bottom) * 2)) as i64)
}

#[derive(Serialize)]
pub struct Results {
    /// Counts from the attendee list.
    counts: Row,
    outcome: Option<Row>,
    follow_up: Option<Row>,
    total_cost: i64,
    money: Money,
    cost_per_person: Option<i64>,
    cost_per_policy: Option<i64>,
    /// Expected commission in cents for each dollar of cost.
    commission_per_dollar: Option<i64>,
}

/// The event's one outcome. A vault from an early build can hold older ones beside it.
fn outcome_of(db: &Connection, event: &str) -> Result<Option<Row>> {
    let found = rows(
        db,
        "SELECT * FROM event_outcome WHERE event_id = ?1 AND deleted_at IS NULL ORDER BY created_at DESC, id",
        [event],
    )?;
    Ok(found.into_iter().next())
}

/// Counts of people who came, by their role.
fn counts(db: &Connection, event: &str) -> Result<Row> {
    let mut found = rows(
        db,
        "SELECT coalesce(sum(registered), 0) AS registered, coalesce(sum(attended), 0) AS attended,
            coalesce(sum(attended = 1 AND role = 'prospect'), 0) AS prospects,
            coalesce(sum(attended = 1 AND role = 'lead'), 0) AS leads,
            coalesce(sum(attended = 1 AND role = 'client'), 0) AS clients
         FROM event_attendee WHERE event_id = ?1 AND deleted_at IS NULL",
        [event],
    )?;
    Ok(found.remove(0))
}

pub fn get(db: &Connection, event: &Row) -> Result<Results> {
    let id = event["id"].as_str().unwrap_or_default();
    let total_cost: i64 = COSTS.iter().filter_map(|c| event[*c].as_i64()).sum();
    let counts = counts(db, id)?;
    let outcome = outcome_of(db, id)?;
    let came =
        outcome.as_ref().and_then(|o| o["attended"].as_i64()).or(counts["attended"].as_i64()).unwrap_or(0);
    let policies = count(
        db,
        "SELECT count(*) FROM event_policy l JOIN policy p ON p.id = l.policy_id AND p.deleted_at IS NULL
         WHERE l.event_id = ?1 AND l.deleted_at IS NULL",
        [id],
    )? as i64;
    let money = expected(db, id)?;
    Ok(Results {
        cost_per_person: ratio(total_cost, came, total_cost),
        cost_per_policy: ratio(total_cost, policies, total_cost),
        commission_per_dollar: ratio(money.commission * 100, total_cost, total_cost),
        follow_up: rows(db, FOLLOW_UP, [id])?.into_iter().next(),
        counts,
        outcome,
        total_cost,
        money,
    })
}

const OVERRIDES: &[&str] = &["attended", "prospects", "leads", "clients"];

/// Saves the event's one outcome. `id` is the one the user saw, or none for a first one.
pub fn outcome_save(
    db: &mut Connection,
    event: &str,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
    due: Option<String>,
) -> Result<Receipt> {
    let batch = Batch::begin(db, "Save outcome")?;
    let home = live(&batch.tx, "event", event)?;
    let current = outcome_of(&batch.tx, event)?;
    if current.as_ref().and_then(|c| c["id"].as_str()) != id.as_deref() {
        return Err(AppError::Conflict);
    }
    let before = current.unwrap_or_default();
    patch.retain(|k, v| before.get(k) != Some(v));
    only(
        &patch,
        &[
            "attended",
            "prospects",
            "leads",
            "clients",
            "override_reason",
            "rating",
            "notes",
            "follow_up",
            "follow_up_notes",
        ],
    )?;
    for field in ["attended", "prospects", "leads", "clients"] {
        whole(&patch, field, 0)?;
    }
    whole(&patch, "rating", 1)?;
    if patch.get("rating").and_then(Value::as_i64).is_some_and(|n| n > 5) {
        return invalid("rating", Reason::NotAllowed);
    }
    text(&mut patch, "override_reason", 2_000, false)?;
    text(&mut patch, "notes", 20_000, false)?;
    text(&mut patch, "follow_up_notes", 20_000, false)?;
    flag(&mut patch, "follow_up")?;
    let after =
        |field: &str| patch.get(field).or_else(|| before.get(field)).filter(|v| !v.is_null()).cloned();
    if OVERRIDES.iter().any(|f| after(f).is_some()) {
        let touched = OVERRIDES.iter().chain(&["override_reason"]).any(|f| patch.contains_key(*f));
        if touched && after("override_reason").is_none() {
            return invalid("override_reason", Reason::Required);
        }
    } else if after("override_reason").is_some() {
        patch.insert("override_reason".into(), Value::Null);
    }
    let wanted = patch.get("follow_up").or_else(|| before.get("follow_up")).is_some_and(|v| v == 1);
    let newly = wanted && before.get("follow_up").is_none_or(|v| v != 1);
    follow_up(&batch, &home, wanted, newly, &patch, due)?;
    let id = match id {
        Some(id) => {
            batch.update("event_outcome", &id, &patch, expected)?;
            id
        }
        None => {
            patch.insert("event_id".into(), event.into());
            batch.create("event_outcome", patch)?
        }
    };
    batch.commit(Some(id))
}

/// Keeps exactly one follow-up task for the event.
fn follow_up(
    batch: &Batch,
    event: &Row,
    wanted: bool,
    newly: bool,
    outcome: &Row,
    due: Option<String>,
) -> Result<()> {
    let id = event["id"].as_str().unwrap_or_default();
    let emptied = due.as_deref().is_some_and(|d| d.trim().is_empty());
    let mut day = row! { "due_date" => due };
    date(&mut day, "due_date")?;
    let due = day["due_date"].as_str();
    // Left out keeps the date. An emptied date is a mistake.
    if wanted && emptied {
        return invalid("due_date", Reason::Required);
    }
    let task = rows(&batch.tx, FOLLOW_UP, [id])?.into_iter().next();
    let Some(task) = task else {
        if !wanted {
            return Ok(());
        }
        let Some(due) = due else { return invalid("due_date", Reason::Required) };
        let title = format!("Follow up after {}", event["name"].as_str().unwrap_or_default());
        batch.create(
            "task",
            row! {
                "title" => title, "notes" => outcome.get("follow_up_notes"), "due_date" => due,
                "purpose" => "follow_up", "is_follow_up" => 1, "event_id" => id,
                "source_kind" => "event", "source_ref" => id,
            },
        )?;
        return Ok(());
    };
    let mut patch = Row::new();
    if wanted {
        let moved = due.is_some_and(|d| task["due_date"] != d);
        if let Some(due) = due {
            patch.insert("due_date".into(), due.into());
        }
        if let Some(notes) = outcome.get("follow_up_notes") {
            patch.insert("notes".into(), notes.clone());
        }
        // A finished task opens again only for a new follow-up or a new date.
        if (newly || moved) && task["state"] != "open" {
            patch.insert("state".into(), "open".into());
            patch.insert("completed_at".into(), Value::Null);
        }
    } else if task["state"] == "open" {
        patch.insert("state".into(), "cancelled".into());
    }
    batch.update("task", task["id"].as_str().unwrap_or_default(), &patch, None)?;
    Ok(())
}

#[tauri::command]
pub async fn event_policy_choices(shared: App<'_>, event: String) -> Result<Vec<Row>> {
    read(&shared, move |db| choices(db, &event)).await
}

#[tauri::command]
pub async fn event_policy_save(
    shared: App<'_>,
    event: String,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    take: bool,
) -> Result<Receipt> {
    write(&shared, move |db| link_save(db, &event, id, patch, expected, take)).await
}

#[tauri::command]
pub async fn event_policy_create(
    shared: App<'_>,
    event: String,
    patch: Row,
    kind: String,
) -> Result<Receipt> {
    write(&shared, move |db| policy_create(db, &event, patch, &kind)).await
}

#[tauri::command]
pub async fn event_policy_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| link_delete(db, &id)).await
}

#[tauri::command]
pub async fn event_outcome_save(
    shared: App<'_>,
    event: String,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    due: Option<String>,
) -> Result<Receipt> {
    write(&shared, move |db| outcome_save(db, &event, id, patch, expected, due)).await
}

#[cfg(test)]
mod tests {
    use super::{
        super::{attendees, tests::event},
        *,
    };
    use crate::{
        records::{customers, undo},
        vault::db::memory,
    };
    use chrono::Days;

    fn day(offset: i64) -> String {
        let n = Days::new(offset.unsigned_abs());
        (if offset < 0 { today() - n } else { today() + n }).to_string()
    }

    fn policy(db: &mut Connection, patch: Row, residual: Option<i64>) -> String {
        let customer = customers::save(db, None, row! { "name" => "Ruth" }, None, None).unwrap().id.unwrap();
        let batch = Batch::begin(db, "Policy").unwrap();
        let mut full =
            row! { "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C" };
        full.extend(patch);
        let id = batch.create("policy", full).unwrap();
        for (month, amount) in [("0000-00", residual), ("9999-12", Some(999_999))] {
            batch
                .create(
                    "policy_residual",
                    row! { "policy_id" => id, "from_month" => month, "amount" => amount },
                )
                .unwrap();
        }
        batch.commit(None).unwrap();
        id
    }

    fn active(start: i64, commission: Option<i64>) -> Row {
        row! { "status" => "active", "ever_active" => 1, "effective_date" => day(start), "commission" => commission }
    }

    fn link(db: &mut Connection, event: &str, policy: &str, primary: bool) -> Result<String> {
        link_save(db, event, None, row! { "policy_id" => policy, "is_primary" => primary }, None, false)
            .map(|r| r.id.unwrap())
    }

    fn results(db: &Connection, event: &str) -> Results {
        get(db, &live(db, "event", event).unwrap()).unwrap()
    }

    fn outcome(db: &mut Connection, event: &str, patch: Row, due: Option<&str>) -> Result<Receipt> {
        let id = results(db, event).outcome.map(|o| o["id"].as_str().unwrap().to_owned());
        outcome_save(db, event, id, patch, None, due.map(str::to_owned))
    }

    fn tasks(db: &Connection) -> Vec<Row> {
        rows(db, "SELECT * FROM task WHERE deleted_at IS NULL", []).unwrap()
    }

    #[test]
    fn a_policy_has_one_main_event_and_money_counts_once() {
        let mut db = memory();
        let (a, b) = (event(&mut db, Row::new()), event(&mut db, Row::new()));
        let p = policy(&mut db, active(-40, Some(31_000)), Some(2_600));
        link(&mut db, &a, &p, true).unwrap();
        assert_eq!(link(&mut db, &a, &p, false), Err(AppError::Conflict));
        assert_eq!(link(&mut db, &b, &p, true), Err(AppError::Conflict));
        assert!(links(&db, &b).unwrap().is_empty());
        let second = link(&mut db, &b, &p, false).unwrap();
        assert_eq!(links(&db, &b).unwrap()[0]["primary_event_id"], a);
        assert_eq!((results(&db, &a).money.commission, results(&db, &b).money.commission), (31_000, 0));
        assert_eq!(results(&db, &b).money.primary, 0);
        let taken = link_save(&mut db, &b, Some(second), row! { "is_primary" => 1 }, None, true).unwrap();
        assert_eq!((results(&db, &a).money.residual, results(&db, &b).money.residual), (0, 2_600));
        undo(&mut db, &taken.batch).unwrap();
        assert_eq!((results(&db, &a).money.residual, results(&db, &b).money.residual), (2_600, 0));
    }

    #[test]
    fn a_policy_made_from_an_event_is_saved_with_its_link_or_not_at_all() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let customer =
            customers::save(&mut db, None, row! { "name" => "Ruth" }, None, None).unwrap().id.unwrap();
        let plan = crate::records::plans::save(
            &mut db,
            None,
            row! { "name" => "P", "carrier" => "C", "plan_type_id" => "pt-ltc", "default_commission" => 900 },
            None,
            false,
        )
        .unwrap()
        .id
        .unwrap();
        let patch = row! { "customer_id" => customer, "plan_id" => plan, "unmatched_reason" => "r" };
        let policies =
            |db: &Connection| count(db, "SELECT count(*) FROM policy WHERE deleted_at IS NULL", []).unwrap();
        assert!(policy_create(&mut db, &e, patch.clone(), "gift").is_err());
        assert!(policy_create(&mut db, "nope", patch.clone(), "direct").is_err());
        let mut undated = patch.clone();
        undated.insert("status".into(), "active".into());
        assert_eq!(
            policy_create(&mut db, &e, undated, "direct").unwrap_err(),
            AppError::Invalid { field: "effective_date", reason: Reason::Required }
        );
        assert_eq!(policies(&db), 0);
        let receipt = policy_create(&mut db, &e, patch, "follow_up").unwrap();
        let made = links(&db, &e).unwrap();
        assert_eq!((made.len(), made[0]["policy_id"].as_str()), (1, receipt.id.as_deref()));
        assert_eq!((&made[0]["kind"], made[0]["is_primary"].as_i64()), (&"follow_up".into(), Some(1)));
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!((policies(&db), links(&db, &e).unwrap().len()), (0, 0));
    }

    #[test]
    fn links_are_checked() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let p = policy(&mut db, Row::new(), None);
        assert_eq!(choices(&db, &e).unwrap().len(), 1);
        assert!(
            link_save(&mut db, &e, None, row! { "policy_id" => p, "kind" => "gift" }, None, false).is_err()
        );
        assert!(link_save(&mut db, &e, None, Row::new(), None, false).is_err());
        assert!(link(&mut db, &e, "missing", false).is_err());
        let l = link(&mut db, &e, &p, false).unwrap();
        assert!(choices(&db, &e).unwrap().is_empty());
        let moved = link_save(&mut db, &e, Some(l.clone()), row! { "policy_id" => "x" }, None, false);
        assert!(moved.is_err(), "a link keeps its policy");
        link_save(
            &mut db,
            &e,
            Some(l.clone()),
            row! { "kind" => "referral", "source" => "Friend" },
            None,
            false,
        )
        .unwrap();
        link_delete(&mut db, &l).unwrap();
        assert!(links(&db, &e).unwrap().is_empty());
        link(&mut db, &e, &p, true).unwrap();
    }

    #[test]
    fn expected_money_follows_the_policy_rules() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let mut add = |patch: Row, residual| {
            let p = policy(&mut db, patch, residual);
            link(&mut db, &e, &p, true).unwrap();
        };
        let with = |mut base: Row, more: Row| {
            base.extend(more);
            base
        };
        add(active(0, Some(100)), Some(10)); // starts today
        add(active(5, Some(1_000)), Some(1_000)); // not started
        add(row! { "status" => "pending", "effective_date" => day(-5), "commission" => 1_000 }, Some(1_000));
        add(
            with(active(-30, Some(200)), row! { "status" => "cancelled", "end_date" => day(-1) }),
            Some(1_000),
        );
        add(with(active(-30, Some(400)), row! { "end_date" => day(0) }), Some(20)); // last day
        add(with(active(-30, Some(800)), row! { "status" => "ended" }), Some(1_000)); // end unknown
        add(active(-30, None), None); // amounts unknown
        add(with(active(0, Some(1_000)), row! { "effective_date" => Value::Null }), Some(1_000)); // undated
        add(
            with(active(-5, Some(1_000)), row! { "status" => "cancelled", "end_date" => day(-9) }),
            Some(1_000),
        );
        assert_eq!(
            results(&db, &e).money,
            Money {
                primary: 9,
                commission: 1_500,
                started: 5,
                commission_missing: 1,
                commission_undated: 1,
                residual: 30,
                in_force: 3,
                residual_missing: 1,
                residual_undated: 2,
                ..Money::default()
            }
        );
    }

    #[test]
    fn costs_add_up_exactly_and_zero_cost_has_no_ratio() {
        let mut db = memory();
        let free = event(&mut db, Row::new());
        let paid = event(
            &mut db,
            row! { "cost_marketing" => 10_010, "cost_booth" => 20, "cost_giveaway" => 3, "cost_other" => 1 },
        );
        let p = policy(&mut db, active(-1, Some(20_068)), None);
        link(&mut db, &free, &p, false).unwrap();
        link(&mut db, &paid, &p, true).unwrap();
        for e in [&free, &paid] {
            for name in ["A", "B", "C"] {
                attendees::save(&mut db, e, None, row! { "name" => name, "attended" => 1 }, None, false)
                    .unwrap();
            }
        }
        let none = results(&db, &free);
        assert_eq!(
            (none.total_cost, none.cost_per_person, none.cost_per_policy, none.commission_per_dollar),
            (0, None, None, None)
        );
        let some = results(&db, &paid);
        assert_eq!(
            (some.total_cost, some.cost_per_person, some.cost_per_policy, some.commission_per_dollar),
            (10_034, Some(3_345), Some(10_034), Some(200))
        );
        assert_eq!(ratio(5, 0, 5), None);
    }

    #[test]
    fn counts_come_from_attendees_unless_overridden_with_a_reason() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        for (role, attended) in [("lead", 1), ("client", 1), ("prospect", 0), ("prospect", 1)] {
            let patch = row! { "name" => "A", "role" => role, "attended" => attended };
            attendees::save(&mut db, &e, None, patch, None, false).unwrap();
        }
        let counts = results(&db, &e).counts;
        assert_eq!(
            ["registered", "attended", "prospects", "leads", "clients"].map(|f| counts[f].as_i64().unwrap()),
            [4, 3, 1, 1, 1]
        );
        assert!(matches!(
            outcome(&mut db, &e, row! { "attended" => 30 }, None),
            Err(AppError::Invalid { field: "override_reason", .. })
        ));
        outcome(&mut db, &e, row! { "attended" => 30, "override_reason" => "Sign-in sheet" }, None).unwrap();
        assert_eq!(results(&db, &e).outcome.unwrap()["attended"], 30);
        assert!(outcome(&mut db, &e, row! { "override_reason" => "" }, None).is_err());
        outcome(&mut db, &e, row! { "attended" => Value::Null }, None).unwrap();
        assert!(results(&db, &e).outcome.unwrap()["override_reason"].is_null());
    }

    #[test]
    fn the_outcome_keeps_every_value_and_stays_single() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let full = row! { "attended" => 1, "prospects" => 2, "leads" => 3, "clients" => 4, "override_reason" => "r",
        "rating" => 4, "notes" => "n", "follow_up" => 1, "follow_up_notes" => "f" };
        outcome(&mut db, &e, full.clone(), Some("2026-12-10")).unwrap();
        let stored = results(&db, &e).outcome.unwrap();
        assert!(full.iter().all(|(k, v)| stored[k] == *v));
        // A form that never saw the outcome can't make a second one.
        let blank = outcome_save(&mut db, &e, None, row! { "notes" => "x" }, None, None);
        assert!(matches!(blank, Err(AppError::Conflict)));
        outcome(&mut db, &e, row! { "notes" => "new" }, None).unwrap();
        let stored = results(&db, &e).outcome.unwrap();
        assert_eq!((stored["notes"].as_str(), stored["rating"].as_i64()), (Some("new"), Some(4)));
        assert_eq!(count(&db, "SELECT count(*) FROM event_outcome", []).unwrap(), 1);
        for bad in
            [row! { "rating" => 6 }, row! { "rating" => 0 }, row! { "leads" => -1 }, row! { "leads" => "x" }]
        {
            assert!(outcome(&mut db, &e, bad, None).is_err());
        }
    }

    #[test]
    fn the_newest_outcome_is_used_when_an_early_build_left_several() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        for (id, at) in [("a", 1), ("b", 3), ("c", 2)] {
            db.execute(
                "INSERT INTO event_outcome (id, event_id, version, created_at, updated_at) VALUES (?1, ?2, 1, ?3, 0)",
                rusqlite::params![id, e, at],
            )
            .unwrap();
        }
        assert_eq!(results(&db, &e).outcome.unwrap()["id"], "b");
        outcome(&mut db, &e, row! { "notes" => "kept" }, None).unwrap();
        assert_eq!(results(&db, &e).outcome.unwrap()["notes"], "kept");
        assert_eq!(count(&db, "SELECT count(*) FROM event_outcome", []).unwrap(), 3);
    }

    #[test]
    fn saving_twice_keeps_one_follow_up_task() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let missing = outcome(&mut db, &e, row! { "follow_up" => 1 }, None);
        assert!(matches!(missing, Err(AppError::Invalid { field: "due_date", .. })));
        assert!(results(&db, &e).outcome.is_none(), "nothing was saved");
        outcome(&mut db, &e, row! { "follow_up" => 1, "follow_up_notes" => "Call" }, Some("2026-12-10"))
            .unwrap();
        outcome(&mut db, &e, row! { "follow_up" => 1, "follow_up_notes" => "Email" }, Some("2026-12-12"))
            .unwrap();
        let found = tasks(&db);
        assert_eq!(found.len(), 1);
        let task = &found[0];
        assert_eq!(
            ["title", "notes", "due_date", "purpose", "state", "source_kind"]
                .map(|f| task[f].as_str().unwrap()),
            ["Follow up after Medicare 101", "Email", "2026-12-12", "follow_up", "open", "event"]
        );
        assert_eq!(
            (&task["source_ref"], &task["event_id"]),
            (&Value::from(e.clone()), &Value::from(e.clone()))
        );
        for bad in ["2026-02-30", ""] {
            assert!(outcome(&mut db, &e, Row::new(), Some(bad)).is_err());
        }
    }

    #[test]
    fn a_finished_follow_up_stays_finished_until_a_new_date() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        outcome(&mut db, &e, row! { "follow_up" => 1 }, Some("2026-12-10")).unwrap();
        db.execute("UPDATE task SET state = 'completed', completed_at = 5", []).unwrap();
        outcome(&mut db, &e, row! { "notes" => "n" }, Some("2026-12-10")).unwrap();
        assert_eq!(tasks(&db)[0]["state"], "completed");
        outcome(&mut db, &e, Row::new(), Some("2026-12-20")).unwrap();
        assert_eq!(
            (tasks(&db)[0]["state"].as_str(), tasks(&db)[0]["completed_at"].is_null()),
            (Some("open"), true)
        );
        let off = outcome(&mut db, &e, row! { "follow_up" => 0 }, None).unwrap();
        assert_eq!(tasks(&db)[0]["state"], "cancelled");
        undo(&mut db, &off.batch).unwrap();
        assert_eq!(tasks(&db)[0]["state"], "open");
        outcome(&mut db, &e, row! { "follow_up" => 0 }, None).unwrap();
        outcome(&mut db, &e, row! { "follow_up" => 1 }, None).unwrap();
        assert_eq!((tasks(&db).len(), tasks(&db)[0]["state"].as_str()), (1, Some("open")));
    }
}
