//! Permission to Contact (PTC), the outreach guard and Scope of Appointment (SOA).

use std::ffi::{CString, c_char};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    Batch, Receipt, Row, counties, date, live, one_of, only, parse_date, reports::export, rows, text, today,
};
use crate::{
    app::{App, blocking, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
    vault::attempts::now,
};

/// Earlier permission answers. The customer row holds only the current one.
pub const MIGRATION: &str = "CREATE TABLE consent_history (
    id TEXT PRIMARY KEY, customer_id TEXT NOT NULL REFERENCES customer ON DELETE CASCADE,
    permission TEXT NOT NULL, refused INTEGER NOT NULL, channels TEXT NOT NULL, date TEXT, source TEXT,
    do_not_contact INTEGER NOT NULL, entered_at INTEGER,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX consent_history_customer ON consent_history (customer_id);";

// SAFETY: these match swift/macos/Customers.swift and swift/ios/Customers.swift. Swift keeps no pointer after returning.
unsafe extern "C" {
    fn ns_open_contact(url: *const c_char) -> bool;
    // iOS has no save panel. Exports go to the share sheet (records/handoff.rs).
    #[cfg(target_os = "macos")]
    pub fn ns_choose_save(name: *const c_char, out: *mut u8, cap: isize) -> isize;
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Call,
    Text,
    Email,
    Mail,
}

impl Channel {
    fn name(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Text => "text",
            Self::Email => "email",
            Self::Mail => "mail",
        }
    }
}

const CHANNELS: [Channel; 4] = [Channel::Call, Channel::Text, Channel::Email, Channel::Mail];

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allowed,
    Warn,
    Blocked,
}

/// The rule that decided.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Granted,
    DoNotContact,
    Denied,
    RefusalUnverified,
    ChannelNotAllowed,
    Unknown,
    Unverified,
    NoAddress,
    LeavesApp,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Decision {
    pub verdict: Verdict,
    pub why: Why,
}

fn channels(row: &Row) -> Vec<String> {
    row["permission_channels"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

/// Decides from a customer row. Anything unreadable counts as not allowed.
pub fn decide(row: &Row, channel: Channel) -> Decision {
    let blocked = |why| Decision { verdict: Verdict::Blocked, why };
    let warn = |why| Decision { verdict: Verdict::Warn, why };
    if row["do_not_contact"] != 0 {
        return blocked(Why::DoNotContact);
    }
    if row["permission_refused"] != 0 {
        return blocked(Why::RefusalUnverified);
    }
    match row["permission"].as_str() {
        Some("granted") if channels(row).iter().any(|c| c == channel.name()) => {
            Decision { verdict: Verdict::Allowed, why: Why::Granted }
        }
        Some("granted") => blocked(Why::ChannelNotAllowed),
        Some("unknown") => warn(Why::Unknown),
        Some("unverified") => warn(Why::Unverified),
        _ => blocked(Why::Denied),
    }
}

/// May this customer be contacted for outreach? Bulk work may include only `Allowed`.
/// A single contact may go ahead on `Warn` after the user confirms. A service task is never
/// blocked, so show the verdict and carry on.
pub fn check(db: &Connection, customer: &str, channel: Channel) -> Result<Verdict> {
    Ok(decide(&live(db, "customer", customer)?, channel).verdict)
}

#[derive(Serialize)]
pub struct Person {
    id: String,
    name: String,
    why: Why,
}

#[derive(Serialize)]
pub struct Review {
    included: Vec<Person>,
    excluded: Vec<Person>,
}

/// Splits a selection for a batch. A service batch leaves nobody out, and `why` carries its warnings.
pub fn review(db: &Connection, ids: &[String], channel: Channel, service: bool) -> Result<Review> {
    let mut out = Review { included: vec![], excluded: vec![] };
    for id in ids {
        let verdict = check(db, id, channel)?;
        let row = live(db, "customer", id)?;
        let person = Person { id: id.clone(), name: string(&row, "name"), why: decide(&row, channel).why };
        if service || verdict == Verdict::Allowed {
            out.included.push(person);
        } else {
            out.excluded.push(person);
        }
    }
    Ok(out)
}

fn string(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

/// A mailing also needs somewhere to send it.
pub fn mailing(db: &Connection, ids: &[String]) -> Result<Review> {
    let mut out = review(db, ids, Channel::Mail, false)?;
    for mut person in std::mem::take(&mut out.included) {
        if live(db, "customer", &person.id)?["address"].is_null() {
            person.why = Why::NoAddress;
            out.excluded.push(person);
        } else {
            out.included.push(person);
        }
    }
    Ok(out)
}

/// Only customers who allow mail. Cells can't run as spreadsheet formulas.
pub fn mailing_csv(db: &Connection, ids: &[String]) -> Result<(String, Review)> {
    let review = mailing(db, ids)?;
    let mut out = String::from("Name,Address,ZIP,County,State\r\n");
    for person in &review.included {
        let row = live(db, "customer", &person.id)?;
        let (county, state) = row["county_fips"].as_str().and_then(counties::find).unwrap_or(("", ""));
        let cells = [
            string(&row, "name"),
            string(&row, "address"),
            string(&row, "zip"),
            county.to_owned(),
            state.to_owned(),
        ];
        out.push_str(&cells.map(|c| cell(&c)).join(","));
        out.push_str("\r\n");
    }
    Ok((out, review))
}

pub fn mailing_bytes(
    db: &Connection,
    ids: &[String],
    review: &mut Option<Review>,
) -> Result<Zeroizing<Vec<u8>>> {
    let (csv, found) = mailing_csv(db, ids)?;
    *review = Some(found);
    Ok(Zeroizing::new(csv.into_bytes()))
}

pub fn cell(text: &str) -> String {
    let safe =
        if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.to_owned() };
    format!("\"{}\"", safe.replace('"', "\"\""))
}

const CONSENT: &[&str] =
    &["permission", "permission_date", "permission_source", "permission_channels", "do_not_contact"];

/// Validates a consent patch against the stored row and completes it.
fn complete(before: &Row, patch: &mut Row) -> Result<()> {
    only(patch, CONSENT)?;
    if patch.keys().any(|k| k != "do_not_contact") {
        one_of(patch, "permission", &["unknown", "granted", "denied"])?;
        date(patch, "permission_date")?;
        text(patch, "permission_source", 200, false)?;
        if let Some(value) = patch.get_mut("permission_channels") {
            let given: Vec<Channel> = match &*value {
                Value::String(s) => serde_json::from_str(s).ok(),
                Value::Null => Some(vec![]),
                other => serde_json::from_value(other.clone()).ok(),
            }
            .map_or_else(|| invalid("permission_channels", Reason::NotAllowed), Ok)?;
            let kept: Vec<&str> =
                CHANNELS.into_iter().filter(|c| given.contains(c)).map(Channel::name).collect();
            *value = serde_json::to_string(&kept).map_err(|_| AppError::Storage)?.into();
        }
        let after = |key: &str| patch.get(key).unwrap_or(&before[key]).clone();
        match after("permission").as_str() {
            Some("granted") => {
                for field in ["permission_date", "permission_source"] {
                    if after(field).is_null() {
                        return invalid(field, Reason::Required);
                    }
                }
                if after("permission_channels") == "[]" {
                    return invalid("permission_channels", Reason::Required);
                }
            }
            Some("denied") => {
                patch.insert("permission_channels".into(), "[]".into());
            }
            Some("unknown") => {
                patch.insert("permission_channels".into(), "[]".into());
                patch.insert("permission_date".into(), Value::Null);
                patch.insert("permission_source".into(), Value::Null);
            }
            // An unverified answer has to be replaced by a real one.
            _ => return invalid("permission", Reason::Required),
        }
        if patch
            .get("permission_date")
            .and_then(Value::as_str)
            .and_then(parse_date)
            .is_some_and(|d| d > today())
        {
            return invalid("permission_date", Reason::Future);
        }
        if patch.contains_key("permission") {
            patch.insert("permission_refused".into(), 0.into());
            patch.insert("review".into(), super::customers::unflag(&before["review"], "permission").into());
        }
    }
    if let Some(value) = patch.get_mut("do_not_contact") {
        let on = value.as_i64().or(value.as_bool().map(i64::from));
        *value = match on {
            Some(n @ (0 | 1)) => n.into(),
            _ => return invalid("do_not_contact", Reason::Format),
        };
    }
    Ok(())
}

/// Applies a consent change inside another action, such as adding a customer.
pub fn apply(batch: &Batch, id: &str, mut patch: Row, expected: Option<i64>) -> Result<()> {
    let before = live(&batch.tx, "customer", id)?;
    complete(&before, &mut patch)?;
    if !batch.update("customer", id, &patch, expected)? {
        return Ok(());
    }
    let after = live(&batch.tx, "customer", id)?;
    let recorded = super::ids(&batch.tx, "consent_history", "customer_id", id)?;
    let plain = before["permission"] == "unknown" && before["do_not_contact"] == 0;
    if recorded.is_empty() && !plain {
        record(batch, id, &before, None)?;
    }
    record(batch, id, &after, Some(now() as i64))
}

pub fn record(batch: &Batch, id: &str, customer: &Row, at: Option<i64>) -> Result<()> {
    batch.create(
        "consent_history",
        row! {
            "customer_id" => id, "permission" => customer["permission"], "refused" => customer["permission_refused"],
            "channels" => customer["permission_channels"], "date" => customer["permission_date"],
            "source" => customer["permission_source"], "do_not_contact" => customer["do_not_contact"],
            "entered_at" => at,
        },
    )?;
    Ok(())
}

pub fn save(db: &mut Connection, id: &str, patch: Row, expected: Option<i64>) -> Result<Receipt> {
    let batch = Batch::begin(db, "Change PTC")?;
    apply(&batch, id, patch, expected)?;
    batch.commit(Some(id.to_owned()))
}

pub fn save_proof(
    db: &mut Connection,
    customer: &str,
    id: Option<String>,
    mut patch: Row,
) -> Result<Receipt> {
    only(&patch, &["date", "plan_type_ids", "document_id"])?;
    live(db, "customer", customer)?;
    date(&mut patch, "date")?;
    text(&mut patch, "document_id", 100, false)?;
    let before = match &id {
        Some(id) => {
            let row = live(db, "appointment_proof", id)?;
            if row["customer_id"] != customer {
                return Err(AppError::NotFound);
            }
            row
        }
        None => row! { "date" => Value::Null, "plan_type_ids" => "[]" },
    };
    if patch.get("date").unwrap_or(&before["date"]).is_null() {
        return invalid("date", Reason::Required);
    }
    if let Some(value) = patch.get_mut("plan_type_ids") {
        let mut given: Vec<String> = value
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .map_or_else(|| invalid("plan_type_ids", Reason::Format), Ok)?;
        given.sort();
        given.dedup();
        for plan_type in &given {
            live(db, "plan_type", plan_type)?;
        }
        *value = serde_json::to_string(&given).map_err(|_| AppError::Storage)?.into();
    }
    if patch.get("plan_type_ids").unwrap_or(&before["plan_type_ids"]) == "[]" {
        return invalid("plan_type_ids", Reason::Required);
    }
    if let Some(document) = patch.get("document_id").and_then(Value::as_str) {
        live(db, "document", document)?;
    }
    let batch = Batch::begin(db, if id.is_some() { "Edit SOA" } else { "Add SOA" })?;
    match id {
        Some(id) => {
            batch.update("appointment_proof", &id, &patch, None)?;
        }
        None => {
            patch.insert("customer_id".into(), customer.into());
            batch.create("appointment_proof", patch)?;
        }
    }
    batch.commit(Some(customer.to_owned()))
}

pub fn delete_proof(db: &mut Connection, id: &str) -> Result<Receipt> {
    live(db, "appointment_proof", id)?;
    let batch = Batch::begin(db, "Delete SOA")?;
    batch.trash("appointment_proof", id)?;
    batch.commit(None)
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Contact {
    Call,
    Email,
    Map,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
pub struct Opened {
    opened: bool,
    verdict: Verdict,
    why: Why,
}

pub(crate) fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Builds the address from the stored record, so the page can't choose what opens.
fn target(row: &Row, kind: Contact) -> Result<String> {
    match kind {
        Contact::Call => {
            let phone = string(row, "phone").to_lowercase();
            let main = phone.split('x').next().unwrap_or_default().trim_end_matches('e');
            let digits: String = main.chars().filter(char::is_ascii_digit).collect();
            if digits.len() < 3 {
                return invalid("phone", Reason::Format);
            }
            let plus = if main.trim_start().starts_with('+') { "+" } else { "" };
            Ok(format!("tel:{plus}{digits}"))
        }
        Contact::Email => {
            let email = string(row, "email");
            match email.split_once('@') {
                Some((user, domain)) if !user.is_empty() && !domain.is_empty() => {
                    Ok(format!("mailto:{}@{}", encode(user), encode(domain)))
                }
                _ => invalid("email", Reason::Format),
            }
        }
        Contact::Map => {
            let place = format!("{} {}", string(row, "address"), string(row, "zip"));
            if place.trim().is_empty() {
                return invalid("address", Reason::Required);
            }
            Ok(format!("maps://?q={}", encode(place.trim())))
        }
    }
}

/// What to open, if the record allows it. Looking at a map is not contact, so it has no guard.
fn plan_contact(
    db: &Connection,
    id: &str,
    kind: Contact,
    confirmed: bool,
) -> Result<(Decision, Option<String>)> {
    let row = live(db, "customer", id)?;
    let decision = match kind {
        Contact::Call => decide(&row, Channel::Call),
        Contact::Email => decide(&row, Channel::Email),
        // Consent does not cover a map, but the address leaves the app, so the page shows it first.
        Contact::Map => Decision { verdict: Verdict::Warn, why: Why::LeavesApp },
    };
    let go = match decision.verdict {
        Verdict::Allowed => true,
        Verdict::Warn => confirmed,
        Verdict::Blocked => false,
    };
    Ok((decision, if go { Some(target(&row, kind)?) } else { None }))
}

#[tauri::command]
pub async fn contact_open(shared: App<'_>, id: String, kind: Contact, confirmed: bool) -> Result<Opened> {
    blocking(&shared, move |s, _| {
        let (decision, url) = plan_contact(s.vault().require_open()?, &id, kind, confirmed)?;
        let opened = match url {
            Some(url) => {
                let url = CString::new(url).map_err(|_| AppError::Storage)?;
                if !unsafe { ns_open_contact(url.as_ptr()) } {
                    return Err(AppError::Storage);
                }
                true
            }
            None => false,
        };
        Ok(Opened { opened, verdict: decision.verdict, why: decision.why })
    })
    .await
}

#[tauri::command]
pub async fn consent_save(shared: App<'_>, id: String, patch: Row, expected: Option<i64>) -> Result<Receipt> {
    write(&shared, move |db| save(db, &id, patch, expected)).await
}

#[tauri::command]
pub async fn consent_review(
    shared: App<'_>,
    ids: Vec<String>,
    channel: Channel,
    service: bool,
) -> Result<Review> {
    read(&shared, move |db| review(db, &ids, channel, service)).await
}

#[tauri::command]
pub async fn consent_history(shared: App<'_>, id: String) -> Result<Vec<Row>> {
    read(&shared, move |db| {
        live(db, "customer", &id)?;
        rows(
            db,
            "SELECT id, permission, refused, channels, date, source, do_not_contact, entered_at FROM consent_history
             WHERE customer_id = ?1 AND deleted_at IS NULL ORDER BY coalesce(entered_at, 0) DESC, rowid DESC",
            [id],
        )
    })
    .await
}

#[tauri::command]
pub async fn mailing_review(shared: App<'_>, ids: Vec<String>) -> Result<Review> {
    read(&shared, move |db| mailing(db, &ids)).await
}

/// Returns null when the user cancels the save panel.
#[tauri::command]
pub async fn mailing_export(shared: App<'_>, ids: Vec<String>) -> Result<Option<Review>> {
    blocking(&shared, move |s, epoch| {
        let mut review = None;
        let saved = export::save_as(s, epoch, c"mailing-list.csv", || {
            mailing_bytes(s.vault().require_open()?, &ids, &mut review)
        })?;
        Ok(review.filter(|_| saved))
    })
    .await
}

#[tauri::command]
pub async fn proof_save(
    shared: App<'_>,
    customer: String,
    id: Option<String>,
    patch: Row,
) -> Result<Receipt> {
    write(&shared, move |db| save_proof(db, &customer, id, patch)).await
}

#[tauri::command]
pub async fn proof_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete_proof(db, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::undo, vault::db::memory};

    fn add(db: &mut Connection, patch: Row) -> String {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create("customer", patch).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn set(db: &Connection, id: &str, sql: &str) {
        db.execute(&format!("UPDATE customer SET {sql} WHERE id = ?1"), [id]).unwrap();
    }

    fn grant(list: &str) -> Row {
        row! { "permission" => "granted", "permission_date" => "2026-01-02", "permission_source" => "Phone call", "permission_channels" => list }
    }

    #[test]
    fn grant_needs_date_source_and_a_channel() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" });
        for (missing, empty) in
            [("permission_date", ""), ("permission_source", " "), ("permission_channels", "[]")]
        {
            let mut patch = grant(r#"["call"]"#);
            patch.insert(missing.into(), empty.into());
            assert_eq!(save(&mut db, &id, patch, None).err(), invalid::<()>(missing, Reason::Required).err());
        }
        let mut patch = grant(r#"["call"]"#);
        patch.insert("permission_date".into(), "2999-01-01".into());
        assert_eq!(
            save(&mut db, &id, patch, None).err(),
            invalid::<()>("permission_date", Reason::Future).err()
        );
        assert!(save(&mut db, &id, grant(r#"["fax"]"#), None).is_err());
        assert_eq!(check(&db, &id, Channel::Call), Ok(Verdict::Warn));
        save(&mut db, &id, grant(r#"["mail","call","call"]"#), None).unwrap();
        assert_eq!(live(&db, "customer", &id).unwrap()["permission_channels"], r#"["call","mail"]"#);
    }

    #[test]
    fn withdrawing_shows_denied_and_history_keeps_the_grant() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" });
        save(&mut db, &id, grant(r#"["call"]"#), None).unwrap();
        let receipt = save(&mut db, &id, row! { "permission" => "denied" }, None).unwrap();
        assert_eq!(check(&db, &id, Channel::Call), Ok(Verdict::Blocked));
        let history =
            rows(&db, "SELECT permission, channels, source FROM consent_history ORDER BY rowid", []).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0]["permission"], "granted");
        assert_eq!(history[0]["channels"], r#"["call"]"#);
        assert_eq!(history[1]["permission"], "denied");
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(check(&db, &id, Channel::Call), Ok(Verdict::Allowed));
    }

    #[test]
    fn do_not_contact_wins_over_permission_on_every_channel() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann", "phone" => "555-0100", "email" => "a@b.co" });
        save(&mut db, &id, grant(r#"["call","text","email","mail"]"#), None).unwrap();
        save(&mut db, &id, row! { "do_not_contact" => 1 }, None).unwrap();
        for channel in CHANNELS {
            let decision = decide(&live(&db, "customer", &id).unwrap(), channel);
            assert_eq!(decision, Decision { verdict: Verdict::Blocked, why: Why::DoNotContact });
        }
        assert_eq!(live(&db, "customer", &id).unwrap()["permission"], "granted");
    }

    #[test]
    fn blocked_links_open_nothing_even_when_confirmed() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann", "phone" => "555-0100", "email" => "a@b.co" });
        let open = |db: &Connection, kind, confirmed| plan_contact(db, &id, kind, confirmed).unwrap();
        // Unknown warns first.
        assert_eq!(open(&db, Contact::Call, false).1, None);
        assert_eq!(open(&db, Contact::Call, true).1.as_deref(), Some("tel:5550100"));
        // Email permission does not cover the phone.
        set(&db, &id, r#"permission = 'granted', permission_channels = '["email"]'"#);
        assert_eq!(open(&db, Contact::Email, false).1.as_deref(), Some("mailto:a@b.co"));
        let (decision, url) = open(&db, Contact::Call, true);
        assert_eq!((decision.why, url), (Why::ChannelNotAllowed, None));
        set(&db, &id, "permission = 'denied', permission_channels = '[]'");
        assert_eq!(open(&db, Contact::Email, true).1, None);
        set(&db, &id, "permission = 'unknown', do_not_contact = 1");
        assert_eq!(open(&db, Contact::Call, true).1, None);
        set(&db, &id, "do_not_contact = 0, permission = 'granted', permission_channels = 'broken'");
        assert_eq!(open(&db, Contact::Call, true).1, None);
    }

    #[test]
    fn a_map_opens_only_after_the_address_was_shown() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann", "address" => "1 Main", "do_not_contact" => 1 });
        assert_eq!(plan_contact(&db, &id, Contact::Map, false).unwrap().1, None);
        let (decision, url) = plan_contact(&db, &id, Contact::Map, true).unwrap();
        assert_eq!((decision.why, url.as_deref()), (Why::LeavesApp, Some("maps://?q=1%20Main")));
    }

    #[test]
    fn unverified_refusal_stays_blocked_until_reviewed() {
        let mut db = memory();
        let id =
            add(&mut db, row! { "name" => "Ann", "phone" => "555-0100", "review" => r#"["permission"]"# });
        for stored in ["denied", "unverified"] {
            set(&db, &id, &format!("permission = '{stored}', permission_refused = 1"));
            let (decision, url) = plan_contact(&db, &id, Contact::Call, true).unwrap();
            assert_eq!((decision.why, url), (Why::RefusalUnverified, None));
        }
        // Do Not Contact can change without answering the open question.
        save(&mut db, &id, row! { "do_not_contact" => 1 }, None).unwrap();
        save(&mut db, &id, row! { "do_not_contact" => 0 }, None).unwrap();
        assert!(save(&mut db, &id, row! { "permission_source" => "x" }, None).is_err());
        assert_eq!(check(&db, &id, Channel::Call), Ok(Verdict::Blocked));
        save(&mut db, &id, row! { "permission" => "unknown" }, None).unwrap();
        assert_eq!(check(&db, &id, Channel::Call), Ok(Verdict::Warn));
        assert_eq!(live(&db, "customer", &id).unwrap()["review"], "[]");
        let first = rows(&db, "SELECT refused, entered_at FROM consent_history ORDER BY rowid", []).unwrap();
        assert_eq!(first[0]["refused"], 1, "the unverified answer is kept");
        assert!(first[0]["entered_at"].is_null());
    }

    #[test]
    fn addresses_are_built_safely() {
        let row = row! { "phone" => "+1 (555) 010-0142 x12", "email" => "a?cc=x&b@e.co", "address" => "1 Main & Co?", "zip" => "45040" };
        assert_eq!(target(&row, Contact::Call).unwrap(), "tel:+15550100142");
        assert_eq!(target(&row, Contact::Email).unwrap(), "mailto:a%3Fcc%3Dx%26b@e.co");
        assert_eq!(target(&row, Contact::Map).unwrap(), "maps://?q=1%20Main%20%26%20Co%3F%2045040");
        let none = row! { "phone" => Value::Null, "email" => "nobody", "address" => Value::Null, "zip" => Value::Null };
        for kind in [Contact::Call, Contact::Email, Contact::Map] {
            assert!(target(&none, kind).is_err());
        }
        // Other schemes are refused natively too, so nothing here can open.
        for bad in [c"https://example.com", c"file:///etc/passwd", c"javascript:1"] {
            assert!(!unsafe { ns_open_contact(bad.as_ptr()) });
        }
    }

    #[test]
    fn bulk_outreach_includes_only_granted_and_service_warns() {
        let mut db = memory();
        let granted = add(&mut db, row! { "name" => "Ann" });
        save(&mut db, &granted, grant(r#"["call"]"#), None).unwrap();
        let mut ids = vec![granted];
        for n in 0..48 {
            ids.push(add(&mut db, row! { "name" => format!("P{n}") }));
        }
        ids.push(add(&mut db, row! { "name" => "Dee", "do_not_contact" => 1 }));
        let outreach = review(&db, &ids, Channel::Call, false).unwrap();
        assert_eq!((outreach.included.len(), outreach.excluded.len()), (1, 49));
        assert_eq!(outreach.excluded[48].why, Why::DoNotContact);
        let service = review(&db, &ids, Channel::Call, true).unwrap();
        assert_eq!((service.included.len(), service.excluded.len()), (50, 0));
        assert_eq!(service.included[49].why, Why::DoNotContact);
    }

    #[test]
    fn mailing_file_has_only_people_who_allow_mail_and_no_formulas() {
        let mut db = memory();
        let a = add(
            &mut db,
            row! { "name" => "=HYPERLINK(\"x\")", "address" => "1 Main, Apt 2", "zip" => "45040", "county_fips" => "39165" },
        );
        save(&mut db, &a, grant(r#"["mail"]"#), None).unwrap();
        let b = add(&mut db, row! { "name" => "Bea", "address" => "2 Main" });
        let c = add(&mut db, row! { "name" => "Cy" });
        save(&mut db, &c, grant(r#"["mail"]"#), None).unwrap();
        let (csv, review) = mailing_csv(&db, &[a, b, c]).unwrap();
        assert_eq!(
            csv,
            "Name,Address,ZIP,County,State\r\n\"'=HYPERLINK(\"\"x\"\")\",\"1 Main, Apt 2\",\"45040\",\"Warren County\",\"OH\"\r\n"
        );
        let why: Vec<Why> = review.excluded.iter().map(|p| p.why).collect();
        assert_eq!(why, [Why::Unknown, Why::NoAddress]);
    }

    #[test]
    fn proof_needs_a_date_and_scope_and_undated_proof_can_be_dated() {
        let mut db = memory();
        let id = add(&mut db, row! { "name" => "Ann" });
        let types = r#"["pt-drug","pt-advantage","pt-drug"]"#;
        assert!(save_proof(&mut db, &id, None, row! { "plan_type_ids" => types }).is_err());
        assert!(save_proof(&mut db, &id, None, row! { "date" => "2026-01-01" }).is_err());
        assert!(
            save_proof(&mut db, &id, None, row! { "date" => "2026-01-01", "plan_type_ids" => r#"["nope"]"# })
                .is_err()
        );
        let batch = Batch::begin(&mut db, "Doc").unwrap();
        let document = batch.create("document", row! { "name" => "Proof.pdf" }).unwrap();
        let undated = batch.create("appointment_proof", row! { "customer_id" => id }).unwrap();
        batch.commit(None).unwrap();
        save_proof(
            &mut db,
            &id,
            None,
            row! { "date" => "2026-01-01", "plan_type_ids" => types, "document_id" => document },
        )
        .unwrap();
        let proofs = crate::records::customers::get(&db, &id).unwrap();
        let json = serde_json::to_value(&proofs).unwrap();
        assert_eq!(json["proofs"][0]["document_name"], "Proof.pdf");
        assert_eq!(json["proofs"][0]["plan_type_ids"], r#"["pt-advantage","pt-drug"]"#);
        assert!(json["proofs"][1]["date"].is_null());
        save_proof(
            &mut db,
            &id,
            Some(undated.clone()),
            row! { "date" => "2026-02-01", "plan_type_ids" => types },
        )
        .unwrap();
        delete_proof(&mut db, &undated).unwrap();
        assert!(live(&db, "appointment_proof", &undated).is_err());
    }
}
