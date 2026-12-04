//! The plan catalog: years, copies, retirement and its follow-up tasks.

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Batch, Receipt, Row, cms, date, live, matching, money, only, parse_date, policies, rows, tasks, text,
    today,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
};

const EDITABLE: &[&str] = &[
    "name",
    "plan_type_id",
    "carrier",
    "plan_year",
    "cms_contract",
    "cms_plan",
    "cms_segment",
    "premium",
    "coverage",
    "description",
    "document_url",
    "default_commission",
    "default_residual",
];
const AMOUNTS: [&str; 3] = ["premium", "default_commission", "default_residual"];
/// Ten digits of cents. More is a typing mistake, and totals stay far from overflow.
const MAX_CENTS: i64 = 9_999_999_999;

pub fn amount(patch: &Row, field: &'static str) -> Result<()> {
    super::money(patch, field)?;
    if patch.get(field).and_then(Value::as_i64).is_some_and(|n| n > MAX_CENTS) {
        return invalid(field, Reason::TooLong);
    }
    Ok(())
}

fn validate(patch: &mut Row) -> Result<()> {
    only(patch, EDITABLE)?;
    text(patch, "name", 200, true)?;
    text(patch, "plan_type_id", 100, true)?;
    text(patch, "carrier", 200, true)?;
    text(patch, "coverage", 2000, false)?;
    text(patch, "description", 10_000, false)?;
    text(patch, "document_url", 1000, false)?;
    for field in ["cms_contract", "cms_plan", "cms_segment"] {
        text(patch, field, 10, false)?;
        if let Some(Value::String(value)) = patch.get(field) {
            let clean = if field == "cms_contract" { cms::contract(value) } else { cms::three_digits(value) };
            let Some(clean) = clean else { return invalid(field, Reason::Format) };
            patch.insert(field.into(), clean.into());
        }
    }
    for field in AMOUNTS {
        amount(patch, field)?;
    }
    match patch.get("plan_year") {
        None | Some(Value::Null) => {}
        Some(year) if year.as_i64().is_some_and(|y| (2000..=2100).contains(&y)) => {}
        Some(_) => return invalid("plan_year", Reason::Format),
    }
    if let Some(Value::String(url)) = patch.get("document_url")
        && !(url.starts_with("https://") || url.starts_with("http://"))
    {
        return invalid("document_url", Reason::Format);
    }
    Ok(())
}

/// The mark on an amount nobody confirmed.
fn unverified(field: &str) -> String {
    format!("{field}_unverified")
}

/// What a new policy starts with. An amount that nobody confirmed counts as missing.
pub fn default_amount(plan: &Row, field: &str) -> Value {
    let doubtful = money::review(plan).contains(&unverified(field));
    match plan[field].as_i64() {
        Some(cents) if cents >= 0 && !doubtful => cents.into(),
        _ => Value::Null,
    }
}

/// Other plans with the same CMS ID, year and type.
pub fn duplicates(db: &Connection, plan: &Row, except: Option<&str>) -> Result<Vec<Row>> {
    let part = |field: &str| plan.get(field).and_then(Value::as_str);
    let (Some(contract), Some(number)) = (part("cms_contract"), part("cms_plan")) else {
        return Ok(vec![]);
    };
    rows(
        db,
        "SELECT id, name, carrier, plan_year FROM plan WHERE deleted_at IS NULL AND id IS NOT ?1
            AND cms_contract = ?2 COLLATE NOCASE AND cms_plan = ?3 AND cms_segment IS ?4
            AND plan_year IS ?5 AND plan_type_id = ?6",
        (
            except,
            contract,
            number,
            part("cms_segment"),
            plan.get("plan_year").and_then(Value::as_i64),
            part("plan_type_id"),
        ),
    )
}

/// `confirmed` says the user saw the warning about a plan with the same ID.
pub fn save(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
    confirmed: bool,
) -> Result<Receipt> {
    let before = match &id {
        Some(id) => {
            let before = live(db, "plan", id)?;
            patch.retain(|k, v| before.get(k) != Some(v));
            before
        }
        None => {
            for field in ["name", "plan_type_id", "carrier"] {
                patch.entry(field).or_insert(Value::Null);
            }
            Row::new()
        }
    };
    validate(&mut patch)?;
    if id.is_some() {
        // Saving an amount confirms it.
        let mut marks = money::review(&before);
        marks.retain(|m| !AMOUNTS.iter().any(|f| patch.contains_key(*f) && *m == unverified(f)));
        if marks != money::review(&before) {
            patch.insert("review".into(), json!(marks).to_string().into());
        }
    }
    let batch = Batch::begin(db, if id.is_some() { "Edit plan" } else { "Add plan" })?;
    if let Some(kind) = patch.get("plan_type_id").and_then(Value::as_str) {
        match live(&batch.tx, "plan_type", kind) {
            Ok(kind) if kind["active"] == 1 => {}
            _ => return invalid("plan_type_id", Reason::NotAllowed),
        }
    }
    let identity = ["cms_contract", "cms_plan", "cms_segment", "plan_year", "plan_type_id"];
    if !confirmed && identity.iter().any(|f| patch.contains_key(*f)) {
        let mut whole = before;
        whole.extend(patch.clone());
        if !duplicates(&batch.tx, &whole, id.as_deref())?.is_empty() {
            return invalid("cms_plan", Reason::NotAllowed);
        }
    }
    let id = match id {
        Some(id) => {
            batch.update("plan", &id, &patch, expected)?;
            id
        }
        None => batch.create("plan", patch)?,
    };
    batch.commit(Some(id))
}

pub fn retired(plan: &Row, today: NaiveDate) -> bool {
    plan["retired_on"].as_str().is_some_and(|on| on <= today.to_string().as_str())
}

/// Plans that a new policy may use: not retired, of the year or with no year.
pub fn selectable(db: &Connection, year: i64, today: NaiveDate) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT p.*, t.name AS type_name FROM plan p JOIN plan_type t ON t.id = p.plan_type_id
         WHERE p.deleted_at IS NULL AND (p.retired_on IS NULL OR p.retired_on > ?1)
            AND (p.plan_year = ?2 OR p.plan_year IS NULL)
         ORDER BY p.name COLLATE NOCASE",
        (today.to_string(), year),
    )
}

pub fn list(db: &Connection) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT p.*, t.name AS type_name, coalesce(p.retired_on <= ?1, 0) AS retired,
            (SELECT count(*) FROM policy s WHERE s.plan_id = p.id AND s.deleted_at IS NULL) AS policies
         FROM plan p JOIN plan_type t ON t.id = p.plan_type_id
         WHERE p.deleted_at IS NULL ORDER BY p.name COLLATE NOCASE",
        [today().to_string()],
    )
}

#[derive(Serialize)]
pub struct Plan {
    pub record: Row,
    interested: Vec<Row>,
    policies: Vec<Row>,
    counts: BTreeMap<&'static str, usize>,
    documents: Vec<Row>,
    duplicates: Vec<Row>,
    service_area: Vec<String>,
    area_reason: &'static str,
    dataset: Option<matching::Dataset>,
}

pub fn get(db: &Connection, id: &str) -> Result<Plan> {
    let day = today();
    let mut record = live(db, "plan", id)?;
    let kind = super::image(db, "plan_type", record["plan_type_id"].as_str().unwrap_or_default())?;
    record.insert("type_name".into(), kind["name"].clone());
    record.insert("retired".into(), i64::from(retired(&record, day)).into());
    let policies = policies::list(db, Some(("plan_id", id)))?;
    let mut counts =
        BTreeMap::from([("pending", 0), ("scheduled", 0), ("active", 0), ("cancelled", 0), ("ended", 0)]);
    for policy in &policies {
        if let Some(n) = policy["state"].as_str().and_then(|s| counts.get_mut(s)) {
            *n += 1;
        }
    }
    // A county that can't be in any data asks only whether the plan and its area are known.
    let found = matching::match_plan(db, &record, Some("99999"), day)?;
    let service_area = if found.state == "not_available" { area(db, &record)? } else { vec![] };
    Ok(Plan {
        interested: rows(
            db,
            "SELECT c.id, c.name, c.status, c.do_not_contact FROM customer_interest i
             JOIN customer c ON c.id = i.customer_id
             WHERE i.plan_type_id = ?1 AND i.deleted_at IS NULL AND c.deleted_at IS NULL
             ORDER BY c.name COLLATE NOCASE",
            [record["plan_type_id"].as_str()],
        )?,
        policies,
        counts,
        documents: rows(
            db,
            "SELECT d.id, d.name FROM document_link l JOIN document d ON d.id = l.document_id
             WHERE l.kind = 'plan' AND l.record_id = ?1 AND l.deleted_at IS NULL AND d.deleted_at IS NULL
             ORDER BY d.name COLLATE NOCASE",
            [id],
        )?,
        duplicates: duplicates(db, &record, Some(id))?,
        service_area,
        area_reason: found.reason,
        dataset: found.dataset,
        record,
    })
}

fn area(db: &Connection, plan: &Row) -> Result<Vec<String>> {
    let part = |field: &str| plan[field].as_str().unwrap_or_default();
    Ok(db
        .prepare(
            "SELECT county_fips FROM cms_area WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3
                AND (?4 IS NULL OR segment = ?4) ORDER BY county_fips",
        )?
        .query_map(
            (
                plan["plan_year"].as_i64(),
                cms::contract(part("cms_contract")),
                cms::three_digits(part("cms_plan")),
                cms::three_digits(part("cms_segment")),
            ),
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?)
}

/// Plans of one year that can be copied to another, with what is already known about the new year.
pub fn copy_candidates(db: &Connection, from: Option<i64>, to: i64) -> Result<Vec<Row>> {
    let mut found = rows(
        db,
        "SELECT p.*, t.name AS type_name FROM plan p JOIN plan_type t ON t.id = p.plan_type_id
         WHERE p.deleted_at IS NULL AND p.plan_year IS ?1 AND (p.retired_on IS NULL OR p.retired_on > ?2)
         ORDER BY p.name COLLATE NOCASE",
        (from, today().to_string()),
    )?;
    for plan in &mut found {
        let exists = copy_of(db, plan, to)?;
        let mut next = plan.clone();
        next.insert("plan_year".into(), to.into());
        let cms = matching::match_plan(db, &next, Some("99999"), today())?;
        plan.insert("exists".into(), exists.into());
        plan.insert("cms".into(), cms.reason.into());
    }
    Ok(found)
}

/// Whether the new year already has this plan, by CMS ID or else by name and carrier.
fn copy_of(db: &Connection, plan: &Row, year: i64) -> Result<bool> {
    let mut next = plan.clone();
    next.insert("plan_year".into(), year.into());
    if !duplicates(db, &next, None)?.is_empty() {
        return Ok(true);
    }
    let same = super::count(
        db,
        "SELECT count(*) FROM plan WHERE deleted_at IS NULL AND plan_year = ?1 AND name = ?2 AND carrier = ?3
            AND plan_type_id = ?4 AND cms_contract IS ?5 AND cms_plan IS ?6 AND cms_segment IS ?7",
        (
            year,
            plan["name"].as_str(),
            plan["carrier"].as_str(),
            plan["plan_type_id"].as_str(),
            plan["cms_contract"].as_str(),
            plan["cms_plan"].as_str(),
            plan["cms_segment"].as_str(),
        ),
    )?;
    Ok(same > 0)
}

pub fn copy(db: &mut Connection, ids: &[String], year: i64) -> Result<Receipt> {
    if !(2000..=2100).contains(&year) {
        return invalid("plan_year", Reason::Format);
    }
    let batch = Batch::begin(db, &format!("Copy plans to {year}"))?;
    let mut last = None;
    for id in ids {
        let from = live(&batch.tx, "plan", id)?;
        if from["plan_year"] == year || copy_of(&batch.tx, &from, year)? {
            return Err(AppError::Conflict);
        }
        let mut marks = money::review(&from);
        marks.retain(|m| AMOUNTS.iter().any(|f| *m == unverified(f)));
        marks.insert(0, "copied".into());
        let mut next: Row = from.into_iter().filter(|(k, _)| EDITABLE.contains(&k.as_str())).collect();
        next.insert("plan_year".into(), year.into());
        next.insert("review".into(), json!(marks).to_string().into());
        last = Some(batch.create("plan", next)?);
    }
    batch.commit(last)
}

/// The user checked a copied plan, or one with review marks.
pub fn reviewed(db: &mut Connection, id: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Mark plan reviewed")?;
    batch.update("plan", id, &row! { "review" => "[]" }, None)?;
    batch.commit(Some(id.to_owned()))
}

#[derive(Serialize)]
pub struct Affected {
    customer_id: String,
    name: String,
    do_not_contact: bool,
    policies: Vec<Row>,
    /// An open follow-up task for this plan is already there.
    has_task: bool,
}

/// Customers whose policy on this plan is pending, in force, yet to start, or of unknown date.
pub fn affected(db: &Connection, plan: &str) -> Result<Vec<Affected>> {
    let mut found: Vec<Affected> = vec![];
    for policy in policies::list(db, Some(("plan_id", plan)))? {
        let open = matches!(policy["state"].as_str(), Some("pending" | "scheduled"))
            || policy["status"] != "ended" && policy["in_force"] != 0;
        if !open {
            continue;
        }
        let id = policy["customer_id"].as_str().unwrap_or_default().to_owned();
        match found.iter_mut().find(|a| a.customer_id == id) {
            Some(one) => one.policies.push(policy),
            None => found.push(Affected {
                has_task: open_task(db, plan, &id)?,
                name: policy["customer_name"].as_str().unwrap_or_default().to_owned(),
                do_not_contact: policy["do_not_contact"] == 1,
                customer_id: id,
                policies: vec![policy],
            }),
        }
    }
    Ok(found)
}

fn open_task(db: &Connection, plan: &str, customer: &str) -> Result<bool> {
    tasks::has_open(db, customer, "plan", plan, "service")
}

/// Adds at most one open service task per chosen customer. Running it again adds nothing.
fn add_tasks(batch: &Batch, plan: &str, customers: &[String], due: Option<String>) -> Result<()> {
    let name = live(&batch.tx, "plan", plan)?["name"].as_str().unwrap_or_default().to_owned();
    let mut fields = row! { "due_date" => due };
    date(&mut fields, "due_date")?;
    let due = match fields["due_date"].as_str().and_then(parse_date) {
        Some(due) if due < today() => return invalid("due_date", Reason::Order),
        Some(due) => due,
        None => today() + Days::new(30),
    };
    // A plan name can be as long as a whole task title, so a long one is cut.
    let title =
        format!("Review coverage: {} is retiring", name.chars().take(160).collect::<String>().trim_end());
    let known = affected(&batch.tx, plan)?;
    for customer in customers {
        let Some(one) = known.iter().find(|a| &a.customer_id == customer) else {
            return invalid("customers", Reason::NotAllowed);
        };
        if open_task(&batch.tx, plan, customer)? {
            continue;
        }
        let policy = match &one.policies[..] {
            [only] => only["id"].clone(),
            _ => Value::Null,
        };
        let task = row! {
            "title" => title, "due_date" => due.to_string(), "purpose" => "service",
            "customer_id" => customer, "policy_id" => policy,
        };
        tasks::create(batch, task, Some(("plan", plan)))?;
    }
    Ok(())
}

pub fn retire(
    db: &mut Connection,
    id: &str,
    mut fields: Row,
    customers: &[String],
    due: Option<String>,
    expected: Option<i64>,
) -> Result<Receipt> {
    only(&fields, &["retired_on", "retired_reason"])?;
    for field in ["retired_on", "retired_reason"] {
        fields.entry(field).or_insert(Value::Null);
    }
    date(&mut fields, "retired_on")?;
    text(&mut fields, "retired_on", 10, true)?;
    text(&mut fields, "retired_reason", 500, true)?;
    // The label stays in the plan's history after it is reactivated.
    let label = format!(
        "Retire plan from {}. Reason: {}",
        fields["retired_on"].as_str().unwrap_or_default(),
        fields["retired_reason"].as_str().unwrap_or_default()
    );
    let batch = Batch::begin(db, &label)?;
    batch.update("plan", id, &fields, expected)?;
    add_tasks(&batch, id, customers, due)?;
    batch.commit(Some(id.to_owned()))
}

pub fn follow_up(
    db: &mut Connection,
    id: &str,
    customers: &[String],
    due: Option<String>,
) -> Result<Receipt> {
    let batch = Batch::begin(db, "Add plan follow-up tasks")?;
    if live(&batch.tx, "plan", id)?["retired_on"].is_null() {
        return invalid("retired_on", Reason::Required);
    }
    add_tasks(&batch, id, customers, due)?;
    batch.commit(Some(id.to_owned()))
}

/// The plan can be chosen again. Its history keeps the earlier retirement.
pub fn reactivate(db: &mut Connection, id: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Reactivate plan")?;
    batch.update("plan", id, &row! { "retired_on" => Value::Null, "retired_reason" => Value::Null }, None)?;
    batch.commit(Some(id.to_owned()))
}

pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let name = live(db, "plan", id)?["name"].as_str().unwrap_or_default().to_owned();
    let batch = Batch::begin(db, &format!("Delete {name}"))?;
    // A policy in Trash can come back, so it counts too.
    let count = super::count(&batch.tx, "SELECT count(*) FROM policy WHERE plan_id = ?1", [id])?;
    if count > 0 {
        return Err(AppError::InUse { count });
    }
    policies::trash_links(&batch, "plan", id)?;
    batch.trash("plan", id)?;
    batch.commit(Some(id.to_owned()))
}

/// The amounts and names a policy keeps from its plan.
pub fn snapshot(plan: &Row, type_name: &str) -> Row {
    let parts: Vec<&str> =
        ["cms_contract", "cms_plan", "cms_segment"].iter().filter_map(|f| plan[*f].as_str()).collect();
    let cms_id = (parts.len() >= 2).then(|| parts.join("-"));
    row! {
        "plan_id" => plan["id"], "plan_name" => plan["name"], "plan_type" => type_name,
        "carrier" => plan["carrier"], "cms_id" => cms_id, "plan_year" => plan["plan_year"],
        "snapshot_is_current" => 0,
    }
}

#[tauri::command]
pub async fn plan_list(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, list).await
}

#[tauri::command]
pub async fn plan_get(shared: App<'_>, id: String) -> Result<Plan> {
    read(&shared, move |db| get(db, &id)).await
}

#[tauri::command]
pub async fn plan_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    confirmed: bool,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, id, patch, expected, confirmed)).await
}

/// Plans that the form's values would duplicate.
#[tauri::command]
pub async fn plan_duplicates(shared: App<'_>, id: Option<String>, values: Row) -> Result<Vec<Row>> {
    read(&shared, move |db| {
        let mut values = values;
        values.retain(|k, _| EDITABLE.contains(&k.as_str()));
        for (field, value) in &mut values {
            if let Some(text) = value.as_str() {
                let clean = match field.as_str() {
                    "cms_contract" => cms::contract(text),
                    "cms_plan" | "cms_segment" => cms::three_digits(text),
                    _ => continue,
                };
                *value = clean.map_or(Value::Null, Value::from);
            }
        }
        duplicates(db, &values, id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn plan_copy_candidates(shared: App<'_>, from: Option<i64>, to: i64) -> Result<Vec<Row>> {
    read(&shared, move |db| copy_candidates(db, from, to)).await
}

#[tauri::command]
pub async fn plan_copy(shared: App<'_>, ids: Vec<String>, year: i64) -> Result<Receipt> {
    write(&shared, move |db| copy(db, &ids, year)).await
}

#[tauri::command]
pub async fn plan_reviewed(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| reviewed(db, &id)).await
}

#[tauri::command]
pub async fn plan_affected(shared: App<'_>, id: String) -> Result<Vec<Affected>> {
    read(&shared, move |db| affected(db, &id)).await
}

#[tauri::command]
pub async fn plan_retire(
    shared: App<'_>,
    id: String,
    fields: Row,
    customers: Vec<String>,
    due: Option<String>,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| retire(db, &id, fields, &customers, due, expected)).await
}

#[tauri::command]
pub async fn plan_follow_up(
    shared: App<'_>,
    id: String,
    customers: Vec<String>,
    due: Option<String>,
) -> Result<Receipt> {
    write(&shared, move |db| follow_up(db, &id, &customers, due)).await
}

#[tauri::command]
pub async fn plan_reactivate(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| reactivate(db, &id)).await
}

#[tauri::command]
pub async fn plan_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{policies::tests::sold, undo},
        vault::db::memory,
    };

    fn add(db: &mut Connection, patch: Row) -> Result<String> {
        let mut full = row! { "name" => "P", "carrier" => "C", "plan_type_id" => "pt-advantage" };
        full.extend(patch);
        save(db, None, full, None, false).map(|r| r.id.unwrap())
    }

    fn customer(db: &mut Connection, name: &str) -> String {
        crate::records::customers::save(db, None, row! { "name" => name }, None, None).unwrap().id.unwrap()
    }

    fn retire_now(db: &mut Connection, id: &str, customers: &[String]) -> Result<Receipt> {
        let fields = row! { "retired_on" => today().to_string(), "retired_reason" => "Discontinued" };
        retire(db, id, fields, customers, None, None)
    }

    #[test]
    fn unknown_and_zero_premium_differ_and_bad_money_is_refused() {
        let mut db = memory();
        let unknown = add(&mut db, row! { "premium" => Value::Null }).unwrap();
        let zero = add(&mut db, row! { "premium" => 0 }).unwrap();
        assert!(live(&db, "plan", &unknown).unwrap()["premium"].is_null());
        assert_eq!(live(&db, "plan", &zero).unwrap()["premium"], 0);
        for (value, reason) in [
            (json!(-1), Reason::Negative),
            (json!("abc"), Reason::Format),
            (json!(1.5), Reason::Format),
            (json!(10_000_000_000_i64), Reason::TooLong),
        ] {
            let error = add(&mut db, row! { "premium" => value }).unwrap_err();
            assert_eq!(error, AppError::Invalid { field: "premium", reason });
        }
    }

    #[test]
    fn fields_are_checked_and_ids_are_normalized() {
        let mut db = memory();
        for (field, value) in [
            ("cms_contract", "H12"),
            ("cms_plan", "1234"),
            ("cms_segment", "x"),
            ("document_url", "file:///a"),
            ("plan_type_id", "nope"),
            ("carrier", " "),
        ] {
            let error = add(&mut db, row! { field => value }).unwrap_err();
            assert!(matches!(error, AppError::Invalid { field: f, .. } if f == field), "{field}");
        }
        assert!(add(&mut db, row! { "plan_year" => 27 }).is_err());
        assert!(add(&mut db, row! { "retired_on" => "2026-01-01" }).is_err());
        let id = add(&mut db, row! { "cms_contract" => "h0001", "cms_plan" => "14", "cms_segment" => "0" })
            .unwrap();
        let plan = live(&db, "plan", &id).unwrap();
        assert_eq!((plan["cms_plan"].as_str(), plan["cms_segment"].as_str()), (Some("014"), Some("000")));
        save(&mut db, Some(id.clone()), row! { "cms_segment" => Value::Null }, None, false).unwrap();
        assert!(live(&db, "plan", &id).unwrap()["cms_segment"].is_null());
    }

    #[test]
    fn same_id_year_and_type_needs_confirmation() {
        let mut db = memory();
        let id = row! { "cms_contract" => "H0001", "cms_plan" => "014", "cms_segment" => "000", "plan_year" => 2027 };
        add(&mut db, id.clone()).unwrap();
        assert!(add(&mut db, id.clone()).is_err());
        for change in [
            row! { "plan_year" => 2026 },
            row! { "cms_segment" => "001" },
            row! { "plan_type_id" => "pt-drug" },
        ] {
            let mut other = id.clone();
            other.extend(change);
            add(&mut db, other).unwrap();
        }
        let mut full = row! { "name" => "Q", "carrier" => "C", "plan_type_id" => "pt-advantage" };
        full.extend(id);
        save(&mut db, None, full, None, true).unwrap();
    }

    #[test]
    fn copy_to_a_new_year_leaves_the_old_plan_and_its_policies() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let old =
            add(&mut db, row! { "plan_year" => 2026, "premium" => 100, "default_residual" => 500 }).unwrap();
        let policy = sold(&mut db, &ann, &old, Row::new());
        assert_eq!(copy_candidates(&db, Some(2026), 2027).unwrap()[0]["exists"], false);
        let new = copy(&mut db, std::slice::from_ref(&old), 2027).unwrap().id.unwrap();
        let copied = live(&db, "plan", &new).unwrap();
        assert_eq!(
            (copied["plan_year"].as_i64(), copied["review"].as_str()),
            (Some(2027), Some("[\"copied\"]"))
        );
        save(&mut db, Some(new.clone()), row! { "premium" => 900, "name" => "New" }, None, false).unwrap();
        assert_eq!(live(&db, "plan", &old).unwrap()["premium"], 100);
        assert_eq!(live(&db, "policy", &policy).unwrap()["plan_name"], "P");
        assert_eq!(live(&db, "policy", &policy).unwrap()["plan_year"], 2026);
        save(&mut db, Some(new.clone()), row! { "name" => "P" }, None, false).unwrap();
        assert_eq!(copy(&mut db, &[old], 2027).unwrap_err(), AppError::Conflict);
        reviewed(&mut db, &new).unwrap();
        assert_eq!(live(&db, "plan", &new).unwrap()["review"], "[]");
    }

    #[test]
    fn a_plan_with_no_year_is_still_offered() {
        let mut db = memory();
        let id = add(&mut db, Row::new()).unwrap();
        add(&mut db, row! { "plan_year" => 2026 }).unwrap();
        let found = selectable(&db, 2027, today()).unwrap();
        assert_eq!((found.len(), &found[0]["id"]), (1, &json!(id)));
    }

    #[test]
    fn each_policy_status_is_counted() {
        let mut db = memory();
        let plan = add(&mut db, Row::new()).unwrap();
        let ann = customer(&mut db, "Ann");
        let past = (today() - Days::new(40)).to_string();
        let future = (today() + Days::new(40)).to_string();
        sold(&mut db, &ann, &plan, Row::new());
        sold(&mut db, &ann, &plan, row! { "status" => "active", "effective_date" => past });
        sold(&mut db, &ann, &plan, row! { "status" => "active", "effective_date" => future });
        let counts = get(&db, &plan).unwrap().counts;
        assert_eq!((counts["pending"], counts["active"], counts["scheduled"], counts["ended"]), (1, 1, 1, 0));
    }

    #[test]
    fn interested_customers_follow_the_type() {
        let mut db = memory();
        let plan = add(&mut db, Row::new()).unwrap();
        let wants = Some(vec!["pt-advantage".to_owned()]);
        crate::records::customers::save(&mut db, None, row! { "name" => "Ann" }, None, wants).unwrap();
        customer(&mut db, "Bea");
        assert_eq!(get(&db, &plan).unwrap().interested.len(), 1);
    }

    #[test]
    fn retirement_previews_affected_customers_and_leaves_out_ended_policies() {
        let mut db = memory();
        let plan = add(&mut db, Row::new()).unwrap();
        let day = |n: u64| (today() - Days::new(n)).to_string();
        let (ann, bea, cy) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"), customer(&mut db, "Cy"));
        let active = |start: String| row! { "status" => "active", "effective_date" => start };
        sold(&mut db, &ann, &plan, active(day(90)));
        sold(&mut db, &ann, &plan, active(day(60)));
        sold(&mut db, &bea, &plan, Row::new());
        let mut ended = active(day(90));
        ended.insert("end_date".into(), day(1).into());
        sold(&mut db, &cy, &plan, ended);
        db.execute("UPDATE customer SET do_not_contact = 1 WHERE id = ?1", [&bea]).unwrap();
        let found = affected(&db, &plan).unwrap();
        let mut names: Vec<_> =
            found.iter().map(|a| (a.name.as_str(), a.policies.len(), a.do_not_contact)).collect();
        names.sort_unstable();
        assert_eq!(names, [("Ann", 2, false), ("Bea", 1, true)]);
        // Bea is left out by choice.
        let receipt = retire_now(&mut db, &plan, std::slice::from_ref(&ann)).unwrap();
        let tasks = rows(&db, "SELECT * FROM task WHERE deleted_at IS NULL", []).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["due_date"], (today() + Days::new(30)).to_string());
        assert_eq!(
            (&tasks[0]["purpose"], &tasks[0]["source_kind"], &tasks[0]["source_ref"]),
            (&json!("service"), &json!("plan"), &json!(plan))
        );
        assert!(retire_now(&mut db, &plan, &[cy]).is_err(), "an ended policy gets no task");
        retire_now(&mut db, &plan, std::slice::from_ref(&ann)).unwrap();
        follow_up(&mut db, &plan, std::slice::from_ref(&ann), None).unwrap();
        assert_eq!(
            super::super::count(&db, "SELECT count(*) FROM task WHERE deleted_at IS NULL", []).unwrap(),
            1
        );
        undo(&mut db, &receipt.batch).unwrap();
        assert!(live(&db, "plan", &plan).unwrap()["retired_on"].is_null());
        assert_eq!(
            super::super::count(&db, "SELECT count(*) FROM task WHERE deleted_at IS NULL", []).unwrap(),
            0
        );
    }

    #[test]
    fn retiring_a_plan_with_the_longest_name_still_adds_a_valid_task() {
        let mut db = memory();
        let plan = add(&mut db, row! { "name" => "N".repeat(200) }).unwrap();
        let ann = customer(&mut db, "Ann");
        sold(&mut db, &ann, &plan, Row::new());
        retire_now(&mut db, &plan, &[ann]).unwrap();
        let task = rows(&db, "SELECT id, title FROM task", []).unwrap().remove(0);
        assert!(task["title"].as_str().unwrap().ends_with("is retiring"));
        // The task's own rules accept it.
        tasks::save(
            &mut db,
            task["id"].as_str().map(str::to_owned),
            row! { "title" => format!("{}.", task["title"].as_str().unwrap()) },
            None,
        )
        .unwrap();
    }

    #[test]
    fn retired_plan_is_not_offered_until_it_is_reactivated() {
        let mut db = memory();
        let plan = add(&mut db, row! { "plan_year" => 2027 }).unwrap();
        assert!(retire(&mut db, &plan, row! { "retired_on" => "2026-01-01" }, &[], None, None).is_err());
        retire_now(&mut db, &plan, &[]).unwrap();
        assert!(selectable(&db, 2027, today()).unwrap().is_empty());
        let ann = customer(&mut db, "Ann");
        let patch = row! { "customer_id" => ann, "plan_id" => plan, "unmatched_reason" => "r" };
        assert!(crate::records::policies::save(&mut db, None, patch, None).is_err());
        reactivate(&mut db, &plan).unwrap();
        assert_eq!(selectable(&db, 2027, today()).unwrap().len(), 1);
        let label: String = db
            .query_row("SELECT label FROM change WHERE row_id = ?1 AND label LIKE 'Retire%'", [&plan], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(label.ends_with("Reason: Discontinued"));
    }

    #[test]
    fn plan_with_policies_is_not_deleted() {
        let mut db = memory();
        let plan = add(&mut db, Row::new()).unwrap();
        let ann = customer(&mut db, "Ann");
        sold(&mut db, &ann, &plan, Row::new());
        assert_eq!(delete(&mut db, &plan).unwrap_err(), AppError::InUse { count: 1 });
        let unused = add(&mut db, Row::new()).unwrap();
        let receipt = delete(&mut db, &unused).unwrap();
        undo(&mut db, &receipt.batch).unwrap();
        assert!(live(&db, "plan", &unused).is_ok());
    }
}
