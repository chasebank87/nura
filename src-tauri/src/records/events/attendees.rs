//! One attendee list per event, check-in, and links to customers.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::{
    super::{Batch, Receipt, Row, count, customers, date, live, one_of, only, rows, text, today},
    flag,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
};

const ROLES: &[&str] = &["attendee", "prospect", "lead", "client", "referral", "other"];
const EDITABLE: &[&str] = &[
    "customer_id",
    "name",
    "email",
    "phone",
    "role",
    "registered",
    "registered_on",
    "attended",
    "notes",
    "source",
];

pub fn list(db: &Connection, event: &str) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT a.*, c.name AS customer_name, c.status AS customer_status FROM event_attendee a
         LEFT JOIN customer c ON c.id = a.customer_id AND c.deleted_at IS NULL
         WHERE a.event_id = ?1 AND a.deleted_at IS NULL ORDER BY a.name COLLATE NOCASE, a.created_at",
        [event],
    )
}

fn validate(patch: &mut Row) -> Result<()> {
    only(patch, EDITABLE)?;
    text(patch, "customer_id", 100, false)?;
    text(patch, "name", 200, true)?;
    text(patch, "email", 254, false)?;
    text(patch, "phone", 50, false)?;
    text(patch, "notes", 20_000, false)?;
    text(patch, "source", 200, false)?;
    customers::contact(patch)?;
    one_of(patch, "role", ROLES)?;
    flag(patch, "registered")?;
    date(patch, "registered_on")?;
    // Null means nobody recorded whether they came.
    if patch.get("attended").is_some_and(|v| !v.is_null()) {
        flag(patch, "attended")?;
    }
    Ok(())
}

/// The entry that already holds this customer, if any.
fn entry_for(db: &Connection, event: &str, customer: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT id FROM event_attendee WHERE event_id = ?1 AND customer_id = ?2 AND deleted_at IS NULL",
            [event, customer],
            |r| r.get(0),
        )
        .optional()?)
}

/// Refuses a customer who is in Trash or already on the list.
fn check_customer(db: &Connection, event: &str, customer: &str, entry: Option<&str>) -> Result<Row> {
    let found = live(db, "customer", customer)?;
    if entry_for(db, event, customer)?.is_some_and(|other| Some(other.as_str()) != entry) {
        return Err(AppError::Conflict);
    }
    Ok(found)
}

/// Adds or edits an entry. A full event refuses another registration unless `over` is set.
pub fn save(
    db: &mut Connection,
    event: &str,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
    over: bool,
) -> Result<Receipt> {
    let batch = Batch::begin(db, if id.is_some() { "Edit attendee" } else { "Add attendee" })?;
    let home = live(&batch.tx, "event", event)?;
    let before = match &id {
        Some(id) => {
            let before = live(&batch.tx, "event_attendee", id)?;
            if before["event_id"] != event {
                return Err(AppError::NotFound);
            }
            patch.retain(|k, v| before.get(k) != Some(v));
            Some(before)
        }
        None => {
            patch.entry("registered").or_insert(1.into());
            None
        }
    };
    let customer = patch.get("customer_id").and_then(Value::as_str).filter(|c| !c.is_empty());
    if let Some(customer) = customer.map(str::to_owned) {
        let found = check_customer(&batch.tx, event, &customer, id.as_deref())?;
        if before.is_none() {
            for field in ["name", "email", "phone"] {
                patch.entry(field).or_insert_with(|| found[field].clone());
            }
        }
    }
    if before.is_none() {
        patch.entry("name").or_insert(Value::Null);
    }
    validate(&mut patch)?;
    if patch.get("registered").is_some_and(|v| v == 1) {
        let has_date = match patch.get("registered_on") {
            Some(v) => !v.is_null(),
            None => before.as_ref().is_some_and(|b| !b["registered_on"].is_null()),
        };
        if !has_date {
            patch.insert("registered_on".into(), today().to_string().into());
        }
        if let Some(capacity) = home["capacity"].as_i64()
            && !over
            && registered(&batch.tx, event)? as i64 >= capacity
        {
            return invalid("capacity", Reason::NotAllowed);
        }
    }
    let id = match id {
        Some(id) => {
            batch.update("event_attendee", &id, &patch, expected)?;
            id
        }
        None => {
            patch.insert("event_id".into(), event.into());
            batch.create("event_attendee", patch)?
        }
    };
    batch.commit(Some(id))
}

fn registered(db: &Connection, event: &str) -> Result<u64> {
    count(
        db,
        "SELECT count(*) FROM event_attendee WHERE event_id = ?1 AND registered = 1 AND deleted_at IS NULL",
        [event],
    )
}

/// Records whether a person came. Never touches the customer.
pub fn check_in(db: &mut Connection, id: &str, attended: Option<bool>) -> Result<Receipt> {
    let batch = Batch::begin(db, if attended == Some(true) { "Check in" } else { "Change attendance" })?;
    batch.update("event_attendee", id, &row! { "attended" => attended.map(i64::from) }, None)?;
    batch.commit(Some(id.to_owned()))
}

/// The same for several people as one action, so one undo puts them all back.
pub fn check_in_many(db: &mut Connection, ids: &[String], attended: Option<bool>) -> Result<Receipt> {
    if ids.is_empty() || ids.len() > 10_000 {
        return invalid("record", Reason::NotAllowed);
    }
    let batch = Batch::begin(db, if attended == Some(true) { "Check in" } else { "Change attendance" })?;
    for id in ids {
        batch.update("event_attendee", id, &row! { "attended" => attended.map(i64::from) }, None)?;
    }
    batch.commit(None)
}

pub fn delete(db: &mut Connection, id: &str) -> Result<Receipt> {
    let name = live(db, "event_attendee", id)?["name"].as_str().unwrap_or_default().to_owned();
    let batch = Batch::begin(db, &format!("Remove {name} from event"))?;
    batch.trash("event_attendee", id)?;
    batch.commit(Some(id.to_owned()))
}

/// The last ten digits, so a country code doesn't hide a match.
fn digits(phone: &str) -> Option<String> {
    let all: Vec<char> = phone.chars().filter(char::is_ascii_digit).collect();
    (all.len() >= 7).then(|| all[all.len().saturating_sub(10)..].iter().collect())
}

fn plain_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Customers who may be this person, and which details agree.
pub fn matches(db: &Connection, id: &str) -> Result<Vec<Row>> {
    let person = live(db, "event_attendee", id)?;
    let event = person["event_id"].as_str().unwrap_or_default();
    let email = |r: &Row| r["email"].as_str().map(|e| e.trim().to_lowercase());
    let phone = |r: &Row| r["phone"].as_str().and_then(digits);
    let name = |r: &Row| r["name"].as_str().map(plain_name);
    let mut found = vec![];
    for mut customer in rows(
        db,
        "SELECT id, name, email, phone, status, deleted_at FROM customer WHERE deleted_at IS NULL
         ORDER BY name COLLATE NOCASE",
        [],
    )? {
        let mut why = BTreeSet::new();
        for (label, same) in [
            ("email", email(&person).is_some() && email(&person) == email(&customer)),
            ("phone", phone(&person).is_some() && phone(&person) == phone(&customer)),
            ("name", name(&person) == name(&customer)),
        ] {
            if same {
                why.insert(label);
            }
        }
        if why.is_empty() {
            continue;
        }
        let entry = entry_for(db, event, customer["id"].as_str().unwrap_or_default())?;
        customer.remove("deleted_at");
        customer.insert("why".into(), serde_json::json!(why));
        customer.insert("attendee_id".into(), entry.filter(|e| e != id).into());
        found.push(customer);
    }
    found.sort_by_key(|c| std::cmp::Reverse(c["why"].as_array().map_or(0, Vec::len)));
    Ok(found)
}

/// Makes a customer from an entry and links them. Refuses a possible duplicate unless the user saw
/// the matches and decided that this is someone else.
pub fn make_customer(
    db: &mut Connection,
    id: &str,
    expected: Option<i64>,
    different: bool,
) -> Result<Receipt> {
    let batch = Batch::begin(db, "Make customer")?;
    let person = live(&batch.tx, "event_attendee", id)?;
    if let Some(customer) = person["customer_id"].as_str()
        && live(&batch.tx, "customer", customer).is_ok()
    {
        return Err(AppError::Conflict);
    }
    if !different && !matches(&batch.tx, id)?.is_empty() {
        return Err(AppError::Conflict);
    }
    let patch = row! { "name" => person["name"], "email" => person["email"], "phone" => person["phone"] };
    let customer = customers::save_in(&batch, None, patch, None, None)?;
    batch.update("event_attendee", id, &row! { "customer_id" => customer }, expected)?;
    batch.commit(Some(customer))
}

#[tauri::command]
pub async fn attendee_save(
    shared: App<'_>,
    event: String,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
    over: bool,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, &event, id, patch, expected, over)).await
}

#[tauri::command]
pub async fn attendee_check_in(shared: App<'_>, id: String, attended: Option<bool>) -> Result<Receipt> {
    write(&shared, move |db| check_in(db, &id, attended)).await
}

#[tauri::command]
pub async fn attendee_check_in_many(
    shared: App<'_>,
    ids: Vec<String>,
    attended: Option<bool>,
) -> Result<Receipt> {
    write(&shared, move |db| check_in_many(db, &ids, attended)).await
}

#[tauri::command]
pub async fn attendee_delete(shared: App<'_>, id: String) -> Result<Receipt> {
    write(&shared, move |db| delete(db, &id)).await
}

#[tauri::command]
pub async fn attendee_matches(shared: App<'_>, id: String) -> Result<Vec<Row>> {
    read(&shared, move |db| matches(db, &id)).await
}

#[tauri::command]
pub async fn attendee_make_customer(
    shared: App<'_>,
    id: String,
    expected: Option<i64>,
    different: bool,
) -> Result<Receipt> {
    write(&shared, move |db| make_customer(db, &id, expected, different)).await
}

#[cfg(test)]
mod tests {
    use super::{super::tests::event, *};
    use crate::{records::undo, vault::db::memory};

    fn add(db: &mut Connection, event: &str, patch: Row) -> Result<String> {
        save(db, event, None, patch, None, false).map(|r| r.id.unwrap())
    }

    fn customer(db: &mut Connection, patch: Row) -> String {
        customers::save(db, None, patch, None, None).unwrap().id.unwrap()
    }

    #[test]
    fn check_in_leaves_the_customer_alone_and_can_be_undone() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let c = customer(&mut db, row! { "name" => "Ruth", "email" => "r@x.com" });
        let a = add(&mut db, &e, row! { "customer_id" => c }).unwrap();
        let before = live(&db, "customer", &c).unwrap();
        let entry = list(&db, &e).unwrap().remove(0);
        assert_eq!((entry["name"].as_str(), entry["email"].as_str()), (Some("Ruth"), Some("r@x.com")));
        assert_eq!(entry["registered_on"], today().to_string());
        assert!(entry["attended"].is_null());
        let receipt = check_in(&mut db, &a, Some(true)).unwrap();
        assert_eq!(live(&db, "event_attendee", &a).unwrap()["attended"], 1);
        assert_eq!(live(&db, "customer", &c).unwrap(), before);
        undo(&mut db, &receipt.batch).unwrap();
        assert!(live(&db, "event_attendee", &a).unwrap()["attended"].is_null());
    }

    #[test]
    fn several_check_ins_are_one_undo() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let ids: Vec<String> =
            ["Ann", "Bo", "Cy"].iter().map(|n| add(&mut db, &e, row! { "name" => *n }).unwrap()).collect();
        let came = |db: &Connection| {
            ids.iter()
                .map(|id| live(db, "event_attendee", id).unwrap()["attended"].clone())
                .collect::<Vec<_>>()
        };
        let receipt = check_in_many(&mut db, &ids[..2], Some(false)).unwrap();
        assert_eq!(came(&db), [Value::from(0), Value::from(0), Value::Null]);
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(came(&db), [Value::Null, Value::Null, Value::Null]);
        assert!(check_in_many(&mut db, &[], Some(true)).is_err());
        // One missing person stops the whole action.
        assert!(check_in_many(&mut db, &[ids[0].clone(), "gone".into()], Some(true)).is_err());
        assert!(came(&db)[0].is_null());
    }

    #[test]
    fn a_customer_appears_once_per_event() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let c = customer(&mut db, row! { "name" => "Ruth" });
        let a = add(&mut db, &e, row! { "customer_id" => c }).unwrap();
        assert_eq!(add(&mut db, &e, row! { "customer_id" => c }), Err(AppError::Conflict));
        let b = add(&mut db, &e, row! { "name" => "R" }).unwrap();
        let link = |db: &mut Connection, id: &str| {
            save(db, &e, Some(id.to_owned()), row! { "customer_id" => c }, None, false)
        };
        assert!(matches!(link(&mut db, &b), Err(AppError::Conflict)));
        assert_eq!(list(&db, &e).unwrap().len(), 2);
        delete(&mut db, &a).unwrap();
        link(&mut db, &b).unwrap();
        assert_eq!(list(&db, &e).unwrap()[0]["customer_name"], "Ruth");
        let other = event(&mut db, Row::new());
        add(&mut db, &other, row! { "customer_id" => c }).unwrap();
    }

    #[test]
    fn a_full_event_asks_before_another_registration() {
        let mut db = memory();
        let e = event(&mut db, row! { "capacity" => 1 });
        let full = AppError::Invalid { field: "capacity", reason: Reason::NotAllowed };
        let a = add(&mut db, &e, row! { "name" => "A" }).unwrap();
        assert_eq!(add(&mut db, &e, row! { "name" => "B" }), Err(full));
        // Someone who isn't registered takes no seat.
        let b = add(&mut db, &e, row! { "name" => "B", "registered" => false }).unwrap();
        let register =
            |db: &mut Connection, over| save(db, &e, Some(b.clone()), row! { "registered" => 1 }, None, over);
        assert_eq!(register(&mut db, false).unwrap_err(), full);
        register(&mut db, true).unwrap();
        // Other edits to a registered person never ask.
        save(&mut db, &e, Some(a), row! { "notes" => "n", "registered" => 1 }, None, false).unwrap();
        super::super::save(&mut db, Some(e.clone()), row! { "capacity" => Value::Null }, None).unwrap();
        add(&mut db, &e, row! { "name" => "C" }).unwrap();
    }

    #[test]
    fn entries_are_checked_and_stay_in_their_event() {
        let mut db = memory();
        let (e, other) = (event(&mut db, Row::new()), event(&mut db, Row::new()));
        for (field, value) in
            [("name", " "), ("email", "a@"), ("phone", "1"), ("role", "vip"), ("registered_on", "x")]
        {
            let mut patch = row! { "name" => "A" };
            patch.insert(field.into(), value.into());
            let error = add(&mut db, &e, patch).unwrap_err();
            assert!(matches!(error, AppError::Invalid { field: f, .. } if f == field), "{field}");
        }
        assert!(add(&mut db, &e, row! { "name" => "A", "event_id" => other }).is_err());
        let a = add(&mut db, &e, row! { "name" => "A" }).unwrap();
        assert!(save(&mut db, &other, Some(a.clone()), row! { "notes" => "n" }, None, false).is_err());
        assert!(matches!(
            save(&mut db, &e, Some(a), row! { "notes" => "n" }, Some(9), false),
            Err(AppError::Conflict)
        ));
        super::super::delete(&mut db, &e).unwrap();
        assert!(add(&mut db, &e, row! { "name" => "A" }).is_err());
    }

    #[test]
    fn making_a_customer_keeps_contact_values_and_unknown_permission_in_one_batch() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let a = add(
            &mut db,
            &e,
            row! { "name" => "Pia Romero", "email" => "pia@x.com", "phone" => "5550001111" },
        )
        .unwrap();
        let receipt = make_customer(&mut db, &a, Some(1), false).unwrap();
        let c = receipt.id.unwrap();
        let record = live(&db, "customer", &c).unwrap();
        assert_eq!(
            [&record["name"], &record["email"], &record["phone"], &record["permission"], &record["status"]],
            ["Pia Romero", "pia@x.com", "5550001111", "unknown", "lead"]
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM status_history WHERE customer_id = ?1", [&c]).unwrap(),
            1
        );
        assert_eq!(live(&db, "event_attendee", &a).unwrap()["customer_id"], c);
        assert_eq!(make_customer(&mut db, &a, None, true).unwrap_err(), AppError::Conflict);
        undo(&mut db, &receipt.batch).unwrap();
        assert!(live(&db, "customer", &c).is_err());
        assert!(live(&db, "event_attendee", &a).unwrap()["customer_id"].is_null());
    }

    #[test]
    fn a_failed_conversion_saves_nothing() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let a = add(&mut db, &e, row! { "name" => "Pia" }).unwrap();
        assert_eq!(make_customer(&mut db, &a, Some(9), false).unwrap_err(), AppError::Conflict);
        assert_eq!(count(&db, "SELECT count(*) FROM customer", []).unwrap(), 0);
        // A marked address that the customer form would refuse.
        db.execute("UPDATE event_attendee SET email = 'bad'", []).unwrap();
        assert!(matches!(
            make_customer(&mut db, &a, None, false),
            Err(AppError::Invalid { field: "email", .. })
        ));
        assert_eq!(count(&db, "SELECT count(*) FROM customer", []).unwrap(), 0);
    }

    #[test]
    fn duplicates_are_found_by_email_phone_and_name() {
        let mut db = memory();
        let e = event(&mut db, Row::new());
        let by_email = customer(&mut db, row! { "name" => "X", "email" => "PIA@x.com" });
        let by_phone = customer(&mut db, row! { "name" => "Y", "phone" => "+1 (555) 000-1111" });
        let by_name = customer(&mut db, row! { "name" => "pia  ROMERO" });
        customer(&mut db, row! { "name" => "Nobody" });
        let a = add(
            &mut db,
            &e,
            row! { "name" => "Pia Romero", "email" => "pia@x.com", "phone" => "555-000-1111" },
        )
        .unwrap();
        let taken = add(&mut db, &e, row! { "customer_id" => by_name }).unwrap();
        let found = matches(&db, &a).unwrap();
        let why =
            |id: &str| found.iter().find(|c| c["id"] == id).unwrap()["why"][0].as_str().unwrap().to_owned();
        assert_eq!(found.len(), 3);
        assert_eq!([why(&by_email), why(&by_phone), why(&by_name)], ["email", "phone", "name"]);
        assert_eq!(found.iter().find(|c| c["id"] == by_name).unwrap()["attendee_id"], taken);
        assert_eq!(make_customer(&mut db, &a, None, false).unwrap_err(), AppError::Conflict);
        customers::delete(&mut db, &by_email).unwrap();
        assert_eq!(matches(&db, &a).unwrap().len(), 2);
        make_customer(&mut db, &a, None, true).unwrap();
    }
}
