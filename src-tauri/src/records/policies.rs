//! Policies: the snapshot from the time of sale, status changes, residual changes and automatic endings.

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{
    Batch, Receipt, Row, customers, date, live, matching, money, only, parse_date, plans, rows, text, today,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
    vault::attempts::now,
};

const EDITABLE: &[&str] = &[
    "customer_id",
    "plan_id",
    "sale_date",
    "effective_date",
    "end_date",
    "policy_number",
    "commission",
    "residual",
    "notes",
    "unmatched_reason",
];

/// Status changes that need no correction reason.
pub fn moves(status: &str) -> &'static [&'static str] {
    match status {
        "pending" => &["active", "cancelled"],
        "active" => &["cancelled", "ended"],
        _ => &[],
    }
}

fn validate(patch: &mut Row) -> Result<()> {
    text(patch, "customer_id", 100, true)?;
    text(patch, "plan_id", 100, true)?;
    text(patch, "policy_number", 100, false)?;
    text(patch, "notes", 20_000, false)?;
    text(patch, "unmatched_reason", 500, false)?;
    for field in ["sale_date", "effective_date", "end_date"] {
        date(patch, field)?;
    }
    plans::amount(patch, "commission")?;
    plans::amount(patch, "residual")
}

fn check_order(row: &Row) -> Result<()> {
    match (row["effective_date"].as_str(), row["end_date"].as_str()) {
        (Some(start), Some(end)) if end < start => invalid("end_date", Reason::Order),
        _ => Ok(()),
    }
}

fn history(
    batch: &Batch,
    id: &str,
    old: Option<&str>,
    new: &str,
    on: Option<&str>,
    reason: Option<&str>,
) -> Result<()> {
    batch.create(
        "policy_history",
        row! {
            "policy_id" => id, "old_status" => old, "new_status" => new, "effective_on" => on,
            "reason" => reason, "recorded_at" => now(),
        },
    )?;
    Ok(())
}

/// Takes the plan's details, and refuses a plan that can't be sold or a match without a reason.
pub(super) fn take_plan(batch: &Batch, id: &str, customer: &str, reason: Option<&str>) -> Result<(Row, Row)> {
    let plan = match live(&batch.tx, "plan", id) {
        Ok(plan) if !plans::retired(&plan, today()) => plan,
        _ => return invalid("plan_id", Reason::NotAllowed),
    };
    let Ok(customer) = live(&batch.tx, "customer", customer) else {
        return invalid("customer_id", Reason::NotAllowed);
    };
    let found = matching::match_plan(&batch.tx, &plan, customer["county_fips"].as_str(), today())?;
    if found.state != "available" && reason.is_none() {
        return invalid("unmatched_reason", Reason::Required);
    }
    let kind = super::image(&batch.tx, "plan_type", plan["plan_type_id"].as_str().unwrap_or_default())?;
    let snapshot = plans::snapshot(&plan, kind["name"].as_str().unwrap_or_default());
    Ok((plan, snapshot))
}

/// Adds a policy inside a batch that may hold other changes, such as an event link.
/// A commission or residual that is absent from `patch` is copied from the plan. A null stays unknown.
pub fn create_in(batch: &Batch, mut patch: Row) -> Result<String> {
    let status = match patch.remove("status") {
        None => "pending".to_owned(),
        Some(Value::String(s)) if s == "pending" || s == "active" => s,
        Some(_) => return invalid("status", Reason::NotAllowed),
    };
    only(&patch, EDITABLE)?;
    for field in ["customer_id", "plan_id", "effective_date", "end_date"] {
        patch.entry(field).or_insert(Value::Null);
    }
    validate(&mut patch)?;
    let of = |field: &str| patch.get(field).and_then(Value::as_str).map(str::to_owned);
    let (customer, plan, start) = (of("customer_id"), of("plan_id"), of("effective_date"));
    let customer = customer.unwrap_or_default();
    let (plan, snapshot) =
        take_plan(batch, &plan.unwrap_or_default(), &customer, of("unmatched_reason").as_deref())?;
    if status == "active" && start.is_none() {
        return invalid("effective_date", Reason::Required);
    }
    check_order(&patch)?;
    patch.entry("commission").or_insert_with(|| plans::default_amount(&plan, "default_commission"));
    let residual =
        patch.remove("residual").unwrap_or_else(|| plans::default_amount(&plan, "default_residual"));
    patch.extend(snapshot);
    patch.insert("status".into(), status.clone().into());
    patch.insert("ever_active".into(), i64::from(status == "active").into());
    let id = batch.create("policy", patch)?;
    batch.create(
        "policy_residual",
        row! {
            "policy_id" => id, "from_month" => money::ORIGINAL_MONTH, "amount" => residual,
        },
    )?;
    history(batch, &id, None, &status, start.as_deref().filter(|_| status == "active"), None)?;
    end_one(batch, &id, today())?;
    customers::evaluate_status(batch, &customer, Some(&id))?;
    Ok(id)
}

/// What a printed line says about a policy. Its plan may not be in the catalog.
#[derive(Debug, Default, Clone)]
pub struct Printed {
    pub carrier: String,
    pub product: String,
    pub plan_type: String,
    pub number: Option<String>,
    pub sale: Option<String>,
    pub effective: Option<String>,
    pub end: Option<String>,
    /// "active", "ended", "pending" or "cancelled".
    pub status: String,
    pub allowance: Option<String>,
    /// The day of the scan, when the printout says something about the allowance or leaves it empty.
    pub on: Option<String>,
}

/// Adds a policy from paper inside a larger action. Its amounts stay unknown, and it names no plan.
pub fn create_printed(batch: &Batch, customer: &str, p: &Printed) -> Result<String> {
    if live(&batch.tx, "customer", customer).is_err() {
        return invalid("customer_id", Reason::NotAllowed);
    }
    let mut patch = row! {
        "customer_id" => customer, "plan_name" => p.product, "plan_type" => p.plan_type, "carrier" => p.carrier,
        "sale_date" => p.sale, "effective_date" => p.effective, "end_date" => p.end, "policy_number" => p.number,
    };
    for field in ["plan_name", "plan_type", "carrier"] {
        text(&mut patch, field, 200, true)?;
    }
    text(&mut patch, "policy_number", 100, false)?;
    for field in ["sale_date", "effective_date", "end_date"] {
        date(&mut patch, field)?;
    }
    check_order(&patch)?;
    let (start, end) = (p.effective.as_deref(), p.end.as_deref());
    // Coverage that was cancelled before it began never existed.
    let (status, ever, end) = match p.status.as_str() {
        "pending" => ("pending", false, end),
        "cancelled" => ("cancelled", false, None),
        "active" | "ended" if start.is_none() => return invalid("effective_date", Reason::Required),
        "ended" if end.is_none() => return invalid("end_date", Reason::Required),
        "ended" if end > Some(today().to_string().as_str()) => return invalid("end_date", Reason::Future),
        "active" => ("active", true, end),
        "ended" => ("ended", true, end),
        _ => return invalid("status", Reason::NotAllowed),
    };
    patch.insert("status".into(), status.into());
    patch.insert("ever_active".into(), i64::from(ever).into());
    patch.insert("end_date".into(), end.into());
    let id = batch.create("policy", patch)?;
    let unknown: Option<i64> = None;
    batch.create(
        "policy_residual",
        row! { "policy_id" => id, "from_month" => money::ORIGINAL_MONTH, "amount" => unknown },
    )?;
    let on = match status {
        "active" => start,
        "ended" => end,
        "cancelled" => p.end.as_deref(),
        _ => None,
    };
    history(batch, &id, None, status, on, Some("Read from a printout"))?;
    if p.on.is_some() {
        super::allowance::set(batch, &id, p.allowance.as_deref(), p.on.as_deref())?;
    }
    end_one(batch, &id, today())?;
    customers::evaluate_status(batch, customer, Some(&id))?;
    Ok(id)
}

/// Changes only the chosen fields of a policy to what a newer printout says.
pub fn update_printed(
    batch: &Batch,
    id: &str,
    p: &Printed,
    fields: &[String],
    expected: Option<i64>,
) -> Result<()> {
    let before = live(&batch.tx, "policy", id)?;
    if expected.is_some_and(|v| before["version"] != v) {
        return Err(AppError::Conflict);
    }
    let has = |f: &str| fields.iter().any(|g| g == f);
    let mut patch = Row::new();
    if has("sale_date") {
        patch.insert("sale_date".into(), p.sale.clone().into());
    }
    if has("end_date") {
        patch.insert("end_date".into(), p.end.clone().into());
    }
    if has("status") {
        let from = before["status"].as_str().unwrap_or_default();
        if !moves(from).contains(&p.status.as_str()) || p.status == "cancelled" {
            return invalid("status", Reason::NotAllowed);
        }
        patch.insert("status".into(), p.status.clone().into());
        patch.insert("ever_active".into(), 1.into());
    }
    for field in ["sale_date", "end_date"] {
        date(&mut patch, field)?;
    }
    let mut whole = before.clone();
    whole.extend(patch.clone());
    check_order(&whole)?;
    if whole["status"] == "active" && whole["effective_date"].is_null() {
        return invalid("effective_date", Reason::Required);
    }
    if whole["status"] == "ended" {
        match whole["end_date"].as_str() {
            None => return invalid("end_date", Reason::Required),
            Some(end) if end > today().to_string().as_str() && patch.contains_key("status") => {
                return invalid("end_date", Reason::Future);
            }
            _ => {}
        }
    }
    let status = whole["status"].as_str().unwrap_or_default().to_owned();
    batch.update("policy", id, &patch, None)?;
    if patch.contains_key("status") || patch.contains_key("end_date") {
        let old = before["status"].as_str();
        let on =
            if status == "active" { whole["effective_date"].as_str() } else { whole["end_date"].as_str() };
        history(batch, id, old, &status, on, Some("Read from a printout"))?;
    }
    if has("allowance") {
        super::allowance::set(batch, id, p.allowance.as_deref(), p.on.as_deref())?;
    }
    end_one(batch, id, today())?;
    customers::evaluate_status(batch, whole["customer_id"].as_str().unwrap_or_default(), Some(id))
}

pub fn save(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    let batch = Batch::begin(db, if id.is_some() { "Edit policy" } else { "Add policy" })?;
    let Some(id) = id else {
        let id = create_in(&batch, patch)?;
        return batch.commit(Some(id));
    };
    only(&patch, EDITABLE)?;
    let before = live(&batch.tx, "policy", &id)?;
    let residual = original_residual(&batch, &id)?;
    let old_residual = residual.as_ref().map_or(Value::Null, |r| r["amount"].clone());
    patch.retain(|k, v| before.get(k) != Some(v) && !(k == "residual" && *v == old_residual));
    validate(&mut patch)?;
    if patch.contains_key("residual") && expected.is_some_and(|v| before["version"] != v) {
        return Err(AppError::Conflict);
    }
    let mut whole = before.clone();
    whole.extend(patch.clone());
    let status = before["status"].as_str().unwrap_or_default().to_owned();
    let dated = ["effective_date", "end_date"].iter().any(|f| patch.contains_key(*f));
    if dated {
        check_order(&whole)?;
        let started = before["ever_active"] == 1;
        if patch.contains_key("effective_date") && whole["effective_date"].is_null() && started {
            return invalid("effective_date", Reason::Required);
        }
        if patch.contains_key("end_date") && whole["end_date"].is_null() && started && status != "active" {
            return invalid("end_date", Reason::Required);
        }
    }
    let customer = whole["customer_id"].as_str().unwrap_or_default().to_owned();
    if patch.contains_key("plan_id") || patch.contains_key("customer_id") {
        if let Some(plan) = patch.get("plan_id").and_then(Value::as_str) {
            let reason = whole["unmatched_reason"].as_str();
            let (_, snapshot) = take_plan(&batch, plan, &customer, reason)?;
            patch.extend(snapshot);
        } else if live(&batch.tx, "customer", &customer).is_err() {
            return invalid("customer_id", Reason::NotAllowed);
        }
    }
    // Saving an amount confirms it.
    let mut marks = money::review(&before);
    marks.retain(|m| {
        !(m == money::COMMISSION_UNVERIFIED && patch.contains_key("commission")
            || m == money::RESIDUAL_UNVERIFIED && patch.contains_key("residual")
            // A missing date is marked by its field name.
            || patch.contains_key(m.as_str()))
    });
    if marks != money::review(&before) {
        patch.insert("review".into(), serde_json::json!(marks).to_string().into());
    }
    if let Some(amount) = patch.remove("residual") {
        set_residual(&batch, &id, money::ORIGINAL_MONTH, amount)?;
    }
    batch.update("policy", &id, &patch, expected)?;
    for (field, name) in [("effective_date", "Effective date"), ("end_date", "Last coverage date")] {
        if let Some(new) = patch.get(field) {
            let old = before[field].as_str().and_then(parse_date);
            let old = old.map_or("not set".to_owned(), |d| d.format("%b %-d, %Y").to_string());
            let note = format!("{name} corrected. It was {old}.");
            history(&batch, &id, Some(&status), &status, new.as_str(), Some(&note))?;
        }
    }
    end_one(&batch, &id, today())?;
    let old_customer = before["customer_id"].as_str().unwrap_or_default();
    customers::evaluate_status(&batch, old_customer, Some(&id))?;
    if old_customer != customer {
        move_work(&batch, &id, old_customer, &customer)?;
        customers::evaluate_status(&batch, &customer, Some(&id))?;
    }
    batch.commit(Some(id))
}

/// Open and past work on a policy follows it to its new customer.
fn move_work(batch: &Batch, policy: &str, from: &str, to: &str) -> Result<()> {
    for table in ["task", "activity"] {
        for row in rows(
            &batch.tx,
            &format!(
                "SELECT id FROM {table} WHERE policy_id = ?1 AND customer_id = ?2 AND deleted_at IS NULL"
            ),
            [policy, from],
        )? {
            let id = row["id"].as_str().unwrap_or_default();
            match batch.update(table, id, &row! { "customer_id" => to }, None) {
                Err(AppError::Conflict) => {
                    // The new customer has the same open task, so this one stays and only loses the policy.
                    batch.update(table, id, &row! { "policy_id" => Value::Null }, None)?;
                }
                done => drop(done?),
            }
        }
    }
    Ok(())
}

/// Changes the status. `fields` may hold `effective_date`, `end_date` and `reason`.
pub fn set_status(
    db: &mut Connection,
    id: &str,
    to: &str,
    mut fields: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    only(&fields, &["effective_date", "end_date", "reason"])?;
    for field in ["effective_date", "end_date", "reason"] {
        fields.entry(field).or_insert(Value::Null);
    }
    date(&mut fields, "effective_date")?;
    date(&mut fields, "end_date")?;
    text(&mut fields, "reason", 500, false)?;
    let batch = Batch::begin(db, "Change policy status")?;
    let before = live(&batch.tx, "policy", id)?;
    let from = before["status"].as_str().unwrap_or_default();
    if from == to || !["pending", "active", "cancelled", "ended"].contains(&to) {
        return invalid("status", Reason::NotAllowed);
    }
    let correction = !moves(from).contains(&to);
    if correction && fields["reason"].is_null() {
        return invalid("reason", Reason::Required);
    }
    let pick = |field: &str| match fields[field].as_str() {
        Some(value) => Some(value.to_owned()),
        None => before[field].as_str().map(str::to_owned),
    };
    let mut patch = row! { "status" => to };
    let on = match to {
        "active" => {
            let Some(start) = pick("effective_date") else {
                return invalid("effective_date", Reason::Required);
            };
            patch.insert("effective_date".into(), start.clone().into());
            // A correction that brings a policy back drops the date it was said to end.
            let end = if from == "pending" {
                pick("end_date")
            } else {
                fields["end_date"].as_str().map(str::to_owned)
            };
            patch.insert("end_date".into(), end.into());
            patch.insert("ever_active".into(), 1.into());
            Some(start)
        }
        "cancelled" => {
            let Some(day) = pick("end_date") else { return invalid("end_date", Reason::Required) };
            let start = before["effective_date"].as_str();
            if from == "pending" || start.is_some_and(|start| day.as_str() < start) {
                // Once the planned day has passed, this takes back coverage the app counted.
                let passed = start.is_some_and(|start| start <= today().to_string().as_str());
                if from != "pending" && passed && fields["reason"].is_null() {
                    return invalid("reason", Reason::Required);
                }
                // It never started, so the day is a cancellation date and no coverage exists.
                patch.insert("ever_active".into(), 0.into());
                patch.insert("end_date".into(), Value::Null);
            } else {
                if fields["reason"].is_null() {
                    return invalid("reason", Reason::Required);
                }
                patch.insert("end_date".into(), day.clone().into());
            }
            Some(day)
        }
        "ended" => {
            let Some(end) = pick("end_date") else { return invalid("end_date", Reason::Required) };
            if end > today().to_string() {
                return invalid("end_date", Reason::Future);
            }
            let Some(start) = pick("effective_date") else {
                return invalid("effective_date", Reason::Required);
            };
            patch.insert("effective_date".into(), start.into());
            patch.insert("end_date".into(), end.clone().into());
            patch.insert("ever_active".into(), 1.into());
            Some(end)
        }
        _ => {
            patch.insert("ever_active".into(), 0.into());
            patch.insert("end_date".into(), Value::Null);
            None
        }
    };
    let mut whole = before.clone();
    whole.extend(patch.clone());
    check_order(&whole)?;
    let mut marks = money::review(&before);
    marks.retain(|m| !patch.get(m).is_some_and(|v| !v.is_null()));
    if marks != money::review(&before) {
        patch.insert("review".into(), serde_json::json!(marks).to_string().into());
    }
    batch.update("policy", id, &patch, expected)?;
    history(&batch, id, Some(from), to, on.as_deref(), fields["reason"].as_str())?;
    end_one(&batch, id, today())?;
    customers::evaluate_status(&batch, before["customer_id"].as_str().unwrap_or_default(), Some(id))?;
    batch.commit(Some(id.to_owned()))
}

/// Ends an active policy whose last coverage date has passed.
fn end_one(batch: &Batch, id: &str, today: NaiveDate) -> Result<bool> {
    let policy = live(&batch.tx, "policy", id)?;
    let Some(end) = policy["end_date"].as_str() else { return Ok(false) };
    if policy["status"] != "active" || end >= today.to_string().as_str() {
        return Ok(false);
    }
    batch.update("policy", id, &row! { "status" => "ended" }, None)?;
    // Every device ends the policy on its own, so the history row's id comes from the policy and its end.
    super::create_automatic(
        batch,
        "policy_history",
        row! {
            "id" => super::automatic_id(&["policy", id, "ended", end]), "policy_id" => id,
            "old_status" => "active", "new_status" => "ended", "effective_on" => end,
            "reason" => "The last coverage date passed.", "recorded_at" => now(),
        },
    )?;
    Ok(true)
}

/// Ends every active policy whose last coverage date has passed. Runs at unlock, before customer status.
pub fn end_passed(db: &mut Connection) -> Result<()> {
    end_passed_on(db, today())
}

pub fn end_passed_on(db: &mut Connection, today: NaiveDate) -> Result<()> {
    let batch = Batch::begin(db, "Automatic policy ending")?;
    end_passed_in(&batch, today)?;
    batch.commit(None)?;
    Ok(())
}

/// The same inside another change, such as a restore.
pub fn end_passed_in(batch: &Batch, today: NaiveDate) -> Result<()> {
    for row in rows(
        &batch.tx,
        "SELECT id, customer_id FROM policy WHERE deleted_at IS NULL AND status = 'active' AND end_date < ?1",
        [today.to_string()],
    )? {
        let id = row["id"].as_str().unwrap_or_default();
        end_one(batch, id, today)?;
        customers::evaluate_status_on(
            batch,
            row["customer_id"].as_str().unwrap_or_default(),
            Some(id),
            today,
        )?;
    }
    Ok(())
}

pub(super) fn original_residual(batch: &Batch, policy: &str) -> Result<Option<Row>> {
    Ok(rows(
        &batch.tx,
        "SELECT * FROM policy_residual WHERE policy_id = ?1 AND from_month = '0000-00' AND deleted_at IS NULL",
        [policy],
    )?
    .pop())
}

pub(super) fn set_residual(batch: &Batch, policy: &str, month: &str, amount: Value) -> Result<()> {
    let found = rows(
        &batch.tx,
        "SELECT id FROM policy_residual WHERE policy_id = ?1 AND from_month = ?2 AND deleted_at IS NULL",
        [policy, month],
    )?;
    match found.first().and_then(|r| r["id"].as_str()) {
        Some(id) => {
            batch.update("policy_residual", id, &row! { "amount" => amount }, None)?;
        }
        None => {
            let new = row! { "policy_id" => policy, "from_month" => month, "amount" => amount };
            batch.create("policy_residual", new)?;
        }
    }
    Ok(())
}

/// Changes the monthly residual from one month on. Earlier months keep their amount.
pub fn change_residual(db: &mut Connection, id: &str, month: &str, amount: Value) -> Result<Receipt> {
    let fields = row! { "amount" => amount };
    plans::amount(&fields, "amount")?;
    if month.len() != 7 || parse_date(&format!("{month}-01")).is_none() {
        return invalid("from_month", Reason::Format);
    }
    let batch = Batch::begin(db, "Change monthly residual")?;
    live(&batch.tx, "policy", id)?;
    set_residual(&batch, id, month, fields["amount"].clone())?;
    batch.commit(Some(id.to_owned()))
}

pub fn remove_residual(db: &mut Connection, id: &str, change: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Remove residual change")?;
    live(&batch.tx, "policy", id)?;
    let row = live(&batch.tx, "policy_residual", change)?;
    if row["policy_id"] != id || row["from_month"] == money::ORIGINAL_MONTH {
        return invalid("from_month", Reason::NotAllowed);
    }
    batch.trash("policy_residual", change)?;
    batch.commit(Some(id.to_owned()))
}

/// The user confirmed amounts that were counted as missing.
pub fn confirm_amounts(db: &mut Connection, id: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Confirm amounts")?;
    let policy = live(&batch.tx, "policy", id)?;
    let mut marks = money::review(&policy);
    marks.retain(|m| m != money::COMMISSION_UNVERIFIED && m != money::RESIDUAL_UNVERIFIED);
    batch.update("policy", id, &row! { "review" => serde_json::json!(marks).to_string() }, None)?;
    batch.commit(Some(id.to_owned()))
}

pub fn trash_links(batch: &Batch, kind: &str, id: &str) -> Result<()> {
    for link in rows(
        &batch.tx,
        "SELECT id FROM document_link WHERE kind = ?1 AND record_id = ?2 AND deleted_at IS NULL",
        [kind, id],
    )? {
        batch.trash("document_link", link["id"].as_str().unwrap_or_default())?;
    }
    Ok(())
}

pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let policy = live(db, "policy", id)?;
    let batch =
        Batch::begin(db, &format!("Delete policy {}", policy["plan_name"].as_str().unwrap_or_default()))?;
    batch.trash_where("event_policy", "policy_id", id)?;
    trash_links(&batch, "policy", id)?;
    batch.trash("policy", id)?;
    customers::evaluate_status(&batch, policy["customer_id"].as_str().unwrap_or_default(), Some(id))?;
    batch.commit(Some(id.to_owned()))
}

/// Adds what the totals know: the shown state, whether it is in force, and this month's residual.
fn with_state(row: &mut Row, policy: &money::Policy, today: NaiveDate) {
    row.insert("state".into(), policy.state(today).into());
    row.insert("in_force".into(), policy.in_force(today).map(i64::from).into());
    row.insert("residual".into(), policy.residual_in(today).into());
}

/// Policies, or those with one column equal to a value. Each has where its customer lives and their birth date, for filters.
pub fn list(db: &Connection, only: Option<(&'static str, &str)>) -> Result<Vec<Row>> {
    let (column, value) = only.unwrap_or(("id", ""));
    let sql = format!(
        "SELECT p.id, p.customer_id, c.name AS customer_name, c.do_not_contact, c.county_fips AS customer_county_fips,
            c.zip AS customer_zip, c.birth_date AS customer_birth_date, p.plan_id, p.plan_name, p.plan_type, p.carrier, p.plan_year, p.sale_date, p.effective_date, p.end_date, p.status, p.policy_number,
            p.commission, p.review, p.version
         FROM policy p JOIN customer c ON c.id = p.customer_id
         WHERE p.deleted_at IS NULL AND (?1 = '' OR p.{column} = ?1)
         ORDER BY p.sale_date DESC, p.created_at DESC"
    );
    let mut found = rows(db, &sql, [value])?;
    let loaded: std::collections::HashMap<String, money::Policy> =
        money::load(db)?.into_iter().map(|p| (p.id.clone(), p)).collect();
    for row in &mut found {
        if let Some(policy) = loaded.get(row["id"].as_str().unwrap_or_default()) {
            row.insert("commission".into(), policy.commission.into());
            with_state(row, policy, today());
        }
    }
    Ok(found)
}

#[derive(Serialize)]
pub struct Policy {
    record: Row,
    customer: Row,
    residuals: Vec<Row>,
    history: Vec<Row>,
    documents: Vec<Row>,
    moves: &'static [&'static str],
    /// Healthy Options Allowance, as printed, with the day of the scan. No list has it.
    allowance: Row,
}

pub fn get(db: &Connection, id: &str) -> Result<Policy> {
    let mut record = live(db, "policy", id)?;
    let loaded = money::load_only(db, &[id.to_owned()])?;
    if let Some(policy) = loaded.first() {
        with_state(&mut record, policy, today());
    }
    Ok(Policy {
        customer: rows(
            db,
            "SELECT id, name, status, county_fips FROM customer WHERE id = ?1",
            [record["customer_id"].as_str()],
        )?
        .pop()
        .unwrap_or_default(),
        residuals: rows(
            db,
            "SELECT id, from_month, amount FROM policy_residual WHERE policy_id = ?1 AND deleted_at IS NULL
             ORDER BY from_month",
            [id],
        )?,
        history: rows(
            db,
            "SELECT * FROM policy_history WHERE policy_id = ?1 AND deleted_at IS NULL
             ORDER BY recorded_at DESC, rowid DESC",
            [id],
        )?,
        documents: rows(
            db,
            "SELECT d.id, d.name FROM document_link l JOIN document d ON d.id = l.document_id
             WHERE l.kind = 'policy' AND l.record_id = ?1 AND l.deleted_at IS NULL AND d.deleted_at IS NULL
             ORDER BY d.name COLLATE NOCASE",
            [id],
        )?,
        allowance: super::allowance::show(db, id)?,
        moves: moves(record["status"].as_str().unwrap_or_default()),
        record,
    })
}

#[tauri::command]
pub async fn policy_list(shared: App<'_>, customer: Option<String>) -> Result<Vec<Row>> {
    read(&shared, move |db| list(db, customer.as_deref().map(|id| ("customer_id", id)))).await
}

#[tauri::command]
pub async fn policy_get(shared: App<'_>, id: String) -> Result<Policy> {
    read(&shared, move |db| get(db, &id)).await
}

#[tauri::command]
pub async fn policy_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, id, patch, expected)).await
}

#[tauri::command]
pub async fn policy_status(
    shared: App<'_>,
    id: String,
    to: String,
    fields: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| set_status(db, &id, &to, fields, expected)).await
}

#[tauri::command]
pub async fn policy_residual(
    shared: App<'_>,
    id: String,
    from_month: String,
    amount: Value,
) -> Result<Receipt> {
    write(&shared, move |db| change_residual(db, &id, &from_month, amount)).await
}

#[tauri::command]
pub async fn policy_residual_remove(shared: App<'_>, id: String, change: String) -> Result<Receipt> {
    write(&shared, move |db| remove_residual(db, &id, &change)).await
}

#[tauri::command]
pub async fn policy_confirm_amounts(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| confirm_amounts(db, &id)).await
}

#[tauri::command]
pub async fn policy_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{records::undo, vault::db::memory};
    use chrono::Days;

    pub fn sold(db: &mut Connection, customer: &str, plan: &str, more: Row) -> String {
        let mut patch =
            row! { "customer_id" => customer, "plan_id" => plan, "unmatched_reason" => "Checked by phone" };
        patch.extend(more);
        save(db, None, patch, None).unwrap().id.unwrap()
    }

    fn day(offset: i64) -> String {
        let n = Days::new(offset.unsigned_abs());
        (if offset < 0 { today() - n } else { today() + n }).to_string()
    }

    fn setup() -> (Connection, String, String) {
        let mut db = memory();
        let customer =
            customers::save(&mut db, None, row! { "name" => "Ann" }, None, None).unwrap().id.unwrap();
        let plan = plans::save(
            &mut db,
            None,
            row! {
                "name" => "P", "carrier" => "C", "plan_type_id" => "pt-advantage", "plan_year" => 2027,
                "cms_contract" => "H0001", "cms_plan" => "014", "cms_segment" => "000",
                "default_commission" => 31000, "default_residual" => 2600,
            },
            None,
            false,
        )
        .unwrap()
        .id
        .unwrap();
        (db, customer, plan)
    }

    fn active(db: &mut Connection, customer: &str, plan: &str, start: i64) -> String {
        sold(db, customer, plan, row! { "status" => "active", "effective_date" => day(start) })
    }

    fn one(db: &Connection, id: &str) -> money::Policy {
        money::load_only(db, &[id.to_owned()]).unwrap().remove(0)
    }

    fn customer_status(db: &Connection, id: &str) -> String {
        live(db, "customer", id).unwrap()["status"].as_str().unwrap().to_owned()
    }

    fn invalid_field<T: std::fmt::Debug>(result: Result<T>) -> (&'static str, Reason) {
        match result.unwrap_err() {
            AppError::Invalid { field, reason } => (field, reason),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn plan_amounts_are_starting_values_and_unknown_stays_unknown() {
        let (mut db, ann, plan) = setup();
        let copied = sold(&mut db, &ann, &plan, Row::new());
        let copied = one(&db, &copied);
        assert_eq!((copied.commission, copied.residual_in(today())), (Some(31000), Some(2600)));
        let cleared = row! { "commission" => Value::Null, "residual" => Value::Null };
        let unknown = sold(&mut db, &ann, &plan, cleared);
        let unknown = one(&db, &unknown);
        assert_eq!((unknown.commission, unknown.residual_in(today())), (None, None));
        plans::save(&mut db, Some(plan.clone()), row! { "default_commission" => Value::Null }, None, false)
            .unwrap();
        let missing = sold(&mut db, &ann, &plan, Row::new());
        let missing = one(&db, &missing);
        assert_eq!(missing.commission, None);
    }

    #[test]
    fn list_has_where_the_customer_lives() {
        let (mut db, _, plan) = setup();
        let more = row! { "name" => "Odalys Prewitt", "county_fips" => "12086", "zip" => "33101", "birth_date" => "1958-03-10" };
        let odalys = customers::save(&mut db, None, more, None, None).unwrap().id.unwrap();
        sold(&mut db, &odalys, &plan, Row::new());
        let p = &list(&db, None).unwrap()[0];
        let place = ["customer_county_fips", "customer_zip", "customer_birth_date"].map(|k| p[k].as_str());
        assert_eq!(place, [Some("12086"), Some("33101"), Some("1958-03-10")]);
    }

    #[test]
    fn snapshot_outlives_plan_edits() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -10);
        let edit = row! { "name" => "New name", "carrier" => "Other", "default_residual" => 1 };
        plans::save(&mut db, Some(plan), edit, None, false).unwrap();
        let p = get(&db, &id).unwrap().record;
        assert_eq!((p["plan_name"].as_str(), p["carrier"].as_str()), (Some("P"), Some("C")));
        assert_eq!(
            (p["cms_id"].as_str(), p["plan_type"].as_str()),
            (Some("H0001-014-000"), Some("Medicare Advantage"))
        );
        assert_eq!(p["residual"], 2600);
    }

    #[test]
    fn bad_values_name_their_field() {
        let (mut db, ann, plan) = setup();
        let base = row! { "customer_id" => ann, "plan_id" => plan, "unmatched_reason" => "r" };
        for (field, more) in [
            ("end_date", row! { "effective_date" => "2026-02-01", "end_date" => "2026-01-31" }),
            ("effective_date", row! { "status" => "active" }),
            ("status", row! { "status" => "ended" }),
            ("customer_id", row! { "customer_id" => "nobody" }),
            ("plan_id", row! { "plan_id" => Value::Null }),
            ("commission", row! { "commission" => -1 }),
            ("residual", row! { "residual" => 1.5 }),
            ("sale_date", row! { "sale_date" => "2026-02-30" }),
            ("record", row! { "ever_active" => 1 }),
        ] {
            let mut patch = base.clone();
            patch.extend(more);
            assert_eq!(invalid_field(save(&mut db, None, patch, None)).0, field);
        }
        assert_eq!(list(&db, None).unwrap().len(), 0);
    }

    #[test]
    fn selling_an_unmatched_plan_records_a_reason() {
        let (mut db, ann, plan) = setup();
        let patch = row! { "customer_id" => ann, "plan_id" => plan };
        assert_eq!(
            invalid_field(save(&mut db, None, patch.clone(), None)),
            ("unmatched_reason", Reason::Required)
        );
        let id = sold(&mut db, &ann, &plan, Row::new());
        assert_eq!(live(&db, "policy", &id).unwrap()["unmatched_reason"], "Checked by phone");
        db.execute_batch(
            "INSERT INTO cms_dataset (plan_year, source, release, imported_at) VALUES (2027, 'f', NULL, unixepoch());
             INSERT INTO cms_plan VALUES (2027, 'H0001', '014', '000', 'P', 'C', 'advantage', 0);
             INSERT INTO cms_area VALUES (2027, 'H0001', '014', '000', '39165');
             UPDATE customer SET county_fips = '39165';",
        )
        .unwrap();
        save(&mut db, None, patch, None).unwrap();
    }

    #[test]
    fn menu_offers_only_the_allowed_changes() {
        assert_eq!(moves("pending"), ["active", "cancelled"]);
        assert_eq!(moves("active"), ["cancelled", "ended"]);
        assert!(moves("cancelled").is_empty() && moves("ended").is_empty());
        let (mut db, ann, plan) = setup();
        let id = sold(&mut db, &ann, &plan, Row::new());
        let dates = row! { "effective_date" => day(-9), "end_date" => day(-1) };
        assert_eq!(invalid_field(set_status(&mut db, &id, "ended", dates.clone(), None)).0, "reason");
        let mut with_reason = dates;
        with_reason.insert("reason".into(), "Wrong entry".into());
        set_status(&mut db, &id, "ended", with_reason, None).unwrap();
        let h = get(&db, &id).unwrap().history;
        assert_eq!((h.len(), h[0]["reason"].as_str()), (2, Some("Wrong entry")));
        assert_eq!(
            set_status(&mut db, &id, "bogus", Row::new(), None).unwrap_err(),
            AppError::Invalid { field: "status", reason: Reason::NotAllowed }
        );
    }

    #[test]
    fn activation_needs_a_date_and_makes_a_client() {
        let (mut db, ann, plan) = setup();
        let id = sold(&mut db, &ann, &plan, Row::new());
        assert_eq!(invalid_field(set_status(&mut db, &id, "active", Row::new(), None)).0, "effective_date");
        let receipt =
            set_status(&mut db, &id, "active", row! { "effective_date" => day(0) }, Some(1)).unwrap();
        assert_eq!(customer_status(&db, &ann), "client");
        assert_eq!(get(&db, &id).unwrap().history[0]["effective_on"], day(0));
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!((customer_status(&db, &ann).as_str(), one(&db, &id).ever_active), ("lead", false));
        let stale = set_status(&mut db, &id, "active", row! { "effective_date" => day(0) }, Some(1));
        assert_eq!(stale.unwrap_err(), AppError::Conflict);
    }

    #[test]
    fn cancelling_an_active_policy_needs_a_last_day_and_reason() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -30);
        assert_eq!(
            invalid_field(set_status(&mut db, &id, "cancelled", row! { "reason" => "Moved" }, None)).0,
            "end_date"
        );
        assert_eq!(
            invalid_field(set_status(&mut db, &id, "cancelled", row! { "end_date" => day(5) }, None)).0,
            "reason"
        );
        let good = row! { "end_date" => day(0), "reason" => "Moved" };
        set_status(&mut db, &id, "cancelled", good, None).unwrap();
        let p = one(&db, &id);
        assert_eq!((p.in_force(today()), p.in_force(today() + Days::new(1))), (Some(true), Some(false)));
        assert_eq!(customer_status(&db, &ann), "client", "still covered today");
    }

    #[test]
    fn cancelling_a_policy_that_never_started_makes_no_coverage() {
        let (mut db, ann, plan) = setup();
        let pending = sold(&mut db, &ann, &plan, row! { "effective_date" => day(-20) });
        assert_eq!(invalid_field(set_status(&mut db, &pending, "cancelled", Row::new(), None)).0, "end_date");
        set_status(&mut db, &pending, "cancelled", row! { "end_date" => day(0) }, None).unwrap();
        let scheduled = active(&mut db, &ann, &plan, 20);
        assert_eq!(one(&db, &scheduled).state(today()), "scheduled");
        set_status(&mut db, &scheduled, "cancelled", row! { "end_date" => day(0) }, None).unwrap();
        for id in [&pending, &scheduled] {
            let p = one(&db, id);
            assert_eq!(
                (p.end, p.in_force(today()), p.in_force(today() + Days::new(60))),
                (None, Some(false), Some(false))
            );
            assert_eq!(get(&db, id).unwrap().history[0]["effective_on"], day(0));
        }
        assert_eq!(customer_status(&db, &ann), "lead");
    }

    #[test]
    fn a_policy_withdrawn_before_it_began_can_be_recorded_late() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -10);
        assert_eq!(customer_status(&db, &ann), "client");
        let early = row! { "end_date" => day(-12) };
        assert_eq!(
            invalid_field(set_status(&mut db, &id, "cancelled", early.clone(), None)),
            ("reason", Reason::Required)
        );
        let mut early = early;
        early.insert("reason".into(), "Withdrawn".into());
        set_status(&mut db, &id, "cancelled", early, None).unwrap();
        let p = one(&db, &id);
        assert_eq!(
            (p.ever_active, p.end, p.in_force(parse_date(&day(-5)).unwrap())),
            (false, None, Some(false))
        );
        assert_eq!(get(&db, &id).unwrap().history[0]["effective_on"], day(-12));
        assert_eq!(customer_status(&db, &ann), "inactive");
        let t = money::commission(&money::load(&db).unwrap(), today() - Days::new(91), today(), today());
        assert_eq!(t.cents, 0);
    }

    #[test]
    fn an_unconfirmed_plan_amount_is_missing_on_the_policy() {
        let (mut db, ann, plan) = setup();
        let marks = r#"["default_commission_unverified","default_residual_unverified","other"]"#;
        db.execute("UPDATE plan SET default_commission = -500, default_residual = 0, review = ?1", [marks])
            .unwrap();
        let amounts = |db: &mut Connection, plan: &str| {
            let id = active(db, &ann, plan, 0);
            (one(db, &id).commission, one(db, &id).residual_in(today()))
        };
        assert_eq!(amounts(&mut db, &plan), (None, None));
        let copy = plans::copy(&mut db, std::slice::from_ref(&plan), 2028).unwrap().id.unwrap();
        assert_eq!(
            money::review(&live(&db, "plan", &copy).unwrap()),
            ["copied", "default_commission_unverified", "default_residual_unverified"]
        );
        assert_eq!(amounts(&mut db, &copy), (None, None));
        // Saving one amount confirms that one only.
        plans::save(&mut db, Some(plan.clone()), row! { "default_commission" => 700 }, None, false).unwrap();
        assert_eq!(
            money::review(&live(&db, "plan", &plan).unwrap()),
            ["default_residual_unverified", "other"]
        );
        assert_eq!(amounts(&mut db, &plan), (Some(700), None));
        plans::reviewed(&mut db, &plan).unwrap();
        assert_eq!(amounts(&mut db, &plan), (Some(700), Some(0)));
        // A negative amount never passes, even when the plan was marked reviewed.
        db.execute("UPDATE plan SET default_commission = -1", []).unwrap();
        assert_eq!(amounts(&mut db, &plan).0, None);
    }

    #[test]
    fn ending_needs_a_date_that_has_come() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -30);
        assert_eq!(invalid_field(set_status(&mut db, &id, "ended", Row::new(), None)).0, "end_date");
        let future = set_status(&mut db, &id, "ended", row! { "end_date" => day(1) }, None);
        assert_eq!(invalid_field(future), ("end_date", Reason::Future));
        set_status(&mut db, &id, "ended", row! { "end_date" => day(-1) }, None).unwrap();
        assert_eq!(customer_status(&db, &ann), "inactive");
    }

    #[test]
    fn corrections_back_to_active_or_pending() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -30);
        set_status(&mut db, &id, "ended", row! { "end_date" => day(-1) }, None).unwrap();
        set_status(&mut db, &id, "active", row! { "reason" => "Carrier error" }, None).unwrap();
        assert_eq!((one(&db, &id).end, one(&db, &id).in_force(today())), (None, Some(true)));
        set_status(&mut db, &id, "pending", row! { "reason" => "Not approved yet" }, None).unwrap();
        assert_eq!(one(&db, &id).in_force(today()), Some(false));
        let t = money::totals(&money::load(&db).unwrap(), today());
        let json = serde_json::to_value(t).unwrap();
        assert_eq!(
            (json["commission"]["cents"].as_i64(), json["pipeline"]["cents"].as_i64()),
            (Some(0), Some(31000))
        );
    }

    #[test]
    fn passed_end_date_ends_the_policy_and_updates_the_customer() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -30);
        save(&mut db, Some(id.clone()), row! { "end_date" => day(0) }, None).unwrap();
        assert_eq!(one(&db, &id).status, "active", "the last day is still covered");
        end_passed_on(&mut db, today()).unwrap();
        assert_eq!(one(&db, &id).status, "active");
        db.execute("UPDATE policy SET end_date = ?1", [day(-1)]).unwrap();
        end_passed(&mut db).unwrap();
        assert_eq!(
            (one(&db, &id).status.as_str(), customer_status(&db, &ann).as_str()),
            ("ended", "inactive")
        );
        assert_eq!(get(&db, &id).unwrap().history[0]["new_status"], "ended");
        let count = get(&db, &id).unwrap().history.len();
        end_passed(&mut db).unwrap();
        assert_eq!(get(&db, &id).unwrap().history.len(), count);
    }

    #[test]
    fn corrected_date_is_used_and_the_earlier_value_stays_in_history() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -90);
        set_status(&mut db, &id, "ended", row! { "end_date" => day(-40) }, None).unwrap();
        save(&mut db, Some(id.clone()), row! { "end_date" => day(-10) }, None).unwrap();
        assert_eq!(one(&db, &id).in_force(parse_date(&day(-20)).unwrap()), Some(true));
        let h = get(&db, &id).unwrap().history;
        assert_eq!(h[0]["effective_on"], day(-10));
        let earlier = parse_date(&day(-40)).unwrap().format("%b %-d, %Y").to_string();
        assert!(h[0]["reason"].as_str().unwrap().contains(&earlier));
        assert_eq!(h[1]["effective_on"], day(-40));
        let cleared = save(&mut db, Some(id), row! { "end_date" => Value::Null }, None);
        assert_eq!(invalid_field(cleared), ("end_date", Reason::Required));
    }

    #[test]
    fn later_cancellation_keeps_commission_where_it_started() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -90);
        let before = money::commission(&money::load(&db).unwrap(), today() - Days::new(91), today(), today());
        set_status(&mut db, &id, "cancelled", row! { "end_date" => day(-1), "reason" => "Moved" }, None)
            .unwrap();
        let after = money::commission(&money::load(&db).unwrap(), today() - Days::new(91), today(), today());
        assert_eq!((before.cents, after.cents), (31000, 31000));
    }

    #[test]
    fn residual_changes_from_a_month_and_can_be_undone() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -10);
        change_residual(&mut db, &id, "2027-01", 1200.into()).unwrap();
        let at = |db: &Connection, d| one(db, &id).residual_in(parse_date(d).unwrap());
        assert_eq!((at(&db, "2026-12-01"), at(&db, "2027-01-01")), (Some(2600), Some(1200)));
        let again = change_residual(&mut db, &id, "2027-01", 1300.into()).unwrap();
        assert_eq!((at(&db, "2027-02-01"), get(&db, &id).unwrap().residuals.len()), (Some(1300), 2));
        undo(&mut db, &again.batch).unwrap();
        assert_eq!(at(&db, "2027-02-01"), Some(1200));
        for month in ["2027-13", "2027-1", "0000-00", "x"] {
            assert_eq!(invalid_field(change_residual(&mut db, &id, month, 1.into())).0, "from_month");
        }
        assert_eq!(invalid_field(change_residual(&mut db, &id, "2027-02", (-1).into())).0, "amount");
        let first = get(&db, &id).unwrap().residuals[0]["id"].as_str().unwrap().to_owned();
        assert!(remove_residual(&mut db, &id, &first).is_err(), "the original amount stays");
        let change = get(&db, &id).unwrap().residuals[1]["id"].as_str().unwrap().to_owned();
        remove_residual(&mut db, &id, &change).unwrap();
        change_residual(&mut db, &id, "2027-01", 900.into()).unwrap();
        assert_eq!(at(&db, "2027-01-01"), Some(900));
    }

    #[test]
    fn moving_the_last_policy_updates_both_customers() {
        let (mut db, ann, plan) = setup();
        let bea = customers::save(&mut db, None, row! { "name" => "Bea" }, None, None).unwrap().id.unwrap();
        let id = active(&mut db, &ann, &plan, -5);
        let receipt = save(&mut db, Some(id), row! { "customer_id" => bea }, None).unwrap();
        assert_eq!(
            (customer_status(&db, &ann).as_str(), customer_status(&db, &bea).as_str()),
            ("inactive", "client")
        );
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(
            (customer_status(&db, &ann).as_str(), customer_status(&db, &bea).as_str()),
            ("client", "lead")
        );
    }

    #[test]
    fn tasks_and_activities_follow_a_policy_to_its_new_customer() {
        let (mut db, ann, plan) = setup();
        let bea = customers::save(&mut db, None, row! { "name" => "Bea" }, None, None).unwrap().id.unwrap();
        let id = active(&mut db, &ann, &plan, -5);
        let batch = Batch::begin(&mut db, "Work").unwrap();
        let task = |customer: &str, policy: Option<&str>, source: Option<&str>| {
            batch
                .create(
                    "task",
                    row! { "title" => "t", "due_date" => "2026-01-01", "customer_id" => customer, "policy_id" => policy,
                    "source_kind" => source.map(|_| "plan"), "source_ref" => source, "purpose" => "service" },
                )
                .unwrap()
        };
        let moved = task(&ann, Some(&id), None);
        let twin = task(&ann, Some(&id), Some("x"));
        task(&bea, None, Some("x"));
        let mine = task(&ann, None, None);
        let call = batch
            .create(
                "activity",
                row! { "type_id" => "at-call", "date" => "2026-01-01", "customer_id" => ann, "policy_id" => id },
            )
            .unwrap();
        batch.commit(None).unwrap();
        let receipt = save(&mut db, Some(id.clone()), row! { "customer_id" => bea }, None).unwrap();
        let of = |db: &Connection, table, id: &str| {
            let row = live(db, table, id).unwrap();
            (row["customer_id"].clone(), row["policy_id"].clone())
        };
        let (to, with): (Value, Value) = (bea.into(), id.into());
        assert_eq!(of(&db, "task", &moved), (to.clone(), with.clone()));
        assert_eq!(of(&db, "activity", &call), (to, with.clone()));
        assert_eq!(of(&db, "task", &twin), (ann.clone().into(), Value::Null));
        assert_eq!(of(&db, "task", &mine).0, ann.as_str());
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(of(&db, "task", &moved), (ann.clone().into(), with));
    }

    #[test]
    fn delete_takes_event_links_and_undo_brings_everything_back() {
        let (mut db, ann, plan) = setup();
        let id = active(&mut db, &ann, &plan, -5);
        let batch = Batch::begin(&mut db, "Event").unwrap();
        let event = batch
            .create("event", row! { "name" => "E", "kind" => "seminar", "date" => "2026-01-01" })
            .unwrap();
        let link = batch
            .create("event_policy", row! { "event_id" => event, "policy_id" => id, "kind" => "direct" })
            .unwrap();
        batch.commit(None).unwrap();
        let receipt = delete(&mut db, &id).unwrap();
        assert!(live(&db, "event_policy", &link).is_err() && money::load(&db).unwrap().is_empty());
        assert_eq!(customer_status(&db, &ann), "inactive");
        undo(&mut db, &receipt.batch).unwrap();
        assert!(live(&db, "event_policy", &link).is_ok());
        assert_eq!(customer_status(&db, &ann), "client");
    }

    #[test]
    fn unconfirmed_amounts_count_as_missing() {
        let (mut db, ann, plan) = setup();
        let id = sold(
            &mut db,
            &ann,
            &plan,
            row! { "commission" => 0, "residual" => 0, "status" => "active", "effective_date" => day(0) },
        );
        let marks = r#"["commission_unverified","residual_unverified","other"]"#;
        db.execute("UPDATE policy SET review = ?1", [marks]).unwrap();
        assert_eq!((one(&db, &id).commission, one(&db, &id).residual_in(today())), (None, None));
        save(&mut db, Some(id.clone()), row! { "commission" => 500 }, None).unwrap();
        assert_eq!(one(&db, &id).commission, Some(500));
        confirm_amounts(&mut db, &id).unwrap();
        assert_eq!(one(&db, &id).residual_in(today()), Some(0));
        assert_eq!(money::review(&live(&db, "policy", &id).unwrap()), ["other"]);
    }

    #[test]
    fn amounts_are_stored_as_whole_cents() {
        let (mut db, ann, plan) = setup();
        sold(&mut db, &ann, &plan, row! { "commission" => 12345 });
        for (table, column) in [
            ("policy", "commission"),
            ("policy_residual", "amount"),
            ("plan", "default_commission"),
            ("plan", "premium"),
        ] {
            let sql = format!("SELECT count(*) FROM {table} WHERE typeof({column}) = 'real'");
            assert_eq!(super::super::count(&db, &sql, []).unwrap(), 0);
        }
        assert!(db.execute("UPDATE policy SET commission = 1.5", []).is_err(), "the column is strict");
    }

    #[test]
    fn list_totals_cover_the_whole_filtered_set() {
        let (mut db, ann, plan) = setup();
        for _ in 0..250 {
            active(&mut db, &ann, &plan, 0);
        }
        let ids: Vec<String> = list(&db, Some(("customer_id", &ann)))
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids.len(), 250);
        let t = serde_json::to_value(money::totals(&money::load_only(&db, &ids).unwrap(), today())).unwrap();
        assert_eq!(
            (t["in_force"].as_i64(), t["commission"]["cents"].as_i64()),
            (Some(250), Some(250 * 31000))
        );
    }
}
