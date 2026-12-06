//! Data-safety review of Fill in missing info. Each test states what the owner decisions require and fails
//! while the code does otherwise. Every person here is invented.

use rusqlite::Connection;

use super::{fill_typed, fill_typed_apply};
use crate::{
    records::{Row, customers, live, undo},
    row,
    scan::{
        accept::{self, Choice, Outcome},
        fill::{self, Kind, Plan},
    },
};

fn add(db: &mut Connection, person: Row) -> String {
    customers::save(db, None, person, None, None).unwrap().id.unwrap()
}

fn only_entry(plan: &Plan) -> &fill::Entry {
    assert_eq!(plan.entries.len(), 1, "{plan:#?}");
    &plan.entries[0]
}

fn review(db: &Connection) -> Plan {
    fill::refresh(db).unwrap();
    fill::plan(db).unwrap()
}

/// Applies without finishing, so the scan stays open and an undo can be followed.
fn apply_open(db: &mut Connection, expected: usize) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::vault::store::Store::new(dir.path(), crate::vault::crypto::Key::random());
    let choice = Choice { status: "lead".into(), keep: false, finish: false };
    accept::fill(db, &store, &choice, &[], expected).unwrap()
}

/// Owner decision 3: "Two customers that both fit a row also go to that list, never filled automatically."
/// A father and son share a name and a household phone. Only the father has the phone in Nura. The printed row
/// is the son. Today the father is filled with the son's birth date, without a question.
#[test]
fn two_customers_with_the_same_name_never_fill_automatically() {
    let mut db = crate::vault::db::memory();
    let father = add(&mut db, row! { "name" => "John Smith", "phone" => "555-555-0101" });
    let _son = add(&mut db, row! { "name" => "John Smith" });
    let plan = fill_typed(&mut db, &[["SMITH, JOHN", "05/05/1985", "(555) 555-0101", "12 Elm St"]]);
    let found = only_entry(&plan);
    assert_eq!(
        (found.kind, plan.summary.customers),
        (Kind::Question, 0),
        "two customers fit the row by name; it must be asked. Father would get birth date {:?}",
        found.fills.iter().find(|f| f.field == "birth_date").and_then(|f| f.value.clone())
    );
    assert!(live(&db, "customer", &father).unwrap()["birth_date"].is_null());
}

/// A suffix-only difference is a second customer who fits the row (`Near`). With a shared household phone the
/// unsuffixed customer is filled automatically even though the row may be the Jr.
#[test]
fn a_jr_in_the_same_household_makes_the_row_a_question() {
    let mut db = crate::vault::db::memory();
    add(&mut db, row! { "name" => "John Smith", "phone" => "555-555-0101" });
    add(&mut db, row! { "name" => "John Smith Jr", "phone" => "555-555-0101" });
    let plan = fill_typed(&mut db, &[["SMITH, JOHN", "05/05/1985", "(555) 555-0101", "12 Elm St"]]);
    assert_eq!(only_entry(&plan).kind, Kind::Question, "{plan:#?}");
}

/// Two different middle names on both sides are evidence of two people, yet `name_fit` calls them `Same`, and a
/// shared household phone then fills Mary Beth with Mary Ann's birth date.
#[test]
fn different_middle_names_are_not_the_same_name() {
    let mut db = crate::vault::db::memory();
    let beth = add(&mut db, row! { "name" => "Mary Beth Jones", "phone" => "555-555-0102" });
    let plan = fill_typed(&mut db, &[["JONES, MARY ANN", "03/03/1950", "(555) 555-0102", "4 Pine Ct"]]);
    assert_ne!(only_entry(&plan).kind, Kind::Ready, "{plan:#?}");
    if plan.summary.customers > 0 {
        fill_typed_apply(&mut db, plan.summary.customers);
    }
    assert!(
        live(&db, "customer", &beth).unwrap()["birth_date"].is_null(),
        "Mary Ann's birth date went to Mary Beth"
    );
}

/// The customer's ZIP column is blank but the address in Nura ends in 45040. The paper prints a different
/// address ending in 45402. The address is listed as a difference (not tapped), yet the ZIP from that untapped
/// address fills, so the customer ends up with an address in Mason and a ZIP and county in Dayton.
#[test]
fn a_zip_never_fills_from_an_address_that_differs_from_nura() {
    let mut db = crate::vault::db::memory();
    let ruth = add(
        &mut db,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "address" => "12 Elm St, Mason OH 45040" },
    );
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "400 Pine Rd, Dayton OH 45402"]],
    );
    let found = only_entry(&plan);
    assert!(found.differences.iter().any(|d| d.field == "address"), "{found:#?}");
    if plan.summary.customers > 0 {
        fill_typed_apply(&mut db, plan.summary.customers);
    }
    let now = live(&db, "customer", &ruth).unwrap();
    assert_ne!(
        now["zip"].as_str(),
        Some("45402"),
        "address {:?} but zip {:?}, county {:?}",
        now["address"],
        now["zip"],
        now["county_fips"]
    );
}

/// "Use paper" on a difference confirms against whatever version is live when the tap arrives, not the one the
/// user was shown. A phone that changed in between (a sync from the iPad) is overwritten by the paper's value,
/// though the user only ever saw and tapped the old one.
#[test]
fn a_tapped_difference_does_not_overwrite_a_value_the_user_never_saw() {
    let mut db = crate::vault::db::memory();
    let ruth = add(
        &mut db,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "555-010-0100" },
    );
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"]],
    );
    let shown = only_entry(&plan);
    let phone = shown.differences.iter().find(|d| d.field == "phone").expect("phone is a difference");
    assert_eq!(phone.now, "555-010-0100");
    let row_id = shown.id.clone();
    let seen = shown.version;
    // Meanwhile another device changes the phone.
    customers::save(&mut db, Some(ruth.clone()), row! { "phone" => "555-010-0199" }, None, None).unwrap();
    // The user taps "Use paper" on the difference they saw.
    let _ = fill::decide(&db, &row_id, Some(&ruth), "approved", &["phone".to_owned()], seen);
    let plan = review(&db);
    if plan.summary.customers > 0 {
        fill_typed_apply(&mut db, plan.summary.customers);
    }
    let now = live(&db, "customer", &ruth).unwrap();
    let digits: String =
        now["phone"].as_str().unwrap_or_default().chars().filter(char::is_ascii_digit).collect();
    assert_eq!(digits, "5550100199", "the newer phone was overwritten without being shown");
}

/// After an undo, `follow_undo` adopts whatever version the customer has when it next runs. An edit made between
/// the undo and the next review is taken as confirmed, and a tapped difference overwrites the new value.
#[test]
fn an_edit_after_undo_is_asked_about_again() {
    let mut db = crate::vault::db::memory();
    let ruth = add(
        &mut db,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "555-010-0100" },
    );
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"]],
    );
    let (row_id, seen) = (only_entry(&plan).id.clone(), only_entry(&plan).version);
    fill::decide(&db, &row_id, Some(&ruth), "approved", &["phone".to_owned()], seen).unwrap();
    assert_eq!(review(&db).summary.customers, 1);
    let receipt = apply_open(&mut db, 1).receipt.unwrap();
    undo(&mut db, &receipt.batch).unwrap();
    // From the customer's page, the user types a new phone.
    customers::save(&mut db, Some(ruth.clone()), row! { "phone" => "555-010-0199" }, None, None).unwrap();
    let plan = review(&db);
    assert_ne!(only_entry(&plan).kind, Kind::Ready, "the customer changed after the undo: {plan:#?}");
    if plan.summary.customers > 0 {
        apply_open(&mut db, plan.summary.customers);
    }
    let digits: String = live(&db, "customer", &ruth).unwrap()["phone"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    assert_eq!(digits, "5550100199");
}

/// Apply checks only the target's version, not whether the row still matches one customer. A second Ruth who
/// arrives by sync between the review and the tap makes the row ambiguous, yet the first Ruth is filled.
#[test]
fn apply_does_not_fill_a_row_that_became_ambiguous() {
    let mut db = crate::vault::db::memory();
    let ruth = add(&mut db, row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12" });
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"]],
    );
    assert_eq!(plan.summary.customers, 1);
    add(&mut db, row! { "name" => "Ruth Alvarez", "phone" => "555-555-0142" });
    let done = apply_open(&mut db, 1);
    assert!(
        done.receipt.is_none() && live(&db, "customer", &ruth).unwrap()["zip"].is_null(),
        "filled though two customers now fit"
    );
}

/// Taking the paper's address on purpose brings its ZIP and county along, so the two stay together.
#[test]
fn a_zip_fills_with_the_address_the_user_took_from_paper() {
    let mut db = crate::vault::db::memory();
    let ruth = add(
        &mut db,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "address" => "12 Elm St, Mason OH 45040" },
    );
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "400 Pine Rd, Dayton OH 45402"]],
    );
    let found = only_entry(&plan);
    assert!(found.fills.iter().all(|f| f.field != "zip"), "{found:#?}");
    fill::decide(&db, &found.id, Some(&ruth), "approved", &["address".to_owned()], found.version).unwrap();
    let plan = review(&db);
    assert!(only_entry(&plan).fills.iter().any(|f| f.field == "zip"), "{plan:#?}");
    fill_typed_apply(&mut db, plan.summary.customers);
    let now = live(&db, "customer", &ruth).unwrap();
    assert_eq!(
        (now["address"].as_str(), now["zip"].as_str()),
        (Some("400 Pine Rd, Dayton OH 45402"), Some("45402"))
    );
}

/// A street-only address in Nura and the same street with its town on paper agree, so the ZIP fills and no
/// difference is listed. This is the motivating case: imported customers without ZIPs.
#[test]
fn the_same_street_with_its_town_fills_the_zip() {
    let mut db = crate::vault::db::memory();
    let ruth = add(
        &mut db,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "address" => "12 Elm St" },
    );
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"]],
    );
    let found = only_entry(&plan);
    assert!(found.differences.is_empty(), "{found:#?}");
    fill_typed_apply(&mut db, plan.summary.customers);
    assert_eq!(live(&db, "customer", &ruth).unwrap()["zip"], "45040");
}

/// "Is this the same person?" shows what Nura has beside the paper, and the version the user saw.
#[test]
fn a_question_shows_what_nura_has() {
    let mut db = crate::vault::db::memory();
    add(&mut db, row! { "name" => "Harold Finch", "phone" => "555-555-0107", "address" => "9 Oak Ave" });
    let plan = fill_typed(&mut db, &[["FINCH, HAROLD", "", "(555) 555-0199", ""]]);
    let found = only_entry(&plan);
    assert_eq!(found.kind, Kind::Question);
    let c = &found.candidates[0];
    assert_eq!(c.values, [("phone", "555-555-0107".to_owned()), ("address", "9 Oak Ave".to_owned())]);
    assert_eq!(c.version, Some(1));
}

/// Owner decision 2: every value the paper says otherwise is listed, also a ZIP that can't fill because the
/// address differs, a difference of a customer who has every field, and one Nura isn't sure it read right. An
/// unsure one can't be taken from paper.
#[test]
fn every_differing_value_is_listed() {
    let mut db = crate::vault::db::memory();
    add(
        &mut db,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "555-555-0100",
        "address" => "12 Elm St, Mason OH 45040", "zip" => "45040" },
    );
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "400 Pine Rd, Dayton OH 45402"]],
    );
    let found = only_entry(&plan);
    assert_eq!(found.kind, Kind::Nothing, "{found:#?}");
    let mut fields: Vec<&str> = found.differences.iter().map(|d| d.field).collect();
    fields.sort_unstable();
    assert_eq!(fields, ["address", "phone", "zip"], "{found:#?}");

    // The phone is smudged now.
    db.execute(
        "UPDATE scan_record SET cells = json_set(cells, '$[2].sure', 0.3), checked = '[]' WHERE id = ?1",
        [&found.id],
    )
    .unwrap();
    let plan = review(&db);
    let found = only_entry(&plan);
    let phone = found.differences.iter().find(|d| d.field == "phone").unwrap();
    assert!(phone.open && !phone.used, "{phone:#?}");
    let target = found.customer.as_ref().unwrap().id.clone();
    assert!(
        fill::decide(&db, &found.id, Some(&target), "approved", &["phone".to_owned()], found.version)
            .is_err()
    );
}
