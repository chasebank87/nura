//! Customers and their status. This is the pattern for the other record modules.

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Batch, Receipt, Row, commands::linked, consent, counties, date, live, one_of, only, parse_date, policies,
    protected, rows, text, today,
};
use crate::{
    app::{App, read, write},
    error::{Reason, Result, invalid},
    row,
};

const STATUSES: &[&str] = &["lead", "prospect", "client", "inactive"];
const EDITABLE: &[&str] = &[
    "first_name",
    "last_name",
    // A whole name is split into the two. Imports and older callers send one.
    "name",
    "email",
    "phone",
    "address",
    "zip",
    "county_fips",
    "birth_date",
    // The carrier's number for the person, such as H12345678. Not the number of a policy.
    "member_id",
    "current_coverage",
    "notes",
    "join_date",
    "status",
];

fn validate(patch: &mut Row) -> Result<()> {
    only(patch, EDITABLE)?;
    text(patch, "name", 200, false)?;
    text(patch, "first_name", 100, false)?;
    text(patch, "last_name", 100, false)?;
    text(patch, "email", 254, false)?;
    text(patch, "phone", 50, false)?;
    text(patch, "address", 500, false)?;
    text(patch, "zip", 10, false)?;
    text(patch, "county_fips", 5, false)?;
    text(patch, "current_coverage", 500, false)?;
    text(patch, "notes", 20_000, false)?;
    text(patch, "member_id", 30, false)?;
    date(patch, "birth_date")?;
    date(patch, "join_date")?;
    one_of(patch, "status", STATUSES)?;
    contact(patch)?;
    if let Some(Value::String(zip)) = patch.get("zip") {
        let parts: Vec<&str> = zip.split('-').collect();
        let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
        if !(digits(parts[0], 5) && (parts.len() == 1 || parts.len() == 2 && digits(parts[1], 4))) {
            return invalid("zip", Reason::Format);
        }
    }
    if let Some(Value::String(id)) = patch.get("member_id") {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ' ') {
            return invalid("member_id", Reason::Format);
        }
        // A Social Security number or Medicare ID is sealed in its own place, never kept here.
        if protected::FIELDS.iter().any(|f| protected::parse(*f, id).is_ok()) {
            return invalid("member_id", Reason::NotAllowed);
        }
    }
    if let Some(Value::String(county)) = patch.get("county_fips")
        && !counties::known(county)
    {
        return invalid("county_fips", Reason::NotAllowed);
    }
    if let Some(born) = patch.get("birth_date").and_then(Value::as_str).and_then(parse_date)
        && born > today()
    {
        return invalid("birth_date", Reason::Future);
    }
    Ok(())
}

/// Checks an email address and phone number that were already trimmed.
pub fn contact(patch: &Row) -> Result<()> {
    if let Some(Value::String(email)) = patch.get("email") {
        let parts: Vec<&str> = email.split('@').collect();
        let ok = matches!(parts[..], [user, domain] if !user.is_empty() && domain.contains('.')
            && !domain.starts_with('.') && !domain.ends_with('.'));
        if !ok || email.contains(char::is_whitespace) {
            return invalid("email", Reason::Format);
        }
    }
    if let Some(Value::String(phone)) = patch.get("phone")
        && !(7..=15).contains(&phone.chars().filter(char::is_ascii_digit).count())
    {
        return invalid("phone", Reason::Format);
    }
    Ok(())
}

/// Names of the fields that still need a check.
pub fn flags(review: &Value) -> Vec<String> {
    review.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

/// The flags that are left once the user has answered one.
pub fn unflag(review: &Value, field: &str) -> String {
    let mut left = flags(review);
    left.retain(|f| f != field);
    serde_json::to_string(&left).unwrap_or_else(|_| "[]".into())
}

pub fn record_status(
    batch: &Batch,
    customer: &str,
    old: Option<&str>,
    new: &str,
    reason: Option<&str>,
    automatic: bool,
    policy: Option<&str>,
) -> Result<()> {
    batch.create(
        "status_history",
        row! {
            "customer_id" => customer, "old_status" => old, "new_status" => new,
            "entered_at" => crate::vault::attempts::now(), "reason" => reason,
            "automatic" => automatic, "policy_id" => policy,
        },
    )?;
    Ok(())
}

#[allow(dead_code)] // For other record modules and tests that don't touch consent.
pub fn save(
    db: &mut Connection,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    interests: Option<Vec<String>>,
) -> Result<Receipt> {
    save_all(db, id, patch, expected, interests, None)
}

/// Adds a customer inside a larger action. `patch` must pass `check_new` first.
pub fn create(batch: &Batch, patch: Row) -> Result<String> {
    let status = patch["status"].as_str().unwrap_or("lead").to_owned();
    let id = batch.create("customer", patch)?;
    record_status(batch, &id, None, &status, None, false, None)?;
    Ok(id)
}

/// Fills the required values of a new customer and validates the rest.
pub fn check_new(patch: &mut Row) -> Result<()> {
    patch.entry("status").or_insert("lead".into());
    validate(patch)?;
    if NAMES.iter().all(|f| patch.get(*f).is_none_or(Value::is_null)) {
        // The form sends the parts. An import or a scan has a whole name.
        let parts = patch.contains_key("first_name") || patch.contains_key("last_name");
        return invalid(if parts { "first_name" } else { "name" }, Reason::Required);
    }
    Ok(())
}

/// The columns that hold a customer's name. `name` is always the other two joined.
pub const NAMES: [&str; 3] = ["first_name", "last_name", "name"];

/// Endings that belong with the last name.
pub(crate) const SUFFIXES: &[&str] = &["jr", "sr", "ii", "iii", "iv", "v", "md", "phd", "esq", "dds", "cpa"];

/// The first and last name in a whole name. "Last, First" is read in that order. Otherwise the last word is
/// the last name, with a suffix such as "Jr." kept on it. One word is a first name.
pub fn split(whole: &str) -> (Option<String>, Option<String>) {
    let some = |s: &str| {
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        (!s.is_empty()).then_some(s)
    };
    let suffix = |w: &str| SUFFIXES.contains(&w.trim_matches(['.', ',']).to_lowercase().as_str());
    if let Some((last, first)) = whole.split_once(',')
        && !first.contains(',')
        && some(first).is_some_and(|f| !f.split_whitespace().all(suffix))
        && some(last).is_some()
    {
        return (some(first), some(last));
    }
    let words: Vec<&str> = whole.split([' ', '\t', '\n', ',']).filter(|w| !w.is_empty()).collect();
    let mut at = words.len().saturating_sub(1);
    while at > 1 && suffix(words[at]) {
        at -= 1;
    }
    match words.len() {
        0 => (None, None),
        1 => (some(words[0]), None),
        _ => (some(&words[..at].join(" ")), some(&words[at..].join(" "))),
    }
}

/// The whole name from its parts.
pub fn join(first: Option<&str>, last: Option<&str>) -> String {
    [first, last].into_iter().flatten().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" ")
}

/// Keeps the three name columns of a customer row in step. The parts win when a change has them. A change with
/// only a whole name is split. `before` is the row as it is now, for a change to one part.
pub fn settle_names(patch: &mut Row, before: Option<&Row>) -> Result<()> {
    let part = |patch: &Row, field: &str| match patch.get(field) {
        Some(value) => value.as_str().map(str::to_owned),
        None => before.and_then(|b| b[field].as_str().map(str::to_owned)),
    };
    if patch.contains_key("first_name") || patch.contains_key("last_name") {
        let (first, last) = (part(patch, "first_name"), part(patch, "last_name"));
        let whole = join(first.as_deref(), last.as_deref());
        if whole.is_empty() {
            return invalid("first_name", Reason::Required);
        }
        patch.insert("name".into(), whole.into());
    } else if let Some(whole) = patch.get("name") {
        let Some(whole) = whole.as_str().filter(|w| !w.trim().is_empty()) else {
            return invalid("name", Reason::Required);
        };
        let (first, last) = split(whole);
        patch.insert("name".into(), join(first.as_deref(), last.as_deref()).into());
        patch.insert("first_name".into(), first.into());
        patch.insert("last_name".into(), last.into());
    }
    Ok(())
}

/// Splits the names of customers saved before there were parts. Undo images go when the vault opens, so only
/// the rows need it. The last word is the last name here; the user can fix a name with a suffix.
pub const NAME_PARTS: &str = "
ALTER TABLE customer ADD COLUMN first_name TEXT;
ALTER TABLE customer ADD COLUMN last_name TEXT;
UPDATE customer SET
    first_name = CASE WHEN instr(trim(name), ' ') = 0 THEN trim(name)
        ELSE rtrim(rtrim(trim(name), replace(trim(name), ' ', '')), ' ') END,
    last_name = CASE WHEN instr(trim(name), ' ') = 0 THEN NULL
        ELSE substr(trim(name), length(rtrim(trim(name), replace(trim(name), ' ', ''))) + 1) END;
CREATE INDEX customer_last_name ON customer (last_name COLLATE NOCASE, first_name COLLATE NOCASE) WHERE deleted_at IS NULL;
";

/// The carrier's member ID of a customer. Scans kept it as the policy number before, so a customer whose
/// policies have one number of that shape gets it. The policies keep their number.
pub const MEMBER_ID: &str = "
ALTER TABLE customer ADD COLUMN member_id TEXT;
UPDATE customer SET member_id = (
    SELECT min(p.policy_number) FROM policy p
    WHERE p.customer_id = customer.id AND p.deleted_at IS NULL
        AND p.policy_number GLOB '[A-Z][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'
)
WHERE (
    SELECT count(DISTINCT p.policy_number) FROM policy p
    WHERE p.customer_id = customer.id AND p.deleted_at IS NULL
        AND p.policy_number GLOB '[A-Z][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'
) = 1;
CREATE INDEX customer_member_id ON customer (member_id) WHERE deleted_at IS NULL AND member_id IS NOT NULL;
";

pub fn save_all(
    db: &mut Connection,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    interests: Option<Vec<String>>,
    consent: Option<Row>,
) -> Result<Receipt> {
    let batch = Batch::begin(db, if id.is_some() { "Edit customer" } else { "Add customer" })?;
    let id = save_in(&batch, id, patch, expected, interests)?;
    if let Some(consent) = consent.filter(|c| !c.is_empty()) {
        consent::apply(&batch, &id, consent, None)?;
    }
    batch.commit(Some(id))
}

/// Saves a customer as part of a larger action and returns its ID.
pub fn save_in(
    batch: &Batch,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
    interests: Option<Vec<String>>,
) -> Result<String> {
    // A marked value that a new form would refuse may stay while it is untouched.
    if let Some(id) = &id {
        let before = live(&batch.tx, "customer", id)?;
        patch.retain(|k, v| before.get(k) != Some(v));
        validate(&mut patch)?;
        let mut review = before["review"].clone();
        for field in patch.keys() {
            let field = if NAMES.contains(&field.as_str()) { "name" } else { field };
            review = unflag(&review, field).into();
        }
        if flags(&review) != flags(&before["review"]) {
            patch.insert("review".into(), review);
        }
    } else {
        check_new(&mut patch)?;
    }
    let id = match id {
        Some(id) => {
            let old = live(&batch.tx, "customer", &id)?;
            batch.update("customer", &id, &patch, expected)?;
            if let Some(new) = patch.get("status").and_then(Value::as_str) {
                record_status(batch, &id, old["status"].as_str(), new, Some("Set by hand"), false, None)?;
            }
            id
        }
        None => create(batch, patch)?,
    };
    if let Some(wanted) = interests {
        set_interests(batch, &id, wanted)?;
    }
    Ok(id)
}

fn set_interests(batch: &Batch, customer: &str, mut wanted: Vec<String>) -> Result<()> {
    wanted.sort();
    wanted.dedup();
    for row in rows(
        &batch.tx,
        "SELECT id, plan_type_id FROM customer_interest WHERE customer_id = ?1 AND deleted_at IS NULL",
        [customer],
    )? {
        let plan_type = row["plan_type_id"].as_str().unwrap_or_default();
        match wanted.iter().position(|w| w == plan_type) {
            Some(at) => drop(wanted.remove(at)),
            None => batch.trash("customer_interest", row["id"].as_str().unwrap_or_default())?,
        }
    }
    for plan_type in wanted {
        live(&batch.tx, "plan_type", &plan_type)?;
        batch.create("customer_interest", row! { "customer_id" => customer, "plan_type_id" => plan_type })?;
    }
    Ok(())
}

/// True, false, or unknown when an active policy has no effective date.
pub fn in_force(db: &Connection, customer: &str) -> Result<Option<bool>> {
    in_force_on(db, customer, today())
}

/// The same on a given local day.
pub fn in_force_on(db: &Connection, customer: &str, day: NaiveDate) -> Result<Option<bool>> {
    let day = day.to_string();
    let found = rows(
        db,
        "SELECT status, ever_active, effective_date, end_date FROM policy
         WHERE customer_id = ?1 AND deleted_at IS NULL AND ever_active = 1",
        [customer],
    )?;
    let mut unknown = false;
    for p in found {
        let active = p["status"] == "active";
        match (p["effective_date"].as_str(), p["end_date"].as_str()) {
            (None, _) if active => unknown = true,
            (Some(start), Some(end)) if start <= day.as_str() && day.as_str() <= end => {
                return Ok(Some(true));
            }
            (Some(start), None) if active && start <= day.as_str() => return Ok(Some(true)),
            (Some(_), None) if !active => unknown = true,
            _ => {}
        }
    }
    Ok(if unknown { None } else { Some(false) })
}

/// Applies the automatic status rule. Call it in the same batch as any policy change.
/// Only a change in whether coverage is in force moves the status.
pub fn evaluate_status(batch: &Batch, customer: &str, policy: Option<&str>) -> Result<()> {
    evaluate(batch, customer, policy, false, today())
}

/// The same on a given local day.
pub fn evaluate_status_on(batch: &Batch, customer: &str, policy: Option<&str>, day: NaiveDate) -> Result<()> {
    evaluate(batch, customer, policy, false, day)
}

/// The same after an undo. A customer who was a client before gets that status back without a new entry in
/// the history, because nothing new happened.
pub fn evaluate_after_undo(batch: &Batch, customer: &str) -> Result<()> {
    evaluate(batch, customer, None, true, today())
}

/// What names an automatic status change, from synced data alone, never the local date.
///
/// For a change to in force: the first start among the policies in force, and how many times coverage
/// stopped before, as live automatic history rows. A policy restored from Trash has the dates it had the
/// first time, and without the count the second change would share the first one's id and leave no row.
///
/// For a change out of it: the last end that passed, and the Trash batches that hold the customer's
/// policies, because a change caused by Trash has no date of its own.
///
/// Two devices on different local days, or in time zones 10 hours apart, find the same text.
fn transition_day(db: &Connection, customer: &str, now_in_force: bool, day: NaiveDate) -> Result<String> {
    let day = day.to_string();
    if now_in_force {
        let found: Option<String> = db.query_row(
            "SELECT min(effective_date) FROM policy WHERE customer_id = ?1 AND deleted_at IS NULL
             AND ever_active = 1 AND effective_date <= ?2
             AND ((end_date IS NOT NULL AND ?2 <= end_date) OR (end_date IS NULL AND status = 'active'))",
            rusqlite::params![customer, day],
            |r| r.get(0),
        )?;
        let stopped = super::count(
            db,
            "SELECT count(*) FROM status_history WHERE customer_id = ?1 AND deleted_at IS NULL
             AND automatic = 1 AND new_status = 'inactive'",
            [customer],
        )?;
        return Ok(format!("{}|{stopped}", found.unwrap_or_default()));
    }
    let ended: Option<String> = db.query_row(
        "SELECT max(end_date) FROM policy WHERE customer_id = ?1 AND deleted_at IS NULL
         AND ever_active = 1 AND end_date < ?2",
        rusqlite::params![customer, day],
        |r| r.get(0),
    )?;
    let mut trashed: Vec<String> = db
        .prepare_cached(
            "SELECT DISTINCT deleted_batch FROM policy WHERE customer_id = ?1 AND ever_active = 1
             AND deleted_at IS NOT NULL AND deleted_batch IS NOT NULL",
        )?
        .query_map([customer], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    trashed.sort();
    Ok(format!("{}|{}", ended.unwrap_or_default(), trashed.join(",")))
}

/// The history row of an automatic status change. Its id comes from the customer, the new status and the
/// day of the change, so every device writes the same row (`records::create_automatic`).
fn record_automatic(
    batch: &Batch,
    customer: &str,
    old: &str,
    new: &str,
    policy: Option<&str>,
    on: &str,
) -> Result<()> {
    let id = super::automatic_id(&["status", customer, new, on]);
    super::create_automatic(
        batch,
        "status_history",
        row! {
            "id" => id, "customer_id" => customer, "old_status" => old, "new_status" => new,
            "entered_at" => crate::vault::attempts::now(), "reason" => None::<String>,
            "automatic" => true, "policy_id" => policy,
        },
    )
}

fn evaluate(
    batch: &Batch,
    customer: &str,
    policy: Option<&str>,
    undoing: bool,
    day: NaiveDate,
) -> Result<()> {
    let row = super::image(&batch.tx, "customer", customer)?;
    if !row["deleted_at"].is_null() {
        return Ok(());
    }
    let Some(now_in_force) = in_force_on(&batch.tx, customer, day)? else { return Ok(()) };
    let had = row["had_in_force"] == 1;
    let old = row["status"].as_str().unwrap_or("lead").to_owned();
    let mut patch = row! { "had_in_force" => i64::from(now_in_force) };
    let new = match (had, now_in_force) {
        (false, true) => "client",
        (true, false) if old == "client" => "inactive",
        _ => old.as_str(),
    };
    if row["status_pinned"] == 0 && new != old {
        patch.insert("status".into(), new.into());
        if !(undoing && now_in_force && row["was_client"] == 1) {
            let on = transition_day(&batch.tx, customer, now_in_force, day)?;
            record_automatic(batch, customer, &old, new, policy, &on)?;
        }
    }
    if now_in_force {
        patch.insert("was_client".into(), 1.into());
    }
    batch.update("customer", customer, &patch, None)?;
    Ok(())
}

/// Catches effective and end dates that passed. Runs at unlock and when the local day changes.
pub fn evaluate_all(db: &mut Connection) -> Result<()> {
    evaluate_all_on(db, today())
}

/// The same on a given local day.
pub fn evaluate_all_on(db: &mut Connection, day: NaiveDate) -> Result<()> {
    let batch = Batch::begin(db, AUTOMATIC_LABEL)?;
    evaluate_all_in_on(&batch, day)?;
    batch.commit(None)?;
    Ok(())
}

/// The label of a batch the status rule writes by itself.
pub const AUTOMATIC_LABEL: &str = "Automatic status update";

/// The same inside another change, such as a restore.
pub fn evaluate_all_in(batch: &Batch) -> Result<()> {
    evaluate_all_in_on(batch, today())
}

fn evaluate_all_in_on(batch: &Batch, day: NaiveDate) -> Result<()> {
    for row in rows(
        &batch.tx,
        "SELECT customer_id AS id FROM policy WHERE deleted_at IS NULL AND ever_active = 1
         UNION SELECT id FROM customer WHERE deleted_at IS NULL AND had_in_force = 1",
        [],
    )? {
        evaluate_status_on(batch, row["id"].as_str().unwrap_or_default(), None, day)?;
    }
    Ok(())
}

pub fn set_pinned(db: &mut Connection, id: &str, pinned: bool) -> Result<Receipt> {
    let batch = Batch::begin(db, if pinned { "Pin status" } else { "Unpin status" })?;
    batch.update("customer", id, &row! { "status_pinned" => i64::from(pinned) }, None)?;
    if !pinned && let Some(now_in_force) = in_force(&batch.tx, id)? {
        let row = live(&batch.tx, "customer", id)?;
        let old = row["status"].as_str().unwrap_or("lead").to_owned();
        let new = match (now_in_force, row["was_client"] == 1) {
            (true, _) => "client",
            (false, true) => "inactive",
            (false, false) => old.as_str(),
        };
        if new != old {
            batch.update("customer", id, &row! { "status" => new }, None)?;
            record_status(&batch, id, Some(&old), new, Some("Unpinned"), true, None)?;
        }
    }
    batch.commit(Some(id.to_owned()))
}

#[derive(Serialize)]
pub struct Customer {
    record: Row,
    interests: Vec<String>,
    history: Vec<Row>,
    proofs: Vec<Row>,
    protected: Vec<Row>,
    next_follow_up: Option<String>,
}

pub fn get(db: &Connection, id: &str) -> Result<Customer> {
    Ok(Customer {
        record: live(db, "customer", id)?,
        interests: rows(
            db,
            "SELECT plan_type_id FROM customer_interest WHERE customer_id = ?1 AND deleted_at IS NULL",
            [id],
        )?
        .iter()
        .filter_map(|r| r["plan_type_id"].as_str().map(str::to_owned))
        .collect(),
        history: rows(
            db,
            "SELECT * FROM status_history WHERE customer_id = ?1 AND deleted_at IS NULL
             ORDER BY entered_at DESC, created_at DESC",
            [id],
        )?,
        proofs: rows(
            db,
            "SELECT p.id, p.date, p.plan_type_ids, d.id AS document_id, d.name AS document_name FROM appointment_proof p
             LEFT JOIN document d ON d.id = p.document_id AND d.deleted_at IS NULL
             WHERE p.customer_id = ?1 AND p.deleted_at IS NULL ORDER BY p.date DESC",
            [id],
        )?,
        protected: rows(db, "SELECT field, last4 FROM protected WHERE customer_id = ?1", [id])?,
        next_follow_up: rows(db, NEXT_FOLLOW_UP, [id])?
            .first()
            .and_then(|r| r["due_date"].as_str().map(str::to_owned)),
    })
}

const NEXT_FOLLOW_UP: &str = "SELECT min(due_date) AS due_date FROM task
    WHERE customer_id = ?1 AND is_follow_up = 1 AND state = 'open' AND deleted_at IS NULL";

const LIST: &str = "SELECT c.id, c.name, c.first_name, c.last_name, c.member_id, c.email, c.phone, c.zip, c.county_fips, c.birth_date, c.status,
        c.status_pinned, c.do_not_contact, c.permission, c.permission_refused, c.permission_channels, c.review, c.join_date, c.version,
        (SELECT min(t.due_date) FROM task t WHERE t.customer_id = c.id AND t.is_follow_up = 1
            AND t.state = 'open' AND t.deleted_at IS NULL) AS next_follow_up,
        (SELECT count(*) FROM policy p WHERE p.customer_id = c.id AND p.deleted_at IS NULL AND p.ever_active = 1
            AND p.effective_date <= ?1 AND (p.end_date >= ?1 OR (p.end_date IS NULL AND p.status = 'active'))) AS in_force,
        (SELECT json_group_array(i.plan_type_id) FROM customer_interest i
            WHERE i.customer_id = c.id AND i.deleted_at IS NULL) AS interests
    FROM customer c WHERE c.deleted_at IS NULL
    ORDER BY coalesce(c.last_name, c.first_name) COLLATE NOCASE, c.first_name COLLATE NOCASE, c.id";

/// What deleting a customer would do.
pub fn preview(db: &Connection, id: &str) -> Result<Value> {
    live(db, "customer", id)?;
    let documents = documents(db, id)?;
    let kept = documents.iter().filter(|(_, kept)| *kept).count();
    Ok(json!({
        "policies": linked(db, "policy", "customer_id", id)?,
        "tasks": linked(db, "task", "customer_id", id)?,
        "activities": linked(db, "activity", "customer_id", id)?,
        "attendance": linked(db, "event_attendee", "customer_id", id)?,
        "documents_removed": documents.len() - kept,
        "documents_kept": kept,
    }))
}

/// Documents linked to the customer or to a record that goes with them. True when another live record
/// uses the document, so it stays.
fn documents(db: &Connection, customer: &str) -> Result<Vec<(String, bool)>> {
    const SQL: &str = "WITH gone (kind, id) AS (
            SELECT 'customer', ?1
            UNION ALL SELECT 'policy', id FROM policy WHERE customer_id = ?1 AND deleted_at IS NULL
            UNION ALL SELECT 'task', id FROM task WHERE customer_id = ?1 AND deleted_at IS NULL
            UNION ALL SELECT 'activity', id FROM activity WHERE customer_id = ?1 AND deleted_at IS NULL
        ), here (kind, id) AS (
            SELECT 'customer', id FROM customer WHERE deleted_at IS NULL
            UNION ALL SELECT 'plan', id FROM plan WHERE deleted_at IS NULL
            UNION ALL SELECT 'policy', id FROM policy WHERE deleted_at IS NULL
            UNION ALL SELECT 'event', id FROM event WHERE deleted_at IS NULL
            UNION ALL SELECT 'task', id FROM task WHERE deleted_at IS NULL
            UNION ALL SELECT 'activity', id FROM activity WHERE deleted_at IS NULL
            EXCEPT SELECT kind, id FROM gone
        )
        SELECT DISTINCT d.id,
            EXISTS (SELECT 1 FROM document_link o JOIN here h ON h.kind = o.kind AND h.id = o.record_id
                WHERE o.document_id = d.id AND o.deleted_at IS NULL)
            OR EXISTS (SELECT 1 FROM appointment_proof p JOIN customer c ON c.id = p.customer_id
                WHERE p.document_id = d.id AND p.deleted_at IS NULL AND c.deleted_at IS NULL AND c.id <> ?1)
        FROM document_link l JOIN gone g ON g.kind = l.kind AND g.id = l.record_id
        JOIN document d ON d.id = l.document_id
        WHERE l.deleted_at IS NULL AND d.deleted_at IS NULL";
    Ok(db
        .prepare(SQL)?
        .query_map([customer], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let name = live(db, "customer", id)?["name"].as_str().unwrap_or_default().to_owned();
    let batch = Batch::begin(db, &format!("Delete {name}"))?;
    let documents = documents(&batch.tx, id)?;
    policies::trash_links(&batch, "customer", id)?;
    for kind in ["policy", "task", "activity"] {
        for record in super::ids(&batch.tx, kind, "customer_id", id)? {
            policies::trash_links(&batch, kind, &record)?;
        }
    }
    for (document, kept) in documents {
        if !kept {
            batch.trash("document", &document)?;
        }
    }
    for policy in super::ids(&batch.tx, "policy", "customer_id", id)? {
        batch.trash_where("event_policy", "policy_id", &policy)?;
    }
    for table in [
        "policy",
        "task",
        "activity",
        "customer_interest",
        "appointment_proof",
        "status_history",
        "consent_history",
    ] {
        batch.trash_where(table, "customer_id", id)?;
    }
    // Events keep their attendee entry, without the customer.
    for attendee in super::ids(&batch.tx, "event_attendee", "customer_id", id)? {
        batch.update("event_attendee", &attendee, &row! { "customer_id" => Value::Null }, None)?;
    }
    batch.trash("customer", id)?;
    batch.commit(Some(id.to_owned()))
}

#[tauri::command]
pub async fn customer_list(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, |db| rows(db, LIST, [today().to_string()])).await
}

#[tauri::command]
pub async fn customer_get(shared: App<'_>, id: String) -> Result<Customer> {
    read(&shared, move |db| get(db, &id)).await
}

#[tauri::command]
pub async fn customer_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    interests: Option<Vec<String>>,
    consent: Option<Row>,
) -> Result<Receipt> {
    write(&shared, move |db| save_all(db, id, patch, expected, interests, consent)).await
}

/// Plan types for interests and proof. Inactive ones are listed because old records can use them.
#[tauri::command]
pub async fn customer_plan_types(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, |db| {
        rows(db, "SELECT id, name, active FROM plan_type WHERE deleted_at IS NULL ORDER BY name", [])
    })
    .await
}

#[tauri::command]
pub async fn customer_pin(shared: App<'_>, id: String, pinned: bool) -> Result<Receipt> {
    write(&shared, move |db| set_pinned(db, &id, pinned)).await
}

#[tauri::command]
pub async fn customer_delete_preview(shared: App<'_>, id: String) -> Result<Value> {
    read(&shared, move |db| preview(db, &id)).await
}

#[tauri::command]
pub async fn customer_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{error::AppError, records::undo, vault::db::memory};
    use chrono::Days;

    fn add(db: &mut Connection, patch: Row) -> Result<String> {
        save(db, None, patch, None, None).map(|r| r.id.unwrap())
    }

    fn names(db: &Connection, id: &str) -> [Value; 3] {
        let row = live(db, "customer", id).unwrap();
        NAMES.map(|f| row[f].clone())
    }

    #[test]
    fn a_whole_name_splits_into_first_and_last() {
        let split = |s: &str| {
            let (first, last) = split(s);
            (first.unwrap_or_default(), last.unwrap_or_default())
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(split("Winifred Abbott"), pair("Winifred", "Abbott"));
        assert_eq!(split("  Mary Ann   Abbott "), pair("Mary Ann", "Abbott"));
        assert_eq!(split("Abbott, Mary Ann"), pair("Mary Ann", "Abbott"));
        assert_eq!(split("VAN DER BERG, PHILIPPA"), pair("PHILIPPA", "VAN DER BERG"));
        assert_eq!(split("Philippa Abbott Jr."), pair("Philippa", "Abbott Jr."));
        assert_eq!(split("Philippa Abbott III"), pair("Philippa", "Abbott III"));
        assert_eq!(split("Abbott, Jr."), pair("Abbott", "Jr."));
        assert_eq!(split("Cher"), pair("Cher", ""));
        assert_eq!(split("   "), pair("", ""));
    }

    #[test]
    fn the_whole_name_follows_its_parts() {
        let mut db = memory();
        let id = add(&mut db, row! { "first_name" => " Mary Ann ", "last_name" => "Abbott" }).unwrap();
        assert_eq!(names(&db, &id), ["Mary Ann", "Abbott", "Mary Ann Abbott"].map(Value::from));
        save(&mut db, Some(id.clone()), row! { "last_name" => "Quill" }, None, None).unwrap();
        assert_eq!(names(&db, &id), ["Mary Ann", "Quill", "Mary Ann Quill"].map(Value::from));
        save(&mut db, Some(id.clone()), row! { "last_name" => "" }, None, None).unwrap();
        assert_eq!(names(&db, &id), [Value::from("Mary Ann"), Value::Null, Value::from("Mary Ann")]);
        // A whole name from an import or an older caller is split.
        save(&mut db, Some(id.clone()), row! { "name" => "Abbott, Winifred" }, None, None).unwrap();
        assert_eq!(names(&db, &id), ["Winifred", "Abbott", "Winifred Abbott"].map(Value::from));
        // Undo puts all three back together.
        let receipt = save(&mut db, Some(id.clone()), row! { "first_name" => "Wynn" }, None, None).unwrap();
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(names(&db, &id), ["Winifred", "Abbott", "Winifred Abbott"].map(Value::from));
    }

    #[test]
    fn a_customer_needs_a_first_or_last_name() {
        let mut db = memory();
        let none = row! { "first_name" => " ", "last_name" => Value::Null };
        assert_eq!(add(&mut db, none).err(), invalid::<()>("first_name", Reason::Required).err());
        assert_eq!(
            add(&mut db, row! { "email" => "a@b.co" }).err(),
            invalid::<()>("name", Reason::Required).err()
        );
        let id = add(&mut db, row! { "last_name" => "Abbott" }).unwrap();
        assert_eq!(names(&db, &id), [Value::Null, Value::from("Abbott"), Value::from("Abbott")]);
        let both = row! { "first_name" => "", "last_name" => "" };
        assert_eq!(
            save(&mut db, Some(id.clone()), both, None, None).err(),
            invalid::<()>("first_name", Reason::Required).err()
        );
        let long = row! { "first_name" => "x".repeat(101) };
        assert_eq!(
            save(&mut db, Some(id), long, None, None).err(),
            invalid::<()>("first_name", Reason::TooLong).err()
        );
    }

    #[test]
    fn editing_a_part_answers_a_marked_name() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Winifred Abot" }).unwrap();
        db.execute("UPDATE customer SET review = '[\"name\",\"zip\"]' WHERE id = ?1", [&id]).unwrap();
        save(&mut db, Some(id.clone()), row! { "last_name" => "Abbott" }, None, None).unwrap();
        assert_eq!(flags(&live(&db, "customer", &id).unwrap()["review"]), ["zip"]);
    }

    #[test]
    fn the_list_is_in_order_of_last_name() {
        let mut db = memory();
        for name in [
            row! { "first_name" => "Zed", "last_name" => "Abbott" },
            row! { "name" => "Cher" },
            row! { "first_name" => "Ann", "last_name" => "quill" },
            row! { "first_name" => "Bea", "last_name" => "Quill" },
        ] {
            add(&mut db, name).unwrap();
        }
        let order: Vec<String> = rows(&db, LIST, [today().to_string()])
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap().into())
            .collect();
        assert_eq!(order, ["Zed Abbott", "Cher", "Ann quill", "Bea Quill"]);
    }

    fn policy(db: &mut Connection, customer: &str, start: i64, end: Option<i64>) -> String {
        let day = |offset: i64| {
            let d = today();
            let n = Days::new(offset.unsigned_abs());
            (if offset < 0 { d - n } else { d + n }).to_string()
        };
        let batch = Batch::begin(db, "Policy").unwrap();
        let id = batch
            .create("policy", row! {
                "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                "status" => "active", "ever_active" => 1, "effective_date" => day(start), "end_date" => end.map(day),
            })
            .unwrap();
        evaluate_status(&batch, customer, Some(&id)).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn status(db: &Connection, id: &str) -> String {
        live(db, "customer", id).unwrap()["status"].as_str().unwrap().to_owned()
    }

    #[test]
    fn name_alone_makes_a_lead_with_unknown_permission() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let customer = get(&db, &id).unwrap();
        assert_eq!(customer.record["status"], "lead");
        assert_eq!(customer.record["permission"], "unknown");
        assert!(customer.record["birth_date"].is_null());
        assert_eq!(customer.history.len(), 1);
    }

    #[test]
    fn bad_values_name_their_field() {
        let mut db = memory();
        for (field, value) in [
            ("email", "ruth@"),
            ("phone", "12"),
            ("birth_date", "2999-01-01"),
            ("status", "vip"),
            ("zip", "4504"),
            ("zip", "45040-1-2"),
            ("county_fips", "39000"),
            ("member_id", "H1234/5678"),
            ("member_id", "H12345678901234567890123456789X"),
            // Protected numbers are sealed in their own place.
            ("member_id", "123-45-6789"),
            ("member_id", "1EG4-TE5-MK73"),
        ] {
            let error = add(&mut db, row! { "name" => "A", field => value }).unwrap_err();
            assert!(matches!(error, AppError::Invalid { field: f, .. } if f == field), "{field}");
        }
        assert!(add(&mut db, row! { "name" => " " }).is_err());
        assert!(add(&mut db, row! { "name" => "A", "deleted_at" => 1 }).is_err());
        assert!(add(&mut db, row! { "name" => "A", "member_id" => "H12345678" }).is_ok());
    }

    #[test]
    fn untouched_legacy_value_stays_while_other_fields_change() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        db.execute("UPDATE customer SET phone = 'x12' WHERE id = ?1", [&id]).unwrap();
        save(&mut db, Some(id.clone()), row! { "phone" => "x12", "notes" => "n" }, None, None).unwrap();
        assert_eq!(get(&db, &id).unwrap().record["phone"], "x12");
        save(&mut db, Some(id.clone()), row! { "phone" => "" }, None, None).unwrap();
        assert!(get(&db, &id).unwrap().record["phone"].is_null());
    }

    #[test]
    fn editing_a_flagged_value_clears_only_its_flag() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        db.execute("UPDATE customer SET phone = 'x12', zip = '1', review = '[\"phone\",\"zip\"]'", [])
            .unwrap();
        let review = |db: &Connection| live(db, "customer", &id).unwrap()["review"].clone();
        save(&mut db, Some(id.clone()), row! { "notes" => "n", "zip" => "1" }, None, None).unwrap();
        assert_eq!(review(&db), r#"["phone","zip"]"#);
        save(&mut db, Some(id.clone()), row! { "phone" => "555-010-0100" }, None, None).unwrap();
        assert_eq!(review(&db), r#"["zip"]"#);
    }

    #[test]
    fn unknown_zip_is_saved_and_the_county_stays_unknown() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann", "zip" => "45040-1234" }).unwrap();
        assert!(live(&db, "customer", &id).unwrap()["county_fips"].is_null());
        save(&mut db, Some(id.clone()), row! { "county_fips" => "39165" }, None, None).unwrap();
        assert_eq!(live(&db, "customer", &id).unwrap()["county_fips"], "39165");
    }

    #[test]
    fn choosing_a_status_records_old_and_new_and_does_not_pin() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        save(&mut db, Some(id.clone()), row! { "status" => "prospect" }, None, None).unwrap();
        let customer = get(&db, &id).unwrap();
        let entry = customer.history.iter().find(|h| h["new_status"] == "prospect").unwrap();
        assert_eq!((&entry["old_status"], &entry["reason"]), (&json!("lead"), &json!("Set by hand")));
        assert!(entry["entered_at"].as_i64().is_some_and(|at| at > 0));
        assert_eq!(customer.record["status_pinned"], 0);
    }

    #[test]
    fn next_follow_up_is_the_earliest_open_one() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let batch = Batch::begin(&mut db, "Tasks").unwrap();
        let mut made = vec![];
        for (date, mark) in [("2026-03-01", 1), ("2026-02-01", 1), ("2026-01-01", 0)] {
            made.push(
                batch
                    .create(
                        "task",
                        row! { "title" => "t", "due_date" => date, "customer_id" => id, "is_follow_up" => mark },
                    )
                    .unwrap(),
            );
        }
        batch.commit(None).unwrap();
        let next = |db: &Connection| get(db, &id).unwrap().next_follow_up;
        assert_eq!(next(&db).as_deref(), Some("2026-02-01"));
        db.execute("UPDATE task SET state = 'completed' WHERE id = ?1", [&made[1]]).unwrap();
        assert_eq!(next(&db).as_deref(), Some("2026-03-01"));
        db.execute("UPDATE task SET state = 'completed'", []).unwrap();
        assert_eq!(next(&db), None);
    }

    #[test]
    fn new_customer_and_consent_are_saved_together_or_not_at_all() {
        let mut db = memory();
        let bad = Some(row! { "permission" => "granted" });
        assert!(save_all(&mut db, None, row! { "name" => "Ann" }, None, None, bad).is_err());
        assert_eq!(super::super::count(&db, "SELECT count(*) FROM customer", []).unwrap(), 0);
        let good = Some(row! { "permission" => "denied" });
        let id = save_all(&mut db, None, row! { "name" => "Ann" }, None, None, good).unwrap().id.unwrap();
        assert_eq!(live(&db, "customer", &id).unwrap()["permission"], "denied");
    }

    #[test]
    fn prospect_becomes_client_then_inactive_when_coverage_ends() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann", "status" => "prospect" }).unwrap();
        let p = policy(&mut db, &id, -10, None);
        assert_eq!(status(&db, &id), "client");
        db.execute(
            "UPDATE policy SET status = 'cancelled', end_date = ?1 WHERE id = ?2",
            [today().to_string(), p.clone()],
        )
        .unwrap();
        evaluate_all(&mut db).unwrap();
        assert_eq!(status(&db, &id), "client", "today is still covered");
        db.execute(
            "UPDATE policy SET end_date = ?1 WHERE id = ?2",
            [(today() - Days::new(1)).to_string(), p],
        )
        .unwrap();
        evaluate_all(&mut db).unwrap();
        assert_eq!(status(&db, &id), "inactive");
    }

    #[test]
    fn future_or_undated_policy_changes_nothing_yet() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let p = policy(&mut db, &id, 5, None);
        assert_eq!(status(&db, &id), "lead");
        db.execute("UPDATE policy SET effective_date = NULL WHERE id = ?1", [p]).unwrap();
        evaluate_all(&mut db).unwrap();
        assert_eq!(status(&db, &id), "lead");
    }

    #[test]
    fn pinned_status_stays_and_unpinning_applies_the_rule() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        set_pinned(&mut db, &id, true).unwrap();
        policy(&mut db, &id, -1, None);
        assert_eq!(status(&db, &id), "lead");
        set_pinned(&mut db, &id, false).unwrap();
        assert_eq!(status(&db, &id), "client");
    }

    #[test]
    fn interests_match_the_final_choice() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let mut set = |v: &[&str]| {
            let wanted = v.iter().map(|s| s.to_string()).collect();
            save(&mut db, Some(id.clone()), Row::new(), None, Some(wanted)).unwrap();
        };
        set(&["pt-drug", "pt-drug", "pt-ltc"]);
        set(&["pt-ltc", "pt-advantage"]);
        let mut now = get(&db, &id).unwrap().interests;
        now.sort();
        assert_eq!(now, ["pt-advantage", "pt-ltc"]);
    }

    #[test]
    fn a_document_goes_with_the_customer_unless_another_live_record_uses_it() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let other = add(&mut db, row! { "name" => "Bea" }).unwrap();
        let sold = policy(&mut db, &id, -1, None);
        let batch = Batch::begin(&mut db, "Documents").unwrap();
        let gone = batch
            .create("activity", row! { "type_id" => "at-call", "date" => "2026-01-01", "customer_id" => id })
            .unwrap();
        let document = |links: &[(&str, &str)]| {
            let document = batch.create("document", row! { "name" => "d" }).unwrap();
            for (kind, record) in links {
                batch
                    .create(
                        "document_link",
                        row! { "document_id" => document, "kind" => kind, "record_id" => record },
                    )
                    .unwrap();
            }
            document
        };
        let application = document(&[("customer", &id), ("policy", &sold)]);
        let on_policy = document(&[("policy", &sold)]);
        let dangling = document(&[("customer", &id), ("activity", &gone)]);
        let shared = document(&[("customer", &id), ("customer", &other)]);
        batch.trash("activity", &gone).unwrap();
        batch.commit(None).unwrap();
        let seen = preview(&db, &id).unwrap();
        assert_eq!((&seen["documents_removed"], &seen["documents_kept"]), (&json!(3), &json!(1)));
        let receipt = delete(&mut db, &id).unwrap();
        for id in [&application, &on_policy, &dangling] {
            assert!(live(&db, "document", id).is_err());
        }
        assert!(live(&db, "document", &shared).is_ok());
        super::super::restore(&mut db, &receipt.batch).unwrap();
        for id in [&application, &on_policy, &dangling] {
            assert!(live(&db, "document", id).is_ok());
        }
        let links = "SELECT count(*) FROM document_link WHERE deleted_at IS NULL";
        assert_eq!(super::super::count(&db, links, []).unwrap(), 7);
    }

    #[test]
    fn undo_looks_at_the_coverage_that_is_left() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let sell = |db: &mut Connection| {
            let batch = Batch::begin(db, "Policy").unwrap();
            let policy = batch
                .create(
                    "policy",
                    row! {
                        "customer_id" => id, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                        "status" => "active", "ever_active" => 1, "effective_date" => today().to_string(),
                    },
                )
                .unwrap();
            evaluate_status(&batch, &id, Some(&policy)).unwrap();
            (policy, batch.commit(None).unwrap().batch)
        };
        let steps = |db: &Connection| {
            let sql = "SELECT count(*) FROM status_history WHERE deleted_at IS NULL";
            super::super::count(db, sql, []).unwrap()
        };
        let had = |db: &Connection| live(db, "customer", &id).unwrap()["had_in_force"].clone();
        let (_, first) = sell(&mut db);
        let (one, _) = sell(&mut db);
        undo(&mut db, &first).unwrap();
        assert_eq!((status(&db, &id).as_str(), had(&db)), ("client", json!(1)));
        let (two, _) = sell(&mut db);
        let before = steps(&db);
        let gone = [&one, &two].map(|p| policies::delete(&mut db, p).unwrap().batch);
        assert_eq!((status(&db, &id).as_str(), steps(&db)), ("inactive", before + 1));
        undo(&mut db, &gone[0]).unwrap();
        assert_eq!((status(&db, &id).as_str(), had(&db)), ("client", json!(1)));
        assert_eq!(steps(&db), before + 1, "nothing new happened");
        undo(&mut db, &gone[1]).unwrap();
        assert_eq!((status(&db, &id).as_str(), steps(&db)), ("client", before));
        // A status set by hand after the deletion is still not overwritten.
        policies::delete(&mut db, &one).unwrap();
        let last = policies::delete(&mut db, &two).unwrap().batch;
        save(&mut db, Some(id.clone()), row! { "status" => "prospect" }, None, None).unwrap();
        assert_eq!(undo(&mut db, &last), Err(AppError::Conflict));
    }

    #[test]
    fn delete_keeps_event_attendance_and_undo_brings_everything_back() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" }).unwrap();
        let p = policy(&mut db, &id, -1, None);
        let batch = Batch::begin(&mut db, "Event").unwrap();
        let event = batch
            .create("event", row! { "name" => "E", "kind" => "seminar", "date" => "2026-01-01" })
            .unwrap();
        let attendee = batch
            .create("event_attendee", row! { "event_id" => event, "customer_id" => id, "name" => "Ann" })
            .unwrap();
        batch.commit(None).unwrap();
        assert_eq!(preview(&db, &id).unwrap()["policies"], 1);
        let receipt = delete(&mut db, &id).unwrap();
        assert!(live(&db, "policy", &p).is_err());
        assert!(live(&db, "event_attendee", &attendee).unwrap()["customer_id"].is_null());
        undo(&mut db, &receipt.batch).unwrap();
        assert!(live(&db, "policy", &p).is_ok());
        assert_eq!(live(&db, "event_attendee", &attendee).unwrap()["customer_id"], id);
    }
}
