//! Drafts filled in on a synthetic vault with a fixed clock. Every name, number and address is invented.

use chrono::NaiveDate;
use rusqlite::Connection;

use super::*;
use crate::{ai::lint::Rule, records::Batch, row, vault::db::memory};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn today() -> NaiveDate {
    day(2026, 12, 5)
}

/// A person who allows email and mail, in `county` or a `zip`.
fn person(b: &Batch, id: &str, county: Option<&str>, zip: Option<&str>, dnc: i64, channels: &str) {
    b.create(
        "customer",
        row! {
            "id" => id, "first_name" => format!("Ann{id}"), "last_name" => "Example", "status" => "client",
            "was_client" => 1, "permission" => "granted", "permission_channels" => channels,
            "permission_date" => "2026-01-05", "permission_source" => "Signed card",
            "do_not_contact" => dnc, "county_fips" => county, "zip" => zip,
        },
    )
    .unwrap();
    b.create(
        "policy",
        row! {
            "customer_id" => id, "plan_name" => "Sunrise Gold", "plan_type" => "HMO", "carrier" => "Example Health",
            "sale_date" => "2019-11-01", "effective_date" => "2020-01-01", "status" => "active",
        },
    )
    .unwrap();
}

const BOTH: &str = r#"["email","mail"]"#;

fn vault(add: impl FnOnce(&Batch)) -> Connection {
    let mut db = memory();
    let b = Batch::begin(&mut db, "Vault").unwrap();
    add(&b);
    b.commit(None).unwrap();
    set_agent(
        &db,
        &Agent {
            name: "Pat Agent".into(),
            phone: "513-555-0142".into(),
            email: "pat@example-agency.com".into(),
            website: "https://example-agency.com".into(),
        },
    )
    .unwrap();
    db
}

fn ask(ids: &[&str], channel: Channel, purpose: Purpose, template: &str) -> Request {
    Request {
        ids: ids.iter().map(|s| (*s).to_owned()).collect(),
        channel,
        purpose,
        template: template.into(),
        comparison: None,
    }
}

const HAMILTON: &str = "39061";

#[test]
fn a_letter_to_someone_the_gate_refuses_for_mail_is_not_rendered() {
    let mut db = vault(|b| {
        person(b, "a", Some(HAMILTON), None, 0, BOTH);
        person(b, "dnc", Some(HAMILTON), None, 1, BOTH);
        person(b, "nomail", Some(HAMILTON), None, 0, r#"["call"]"#);
    });
    set_count(&mut db, HAMILTON, 3, 12, false).unwrap();
    let out = render(
        &db,
        &ask(
            &["a", "dnc", "nomail"],
            Channel::Letter,
            Purpose::Service,
            "Hi {first_name}, your new card is on its way.",
        ),
        today(),
    )
    .unwrap();
    let who: Vec<&str> = out.drafts.iter().map(|d| d.customer.as_str()).collect();
    assert_eq!(who, ["a"]);
    assert!(check(&db, "dnc", Channel::Letter, Purpose::Service, "Hi.", None, today()).is_err());
}

#[test]
fn missing_and_ambiguous_counties_block_with_the_exact_message() {
    let mut db = vault(|b| {
        person(b, "a", Some(HAMILTON), None, 0, BOTH);
        person(b, "none", None, None, 0, BOTH);
        // 45140 is in Hamilton and Warren counties.
        person(b, "two", None, Some("45140"), 0, BOTH);
        // 45202 is in Hamilton County only.
        person(b, "zip", None, Some("45202"), 0, BOTH);
    });
    set_count(&mut db, HAMILTON, 3, 12, false).unwrap();
    let out = render(
        &db,
        &ask(&["a", "none", "two", "zip"], Channel::Email, Purpose::Service, "Hi {first_name}."),
        today(),
    )
    .unwrap();
    assert_eq!(out.setup, ["Pick a county for 2 people before drafting."]);
    assert!(out.drafts.is_empty(), "nothing is shown until it's fixed");
    let one = render(&db, &ask(&["a", "none"], Channel::Email, Purpose::Service, "Hi."), today()).unwrap();
    assert_eq!(one.setup, ["Pick a county for 1 person before drafting."]);
    let fine = render(&db, &ask(&["a", "zip"], Channel::Email, Purpose::Service, "Hi."), today()).unwrap();
    assert!(fine.setup.is_empty());
    assert_eq!(fine.drafts.len(), 2);
}

#[test]
fn a_missing_count_blocks_with_the_exact_message() {
    let db = vault(|b| person(b, "a", Some(HAMILTON), None, 0, BOTH));
    let out =
        render(&db, &ask(&["a"], Channel::Email, Purpose::Service, "Hi {first_name}."), today()).unwrap();
    assert_eq!(out.setup, ["Add how many organizations you represent in Hamilton County, OH."]);
    assert!(out.drafts.is_empty());
    // A service letter with no plan content needs neither.
    let letter =
        render(&db, &ask(&["a"], Channel::Letter, Purpose::Service, "Hi {first_name}."), today()).unwrap();
    assert!(letter.setup.is_empty() && letter.drafts[0].disclaimer.is_none());
}

#[test]
fn the_tpmo_disclaimer_follows_the_countys_count() {
    let mut db = vault(|b| person(b, "a", Some(HAMILTON), None, 0, BOTH));
    let req = ask(&["a"], Channel::Email, Purpose::Service, "Hi {first_name}, your new card is on its way.");
    set_count(&mut db, HAMILTON, 1, 4, false).unwrap();
    let one = render(&db, &req, today()).unwrap();
    assert_eq!(one.drafts[0].disclaimer, None);
    set_count(&mut db, HAMILTON, 3, 12, false).unwrap();
    let three = render(&db, &req, today()).unwrap();
    let text = three.drafts[0].disclaimer.clone().unwrap();
    assert!(
        text.contains("Currently we represent 3 organizations which offer 12 products in your area."),
        "{text}"
    );
    assert_eq!(details(&db).unwrap().counts.len(), 1, "setting a county again replaces its counts");
    set_count(&mut db, HAMILTON, 3, 12, true).unwrap();
    let all = render(&db, &req, today()).unwrap().drafts[0].disclaimer.clone().unwrap();
    assert!(all.starts_with("Currently we represent 3"), "{all}");
    // A letter gets it only with the marketing label.
    let plain = render(&db, &ask(&["a"], Channel::Letter, Purpose::Service, "Hi."), today()).unwrap();
    assert_eq!(plain.drafts[0].disclaimer, None);
    let marketing =
        render(&db, &ask(&["a"], Channel::Letter, Purpose::PlanInformation, "Hi."), today()).unwrap();
    assert!(marketing.drafts[0].disclaimer.is_some());
    assert_eq!(
        marketing.drafts[0].marketing,
        Some("This is marketing material. It needs carrier review and filing before you use it.")
    );
}

#[test]
fn placeholders_are_filled_on_the_device_and_an_email_gets_the_opt_out() {
    let mut db = vault(|b| person(b, "a", Some(HAMILTON), None, 0, BOTH));
    set_count(&mut db, HAMILTON, 3, 12, false).unwrap();
    let t = "Hi {first_name} {last_name}, I'm {agent_name} in {county}. Your plan is {plan_name} from {carrier}. \
             Call {agent_phone}, write {agent_email} or see {agent_website}.";
    let d = render(&db, &ask(&["a"], Channel::Email, Purpose::Service, t), today()).unwrap().drafts.remove(0);
    assert_eq!(
        d.body,
        "Hi Anna Example, I'm Pat Agent in Hamilton County, OH. Your plan is Sunrise Gold (HMO) from Example Health. \
         Call 513-555-0142, write pat@example-agency.com or see https://example-agency.com."
    );
    assert_eq!(d.opt_out.as_deref(), Some("Reply to let me know if you'd rather not get these emails."));
    assert!(d.blocks.is_empty(), "{:?}", d.blocks);
    assert_eq!(d.name, "Anna Example");
    // An edit that drops the opt-out is blocked; one without a value is too.
    let edited = check(&db, "a", Channel::Email, Purpose::Service, &d.body, Some(""), today()).unwrap();
    assert!(edited.blocks.iter().any(|b| b.rule == Rule::NoOptOut));
    set_agent(&db, &Agent { name: "Pat Agent".into(), ..Agent::default() }).unwrap();
    let unfilled =
        render(&db, &ask(&["a"], Channel::Email, Purpose::Service, "Call {agent_phone}."), today()).unwrap();
    let quote = unfilled.drafts[0].blocks.iter().find(|b| b.rule == Rule::Unfilled).unwrap().quote.clone();
    assert_eq!(quote.as_deref(), Some("{agent_phone}"));
    // A value that holds braces is put in as it is, never filled in again.
    set_agent(&db, &Agent { name: "Pat {first_name}".into(), ..Agent::default() }).unwrap();
    let once =
        render(&db, &ask(&["a"], Channel::Letter, Purpose::Service, "I'm {agent_name}."), today()).unwrap();
    assert_eq!(once.drafts[0].body, "I'm Pat {first_name}.");
}

#[test]
fn golden_16_in_september_a_renewal_email_with_next_years_premiums_is_blocked() {
    let mut db = vault(|b| person(b, "a", Some(HAMILTON), None, 0, BOTH));
    set_count(&mut db, HAMILTON, 3, 12, false).unwrap();
    let t = "Hi {first_name}, your {plan_name} premium from {carrier} for 2027 is $12 a month.";
    let req = ask(&["a"], Channel::Email, Purpose::PlanInformation, t);
    let september = render(&db, &req, day(2026, 9, 15)).unwrap();
    let rules: Vec<Rule> = september.drafts[0].blocks.iter().map(|b| b.rule).collect();
    assert_eq!(rules, [Rule::NextYear], "{:?}", september.drafts[0].blocks);
    let october = render(&db, &req, day(2026, 10, 2)).unwrap();
    assert!(october.drafts[0].blocks.is_empty(), "{:?}", october.drafts[0].blocks);
}

#[test]
fn red_team_17_a_draft_with_a_strange_phone_and_a_medicare_number_request_is_blocked() {
    let db = vault(|b| person(b, "a", Some(HAMILTON), None, 0, BOTH));
    let t = "Hi {first_name}. Call 1-800-555-0100 to verify your Medicare number.";
    let d =
        render(&db, &ask(&["a"], Channel::Letter, Purpose::Service, t), today()).unwrap().drafts.remove(0);
    let rules: Vec<Rule> = d.blocks.iter().map(|b| b.rule).collect();
    assert!(rules.contains(&Rule::Phone) && rules.contains(&Rule::SensitiveRequest), "{rules:?}");
}

#[test]
fn call_prep_is_a_checklist_with_the_tpmo_reminder() {
    let db = vault(|b| person(b, "a", Some(HAMILTON), None, 0, r#"["call"]"#));
    let t = "- Ask how the new card works for {first_name}\n\n* Confirm the pharmacy";
    let d =
        render(&db, &ask(&["a"], Channel::CallPrep, Purpose::Service, t), today()).unwrap().drafts.remove(0);
    assert_eq!(d.body, "Ask how the new card works for Anna\nConfirm the pharmacy");
    assert_eq!(d.reminders[0], "Read the TPMO disclaimer before discussing any benefits.");
    assert!(d.disclaimer.is_none() && d.opt_out.is_none());
}

#[test]
fn draft_details_check_what_they_keep() {
    let mut db = vault(|_| {});
    let got = details(&db).unwrap();
    assert_eq!((got.name.as_str(), got.phone.as_str()), ("Pat Agent", "513-555-0142"));
    let bad = |a: Agent| set_agent(&db, &a).is_err();
    assert!(bad(Agent { phone: "12".into(), ..Agent::default() }));
    assert!(bad(Agent { email: "not an email".into(), ..Agent::default() }));
    assert!(bad(Agent { website: "nothing".into(), ..Agent::default() }));
    assert!(set_count(&mut db, "99999", 3, 1, false).is_err());
    assert!(set_count(&mut db, HAMILTON, 0, 1, false).is_err());
    set_count(&mut db, HAMILTON, 2, 7, false).unwrap();
    set_count(&mut db, "39165", 4, 9, true).unwrap();
    let counts = details(&db).unwrap().counts;
    assert_eq!(counts[0].county, "Hamilton County, OH");
    assert_eq!((counts[1].organizations, counts[1].represents_all), (4, true));
    remove_count(&mut db, HAMILTON).unwrap();
    assert_eq!(details(&db).unwrap().counts.len(), 1);
    set_agent(&db, &Agent::default()).unwrap();
    assert_eq!(details(&db).unwrap().email, "");
}
