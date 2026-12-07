//! Duplicate warnings and merging two customers into one.

use std::collections::HashMap;

use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Batch, Receipt, Row, consent, customers,
    customers::flags,
    image, live,
    protected::{self, FIELDS, Field},
    rows,
};
use crate::{
    app::{App, blocking, read},
    error::{AppError, Reason, Result, invalid},
    row,
    vault::{crypto::Key, seal::Sealer},
};

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Email,
    Phone,
    NameAndBirth,
    MemberId,
    Ssn,
    MedicareId,
}

#[derive(Serialize, Clone, Debug)]
pub struct Likely {
    pub id: String,
    pub name: String,
    pub why: Vec<Match>,
}

/// Values that make two records likely the same person.
fn keys(row: &Row) -> Vec<(Match, String)> {
    let get = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_lowercase();
    let mut out = vec![];
    let email = get("email");
    if !email.is_empty() {
        out.push((Match::Email, email));
    }
    let mut phone: String = get("phone").split('x').next().unwrap_or_default().to_owned();
    phone.retain(|c| c.is_ascii_digit());
    if phone.len() == 11 && phone.starts_with('1') {
        phone.remove(0);
    }
    if phone.len() >= 7 {
        out.push((Match::Phone, phone));
    }
    // Carriers give each person their own number, so the same one is the same person.
    let mut member: String = get("member_id");
    member.retain(|c| c.is_ascii_alphanumeric());
    if member.len() >= 5 {
        out.push((Match::MemberId, member));
    }
    let (name, born) = (get("name"), get("birth_date"));
    let mut words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| w.replace('\'', ""))
        .filter(|w| !w.is_empty())
        .collect();
    // "Alvarez, Ruth" and "Ruth Alvarez" are the same name.
    words.sort();
    if !words.is_empty() && !born.is_empty() {
        out.push((Match::NameAndBirth, format!("{} {born}", words.join(" "))));
    }
    out
}

/// Finds likely duplicates among many rows without comparing every pair.
#[derive(Default)]
pub struct Index {
    people: Vec<(String, String)>,
    by: HashMap<(u8, String), Vec<usize>>,
}

impl Index {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut out = Self::default();
        for row in rows(
            db,
            "SELECT id, name, email, phone, birth_date, member_id FROM customer WHERE deleted_at IS NULL",
            [],
        )? {
            out.add(row["id"].as_str().unwrap_or_default(), &row);
        }
        Ok(out)
    }

    pub fn add(&mut self, id: &str, row: &Row) {
        let at = self.people.len();
        self.people.push((id.to_owned(), row["name"].as_str().unwrap_or_default().to_owned()));
        for (why, key) in keys(row) {
            self.by.entry((why as u8, key)).or_default().push(at);
        }
    }

    pub fn find(&self, row: &Row, except: Option<&str>) -> Vec<Likely> {
        let mut out: Vec<Likely> = vec![];
        for (why, key) in keys(row) {
            // A value that hundreds of people share, such as an office phone, says nothing about one of them.
            let all = self.by.get(&(why as u8, key)).filter(|all| all.len() <= 60);
            for at in all.into_iter().flatten() {
                let (id, name) = &self.people[*at];
                if except == Some(id) {
                    continue;
                }
                match out.iter_mut().find(|l| l.id == *id) {
                    Some(found) => found.why.push(why),
                    None => out.push(Likely { id: id.clone(), name: name.clone(), why: vec![why] }),
                }
            }
        }
        out
    }
}

/// Every likely duplicate pair in the book, for the assistant's counts (`tools.md` §6.12): the two customer
/// ids, lower first, and how they match. It runs `Index::load` and `Index::find` over the book, and folds
/// SSN and Medicare number matches into `id`, so which protected field matched never leaves this module.
/// No name, value or `last4` comes back.
pub fn pairs_for_ai(db: &Connection) -> Result<Vec<(String, String, &'static str)>> {
    let index = Index::load(db)?;
    let kind = |why: Match| match why {
        Match::Email => "email",
        Match::Phone => "phone",
        Match::NameAndBirth => "name_and_birth",
        Match::MemberId => "member_id",
        Match::Ssn | Match::MedicareId => "id",
    };
    let mut out = std::collections::BTreeSet::new();
    let people = rows(
        db,
        "SELECT id, name, email, phone, birth_date, member_id FROM customer WHERE deleted_at IS NULL",
        [],
    )?;
    for row in &people {
        let id = row["id"].as_str().unwrap_or_default();
        for likely in index.find(row, Some(id)) {
            let (a, b) =
                if id < likely.id.as_str() { (id, likely.id.as_str()) } else { (likely.id.as_str(), id) };
            for why in likely.why {
                out.insert((a.to_owned(), b.to_owned(), kind(why)));
            }
        }
    }
    for twin in rows(
        db,
        "SELECT mine.customer_id AS a, o.customer_id AS b FROM protected mine JOIN protected o
            ON o.field = mine.field AND o.match_tag = mine.match_tag AND o.customer_id > mine.customer_id
         JOIN customer x ON x.id = mine.customer_id AND x.deleted_at IS NULL
         JOIN customer y ON y.id = o.customer_id AND y.deleted_at IS NULL",
        [],
    )? {
        let text = |k: &str| twin[k].as_str().unwrap_or_default().to_owned();
        out.insert((text("a"), text("b"), "id"));
    }
    Ok(out.into_iter().collect())
}

/// Likely duplicates of a saved customer, or of a form that isn't saved yet.
pub fn duplicates(db: &Connection, id: Option<&str>, draft: &Row) -> Result<Vec<Likely>> {
    let mut row = match id {
        Some(id) => live(db, "customer", id)?,
        None => Row::new(),
    };
    row.extend(draft.iter().map(|(k, v)| (k.clone(), v.clone())));
    let mut out = Index::load(db)?.find(&row, id);
    for twin in rows(
        db,
        "SELECT c.id, c.name, o.field FROM protected mine JOIN protected o
            ON o.field = mine.field AND o.match_tag = mine.match_tag AND o.customer_id <> mine.customer_id
         JOIN customer c ON c.id = o.customer_id AND c.deleted_at IS NULL WHERE mine.customer_id = ?1",
        [id.unwrap_or_default()],
    )? {
        let why = if twin["field"] == "ssn" { Match::Ssn } else { Match::MedicareId };
        let id = twin["id"].as_str().unwrap_or_default();
        match out.iter_mut().find(|l| l.id == id) {
            Some(found) => found.why.push(why),
            None => out.push(Likely {
                id: id.to_owned(),
                name: twin["name"].as_str().unwrap_or_default().to_owned(),
                why: vec![why],
            }),
        }
    }
    Ok(out)
}

const CHOICES: &[&str] = &[
    "name",
    "email",
    "phone",
    "address",
    "zip",
    "county_fips",
    "birth_date",
    "member_id",
    "current_coverage",
    "join_date",
    "status",
    "notes",
];
/// These describe one answer, so they move together.
const PERMISSION: &[&str] =
    &["permission", "permission_date", "permission_source", "permission_channels", "permission_refused"];
/// Every table that points at a customer. Trashed rows move too, so restoring one can't orphan it.
const MOVED: &[&str] = &[
    "policy",
    "activity",
    "task",
    "event_attendee",
    "appointment_proof",
    "status_history",
    "consent_history",
];

#[derive(Serialize)]
pub struct Preview {
    keep: Row,
    other: Row,
    /// Fields that differ. The user picks one side of each.
    fields: Vec<&'static str>,
    /// Protected fields where the other record has a value to take, with the last four of each side.
    protected: Vec<Value>,
    permission: bool,
    keep_links: Value,
    other_links: Value,
}

fn last4(db: &Connection, customer: &str, field: Field) -> Result<Option<(String, String)>> {
    use rusqlite::OptionalExtension;
    Ok(db
        .query_row(
            "SELECT last4, hex(match_tag) FROM protected WHERE customer_id = ?1 AND field = ?2",
            [customer, field.name()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub fn preview(db: &Connection, keep: &str, other: &str) -> Result<Preview> {
    if keep == other {
        return invalid("other", Reason::NotAllowed);
    }
    let (a, b) = (live(db, "customer", keep)?, live(db, "customer", other)?);
    let mut secret = vec![];
    for field in FIELDS {
        let (mine, theirs) = (last4(db, keep, field)?, last4(db, other, field)?);
        if let Some(theirs) = theirs
            && mine.as_ref().map(|m| &m.1) != Some(&theirs.1)
        {
            secret.push(json!({ "field": field.name(), "keep": mine.map(|m| m.0), "other": theirs.0 }));
        }
    }
    Ok(Preview {
        fields: CHOICES.iter().copied().filter(|f| a[*f] != b[*f]).collect(),
        permission: PERMISSION.iter().any(|f| a[*f] != b[*f]),
        protected: secret,
        keep_links: customers::preview(db, keep)?,
        other_links: customers::preview(db, other)?,
        keep: a,
        other: b,
    })
}

/// Opens the protected values that the choices move. Needs the field key only when there are any.
pub fn wanted_protected(
    db: &Connection,
    keep: &str,
    other: &str,
    choices: &HashMap<String, String>,
) -> Result<Vec<Field>> {
    let offered = preview(db, keep, other)?.protected;
    let mut out = vec![];
    for field in FIELDS {
        let Some(entry) = offered.iter().find(|o| o["field"] == field.name()) else { continue };
        match choices.get(field.name()).map(String::as_str) {
            Some("other") => out.push(field),
            Some("keep") => {}
            // Taking a value the kept record lacks is the default.
            None if entry["keep"].is_null() => out.push(field),
            _ => return invalid(field.name(), Reason::Required),
        }
    }
    Ok(out)
}

pub struct Versions {
    pub keep: i64,
    pub other: i64,
}

pub fn merge(
    db: &mut Connection,
    keep: &str,
    other: &str,
    choices: &HashMap<String, String>,
    versions: &Versions,
    secrets: Option<(&Sealer, &Key)>,
) -> Result<Receipt> {
    let moving = wanted_protected(db, keep, other, choices)?;
    let Preview { keep: a, other: b, fields, permission, .. } = preview(db, keep, other)?;
    if a["version"] != versions.keep || b["version"] != versions.other {
        return Err(AppError::Conflict);
    }
    let mut patch = Row::new();
    for field in fields {
        match choices.get(field).map(String::as_str) {
            Some("keep") => {}
            Some("other") => {
                patch.insert(field.into(), b[field].clone());
            }
            Some("both") if field == "notes" && !a[field].is_null() && !b[field].is_null() => {
                let text = |r: &Row| r["notes"].as_str().unwrap_or_default().to_owned();
                let joined = format!("{}\n\n{}", text(&a), text(&b));
                if joined.chars().count() > 20_000 {
                    return invalid("notes", Reason::TooLong);
                }
                patch.insert("notes".into(), joined.into());
            }
            None if a[field].is_null() => {
                patch.insert(field.into(), b[field].clone());
            }
            None if b[field].is_null() => {}
            _ => return invalid(field, Reason::Required),
        }
    }
    if permission {
        match choices.get("permission").map(String::as_str) {
            Some("keep") => {}
            Some("other") => {
                patch.extend(PERMISSION.iter().map(|f| ((*f).into(), b[*f].clone())));
            }
            _ => return invalid("permission", Reason::Required),
        }
    }
    // The other's name comes with how it splits.
    if patch.contains_key("name") {
        for part in ["first_name", "last_name"] {
            patch.insert(part.into(), b[part].clone());
        }
    }
    // A merge never removes Do Not Contact.
    if b["do_not_contact"] != 0 {
        patch.insert("do_not_contact".into(), 1.into());
    }
    for field in ["was_client", "had_in_force"] {
        patch.insert(field.into(), i64::from(a[field] == 1 || b[field] == 1).into());
    }
    if patch.contains_key("status") {
        patch.insert("status_pinned".into(), b["status_pinned"].clone());
    }
    let mut review = flags(&a["review"]);
    review.extend(flags(&b["review"]));
    review.sort();
    review.dedup();
    patch.insert("review".into(), serde_json::to_string(&review).map_err(|_| AppError::Storage)?.into());

    let batch = Batch::begin(db, "Merge customers")?;
    for field in moving {
        let (sealer, key) = secrets.ok_or(AppError::TouchCancelled)?;
        let value = protected::open(&batch.tx, sealer, key, other, field)?;
        protected::put(&batch, sealer, keep, field, Some(&value))?;
    }
    clear_collisions(&batch, keep, other)?;
    for table in MOVED {
        for id in super::ids_any(&batch.tx, table, "customer_id", other)? {
            relink(&batch, table, &id, &row! { "customer_id" => keep })?;
        }
    }
    for id in super::ids(&batch.tx, "customer_interest", "customer_id", other)? {
        relink(&batch, "customer_interest", &id, &row! { "customer_id" => keep })?;
    }
    for link in
        rows(&batch.tx, "SELECT id FROM document_link WHERE kind = 'customer' AND record_id = ?1", [other])?
    {
        relink(&batch, "document_link", text(&link, "id"), &row! { "record_id" => keep })?;
    }
    batch.update("customer", keep, &patch, None)?;
    if let Some(status) = patch.get("status").and_then(Value::as_str) {
        customers::record_status(&batch, keep, a["status"].as_str(), status, Some("Merged"), false, None)?;
    }
    if PERMISSION.iter().chain(&["do_not_contact"]).any(|f| patch.get(*f).is_some_and(|v| *v != a[*f])) {
        consent::record(&batch, keep, &live(&batch.tx, "customer", keep)?, Some(batch.now))?;
    }
    batch.trash("customer", other)?;
    customers::evaluate_status(&batch, keep, None)?;
    batch.commit(Some(keep.to_owned()))
}

fn text<'a>(row: &'a Row, field: &str) -> &'a str {
    row[field].as_str().unwrap_or_default()
}

/// Like `Batch::update`, but it also reaches rows in Trash.
fn relink(batch: &Batch, table: &str, id: &str, patch: &Row) -> Result<()> {
    let before = image(&batch.tx, table, id)?;
    let mut patch = patch.clone();
    batch.stamp(&mut patch, &before);
    super::assign(&batch.tx, table, id, &patch)?;
    batch.log(table, id, "update", Some(before))
}

/// Both records can hold the same link. One of them goes to Trash, so the move can't break a uniqueness rule.
fn clear_collisions(batch: &Batch, keep: &str, other: &str) -> Result<()> {
    let twins = |sql: &str| rows(&batch.tx, sql, [keep, other]);
    for r in twins(
        "SELECT b.id FROM customer_interest a JOIN customer_interest b ON b.plan_type_id = a.plan_type_id
         WHERE a.customer_id = ?1 AND b.customer_id = ?2 AND a.deleted_at IS NULL AND b.deleted_at IS NULL",
    )? {
        batch.trash("customer_interest", text(&r, "id"))?;
    }
    for r in twins(
        "SELECT b.id FROM document_link a JOIN document_link b ON b.document_id = a.document_id
         WHERE a.kind = 'customer' AND b.kind = 'customer' AND a.record_id = ?1 AND b.record_id = ?2
         AND a.deleted_at IS NULL AND b.deleted_at IS NULL",
    )? {
        batch.trash("document_link", text(&r, "id"))?;
    }
    for r in twins(
        "SELECT b.id FROM task a JOIN task b ON b.source_kind IS a.source_kind AND b.source_ref = a.source_ref AND b.purpose = a.purpose
         WHERE a.customer_id = ?1 AND b.customer_id = ?2 AND a.state = 'open' AND b.state = 'open'
         AND a.deleted_at IS NULL AND b.deleted_at IS NULL",
    )? {
        batch.trash("task", text(&r, "id"))?;
    }
    for r in twins(
        "SELECT a.id, b.id AS twin, max(coalesce(a.attended, -1), coalesce(b.attended, -1)) AS attended,
            max(a.registered, b.registered) AS registered, coalesce(a.notes, b.notes) AS notes
         FROM event_attendee a JOIN event_attendee b ON b.event_id = a.event_id
         WHERE a.customer_id = ?1 AND b.customer_id = ?2 AND a.deleted_at IS NULL AND b.deleted_at IS NULL",
    )? {
        let attended = if r["attended"] == -1 { Value::Null } else { r["attended"].clone() };
        let patch = row! { "attended" => attended, "registered" => r["registered"], "notes" => r["notes"] };
        batch.update("event_attendee", text(&r, "id"), &patch, None)?;
        batch.trash("event_attendee", text(&r, "twin"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn customer_duplicates(shared: App<'_>, id: Option<String>, draft: Row) -> Result<Vec<Likely>> {
    read(&shared, move |db| duplicates(db, id.as_deref(), &draft)).await
}

#[tauri::command]
pub async fn merge_preview(shared: App<'_>, keep: String, other: String) -> Result<Preview> {
    read(&shared, move |db| preview(db, &keep, &other)).await
}

/// Moving a protected value opens and seals it again, so it needs a fresh check.
#[tauri::command]
pub async fn customer_merge(
    shared: App<'_>,
    keep: String,
    other: String,
    choices: HashMap<String, String>,
    keep_version: i64,
    other_version: i64,
    passphrase: Option<String>,
) -> Result<Receipt> {
    let passphrase = passphrase.map(zeroize::Zeroizing::new);
    blocking(&shared, move |s, epoch| {
        let moving = wanted_protected(s.vault().require_open()?, &keep, &other, &choices)?;
        let key = if moving.is_empty() {
            None
        } else {
            let passphrase = passphrase.as_ref().map(|p| p.as_str());
            Some(protected::release(s, epoch, passphrase, "move a protected value to the merged customer")?)
        };
        let mut vault = s.vault();
        let sealer = vault.sealer()?;
        let versions = Versions { keep: keep_version, other: other_version };
        let secrets = key.as_ref().map(|k| (&sealer, k));
        merge(vault.require_open_mut()?, &keep, &other, &choices, &versions, secrets)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{protected::stored, undo},
        vault::{db::memory, seal::test_sealer},
    };

    fn add(db: &mut Connection, patch: Row) -> String {
        customers::save(db, None, patch, None, None).unwrap().id.unwrap()
    }

    fn versions(db: &Connection, a: &str, b: &str) -> Versions {
        let v = |id| live(db, "customer", id).unwrap()["version"].as_i64().unwrap();
        Versions { keep: v(a), other: v(b) }
    }

    fn picks(list: &[(&str, &str)]) -> HashMap<String, String> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn the_other_name_comes_with_its_parts() {
        let mut db = memory();
        let a = add(&mut db, row! { "first_name" => "Mary", "last_name" => "Van Der Berg" });
        let b = add(&mut db, row! { "first_name" => "Mary Ann", "last_name" => "Van Der Berg" });
        let v = versions(&db, &a, &b);
        merge(&mut db, &a, &b, &picks(&[("name", "other")]), &v, None).unwrap();
        let kept = live(&db, "customer", &a).unwrap();
        let got = ["first_name", "last_name", "name"].map(|f| kept[f].clone());
        assert_eq!(got, ["Mary Ann", "Van Der Berg", "Mary Ann Van Der Berg"].map(Value::from));
    }

    #[test]
    fn likely_duplicates_by_email_phone_and_name_with_birth_date() {
        let mut db = memory();
        add(
            &mut db,
            row! { "name" => "Ruth Alvarez", "email" => "Ruth@Example.com", "phone" => "(555) 010-0142", "birth_date" => "1958-04-12", "member_id" => "H12345678" },
        );
        let why = |draft: Row| {
            duplicates(&db, None, &draft).unwrap().first().map(|l| l.why.clone()).unwrap_or_default()
        };
        assert_eq!(why(row! { "email" => "ruth@example.com " }), [Match::Email]);
        assert_eq!(why(row! { "phone" => "+1 555 010 0142" }), [Match::Phone]);
        assert_eq!(
            why(row! { "name" => "alvarez,  RUTH", "birth_date" => "1958-04-12" }),
            [Match::NameAndBirth]
        );
        assert_eq!(why(row! { "member_id" => "h12345678" }), [Match::MemberId]);
        assert!(why(row! { "name" => "Ruth Alvarez" }).is_empty(), "a name alone is not enough");
        assert!(
            why(row! { "name" => "", "email" => Value::Null, "phone" => Value::Null, "birth_date" => "" })
                .is_empty()
        );
    }

    #[test]
    fn saved_customer_is_not_its_own_duplicate_and_protected_values_match() {
        let mut db = memory();
        let (sealer, _) = test_sealer();
        let a = add(&mut db, row! { "name" => "Ann", "email" => "a@b.co" });
        assert!(duplicates(&db, Some(&a), &Row::new()).unwrap().is_empty());
        let b = add(&mut db, row! { "name" => "Bea" });
        for id in [&a, &b] {
            protected::save(&mut db, &sealer, id, Field::MedicareId, Some("1EG4TE5MK73")).unwrap();
        }
        let found = duplicates(&db, Some(&b), &Row::new()).unwrap();
        assert_eq!((found[0].id.as_str(), found[0].why.as_slice()), (a.as_str(), &[Match::MedicareId][..]));
        customers::delete(&mut db, &a).unwrap();
        assert!(duplicates(&db, Some(&b), &Row::new()).unwrap().is_empty());
    }

    #[test]
    fn merge_moves_every_link_uses_choices_and_undo_restores_both() {
        let mut db = memory();
        let (sealer, key) = test_sealer();
        let a = add(&mut db, row! { "name" => "Dana Whitfield", "email" => "d@e.co", "notes" => "one" });
        let b = add(&mut db, row! { "name" => "Dana Whitfeld", "phone" => "555-010-0188", "notes" => "two" });
        protected::save(&mut db, &sealer, &b, Field::Ssn, Some("123456789")).unwrap();
        let batch = Batch::begin(&mut db, "Links").unwrap();
        let mk = |table: &str, row: Row| batch.create(table, row).unwrap();
        let policy = mk(
            "policy",
            row! { "customer_id" => b, "plan_name" => "P", "plan_type" => "T", "carrier" => "C" },
        );
        let task = mk("task", row! { "title" => "t", "due_date" => "2026-01-01", "customer_id" => b });
        let gone = mk("task", row! { "title" => "g", "due_date" => "2026-01-01", "customer_id" => b });
        let activity =
            mk("activity", row! { "type_id" => "at-call", "date" => "2026-01-01", "customer_id" => b });
        let document = mk("document", row! { "name" => "d" });
        let event = mk("event", row! { "name" => "E", "kind" => "seminar", "date" => "2026-01-01" });
        for id in [&a, &b] {
            mk("document_link", row! { "document_id" => document, "kind" => "customer", "record_id" => id });
            mk("customer_interest", row! { "customer_id" => id, "plan_type_id" => "pt-drug" });
            mk(
                "task",
                row! { "title" => "s", "due_date" => "2026-01-01", "customer_id" => id, "source_kind" => "plan",
                "source_ref" => "x", "purpose" => "service" },
            );
        }
        mk("customer_interest", row! { "customer_id" => b, "plan_type_id" => "pt-ltc" });
        let seat = mk(
            "event_attendee",
            row! { "event_id" => event, "customer_id" => a, "name" => "D", "attended" => 0 },
        );
        mk(
            "event_attendee",
            row! { "event_id" => event, "customer_id" => b, "name" => "D", "attended" => 1 },
        );
        mk("appointment_proof", row! { "customer_id" => b });
        batch.trash("task", &gone).unwrap();
        batch.commit(None).unwrap();
        let before = (live(&db, "customer", &a).unwrap(), live(&db, "customer", &b).unwrap());

        let seen = preview(&db, &a, &b).unwrap();
        assert_eq!(seen.fields, ["name", "email", "phone", "notes"]);
        assert_eq!(seen.protected[0]["other"], "6789");
        let v = versions(&db, &a, &b);
        // Every conflict needs an answer.
        assert_eq!(
            merge(&mut db, &a, &b, &picks(&[("notes", "both")]), &v, Some((&sealer, &key))).err(),
            invalid::<()>("name", Reason::Required).err()
        );
        let choices = picks(&[("name", "keep"), ("notes", "both")]);
        // A protected value moves only with a fresh check.
        assert_eq!(merge(&mut db, &a, &b, &choices, &v, None).err(), Some(AppError::TouchCancelled));
        let receipt = merge(&mut db, &a, &b, &choices, &v, Some((&sealer, &key))).unwrap();

        let kept = live(&db, "customer", &a).unwrap();
        assert_eq!(kept["name"], "Dana Whitfield");
        assert_eq!(kept["email"], "d@e.co");
        assert_eq!(kept["phone"], "555-010-0188");
        assert_eq!(kept["notes"], "one\n\ntwo");
        assert!(live(&db, "customer", &b).is_err());
        for (table, id) in [("policy", &policy), ("task", &task), ("activity", &activity), ("task", &gone)] {
            assert_eq!(image(&db, table, id).unwrap()["customer_id"], a, "{table}");
        }
        let left = |table: &str| super::super::ids(&db, table, "customer_id", &b).unwrap().len();
        for table in MOVED.iter().chain(&["customer_interest"]) {
            assert_eq!(left(table), 0, "{table}");
        }
        assert_eq!(super::super::ids(&db, "customer_interest", "customer_id", &a).unwrap().len(), 2);
        assert_eq!(live(&db, "event_attendee", &seat).unwrap()["attended"], 1);
        assert_eq!(protected::open(&db, &sealer, &key, &a, Field::Ssn).unwrap().as_str(), "123456789");

        undo(&mut db, &receipt.batch).unwrap();
        for (id, was) in [(&a, &before.0), (&b, &before.1)] {
            assert!(super::super::same(&live(&db, "customer", id).unwrap(), was));
        }
        assert_eq!(live(&db, "policy", &policy).unwrap()["customer_id"], b);
        assert_eq!(image(&db, "task", &gone).unwrap()["customer_id"], b);
        assert_eq!(live(&db, "event_attendee", &seat).unwrap()["attended"], 0);
        assert_eq!(stored(&db, &a, Field::Ssn), None);
        assert_eq!(protected::open(&db, &sealer, &key, &b, Field::Ssn).unwrap().as_str(), "123456789");
    }

    #[test]
    fn merge_keeps_do_not_contact_and_asks_which_permission_applies() {
        let mut db = memory();
        let a = add(&mut db, row! { "name" => "A" });
        let b = add(&mut db, row! { "name" => "A" });
        let grant = row! { "permission" => "granted", "permission_date" => "2026-01-01",
        "permission_source" => "Form", "permission_channels" => r#"["call"]"# };
        consent::save(&mut db, &a, grant, None).unwrap();
        consent::save(&mut db, &b, row! { "permission" => "denied", "do_not_contact" => 1 }, None).unwrap();
        let v = versions(&db, &a, &b);
        assert!(merge(&mut db, &a, &b, &picks(&[]), &v, None).is_err());
        merge(&mut db, &a, &b, &picks(&[("permission", "keep")]), &v, None).unwrap();
        let kept = live(&db, "customer", &a).unwrap();
        assert_eq!((&kept["permission"], &kept["do_not_contact"]), (&json!("granted"), &json!(1)));
        assert_eq!(consent::check(&db, &a, consent::Channel::Call), Ok(consent::Verdict::Blocked));
    }

    #[test]
    fn merge_refuses_itself_a_stale_view_and_an_unanswered_protected_conflict() {
        let mut db = memory();
        let (sealer, key) = test_sealer();
        let a = add(&mut db, row! { "name" => "A" });
        let b = add(&mut db, row! { "name" => "A" });
        assert!(preview(&db, &a, &a).is_err());
        let v = versions(&db, &a, &b);
        customers::save(&mut db, Some(a.clone()), row! { "notes" => "n" }, None, None).unwrap();
        assert_eq!(merge(&mut db, &a, &b, &picks(&[]), &v, None).err(), Some(AppError::Conflict));
        protected::save(&mut db, &sealer, &a, Field::Ssn, Some("123456789")).unwrap();
        protected::save(&mut db, &sealer, &b, Field::Ssn, Some("123456780")).unwrap();
        let v = versions(&db, &a, &b);
        assert_eq!(
            merge(&mut db, &a, &b, &picks(&[]), &v, Some((&sealer, &key))).err(),
            invalid::<()>("ssn", Reason::Required).err()
        );
        merge(&mut db, &a, &b, &picks(&[("ssn", "keep")]), &v, None).unwrap();
        assert_eq!(stored(&db, &a, Field::Ssn).as_deref(), Some("6789"));
    }
}
