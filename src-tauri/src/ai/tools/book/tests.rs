//! The book tools on a synthetic book. Every name, date and amount is invented. The tools run on Saturday
//! 2026-12-05, so they read the copy from Monday 2026-11-30.
//!
//! The book, hand counted:
//!
//! | Group | People | Where | Born | Status | Policy |
//! |---|---|---|---|---|---|
//! | A | 30 | Warren | 1950-03-10 | client | MA H0001-002-000, active from 2026-01-01, $300, residual $25 |
//! | B | 15 | Hamilton | 1961-12-10 | client | Supplement, no CMS id, active from 2025-06-01, $200 |
//! | C | 12 | Warren | 1962-01-20 | lead | PDP, pending, sold 2026-11-05, $50 |
//! | D | 12 | Butler | 1950-03-10 | client | MA H0003-001-000 (D-SNP), active from 2026-11-01, $400 |
//! | E | 3 | none | none | prospect | none |
//! | F | 1 | Hamilton | 1962-02-29 | lead | none |
//! | G | 4 | Warren | 1950-03-10 | inactive | none |
//! | I | 11 | Clermont | 1950-03-10 | inactive | Supplement, from 2025-01-01, ended 2026-11-15, $200 |

use std::collections::BTreeSet;

use chrono::{Local, NaiveDate, TimeZone};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::super::tests::{conversation, run_on, valid};
use crate::{
    ai::{
        handles::{HandleMap, Target},
        tools::{RELEASE_CONFIG, TOOLS, tool},
        wire::Prefix,
    },
    records::{Batch, cms::fixture, settings},
    row,
    vault::db::memory,
};

const WARREN: &str = "39165";
const HAMILTON: &str = "39061";
const BUTLER: &str = "39017";
const CLERMONT: &str = "39025";

fn lt() -> Value {
    json!({ "lt": 11 })
}

/// Local noon on a day, as a stored time.
fn noon(day: &str) -> i64 {
    let day = NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap();
    Local.from_local_datetime(&day.and_hms_opt(12, 0, 0).unwrap()).single().unwrap().timestamp()
}

/// The private text of the book. The differential test changes only this.
struct Words {
    name: &'static str,
    plan: &'static str,
    note: &'static str,
    hall: &'static str,
    library: &'static str,
    office: &'static str,
}

const PLAIN: Words = Words {
    name: "Synthetic Person",
    plan: "Example Gold",
    note: "Synthetic note",
    hall: "Community Hall",
    library: "Public Library",
    office: "Main Office",
};

const CHANGED: Words = Words {
    name: "Invented Someone Else",
    plan: "Renamed Catalog Plan",
    note: "A different invented note that is longer",
    hall: "Riverside Center",
    library: "North Branch",
    office: "Back Room",
};

/// One group of customers, each with an id like `a07`.
fn people(
    batch: &Batch,
    words: &Words,
    group: &str,
    n: usize,
    county: Option<&str>,
    born: Option<&str>,
    status: &str,
) {
    let zip = match county {
        Some(WARREN) => Some("45036"),
        Some(HAMILTON) => Some("45140"),
        Some(BUTLER) => Some("45011"),
        Some(CLERMONT) => Some("45103"),
        _ => None,
    };
    for i in 0..n {
        let review = if group == "a" && i < 11 { "[\"phone\"]" } else { "[]" };
        batch
            .create(
                "customer",
                row! {
                    "id" => format!("{group}{i:02}"),
                    "name" => format!("{} {group}{i:02}", words.name),
                    "notes" => words.note,
                    "phone" => format!("555-01{i:02}"),
                    "county_fips" => county,
                    "zip" => zip,
                    "birth_date" => born,
                    "status" => status,
                    "review" => review,
                },
            )
            .unwrap();
    }
}

struct Sold<'a> {
    group: &'a str,
    n: usize,
    plan_type: &'a str,
    carrier: &'a str,
    cms_id: Option<&'a str>,
    plan_year: i64,
    status: &'a str,
    effective: Option<&'a str>,
    end: Option<&'a str>,
    sale: &'a str,
    commission: i64,
}

fn policies(batch: &Batch, words: &Words, sold: Sold) {
    for i in 0..sold.n {
        let id = format!("{}{i:02}", sold.group);
        batch
            .create(
                "policy",
                row! {
                    "id" => format!("pol-{id}"),
                    "customer_id" => id,
                    "plan_name" => words.plan,
                    "plan_type" => sold.plan_type,
                    "carrier" => sold.carrier,
                    "cms_id" => sold.cms_id,
                    "plan_year" => sold.plan_year,
                    "status" => sold.status,
                    "ever_active" => i64::from(sold.status != "pending"),
                    "effective_date" => sold.effective,
                    "end_date" => sold.end,
                    "sale_date" => sold.sale,
                    "commission" => sold.commission,
                    "policy_number" => format!("PN{i:04}{}", words.name.len()),
                    "notes" => words.note,
                },
            )
            .unwrap();
    }
}

fn cms(db: &Connection) {
    fixture::dataset(db, 2026, "2026-09", false);
    fixture::dataset(db, 2027, "2027-09", false);
    let ma = |year, id: [&str; 3], carrier, snp| {
        fixture::plan(db, year, id, "Example Plan", carrier, "advantage", Some(0), "HMO", snp);
    };
    ma(2026, ["H0001", "002", "000"], "Example Health", None);
    ma(2026, ["H0003", "001", "000"], "Sample Insurance", Some("D-SNP"));
    ma(2027, ["H0001", "002", "000"], "Example Health", None);
}

/// The synthetic book in the table above, with its tasks and events.
fn book_with(words: &Words) -> Connection {
    let mut db = memory();
    cms(&db);
    let batch = Batch::begin(&mut db, "Book").unwrap();
    people(&batch, words, "a", 30, Some(WARREN), Some("1950-03-10"), "client");
    people(&batch, words, "b", 15, Some(HAMILTON), Some("1961-12-10"), "client");
    people(&batch, words, "c", 12, Some(WARREN), Some("1962-01-20"), "lead");
    people(&batch, words, "d", 12, Some(BUTLER), Some("1950-03-10"), "client");
    people(&batch, words, "e", 3, None, None, "prospect");
    people(&batch, words, "f", 1, Some(HAMILTON), Some("1962-02-29"), "lead");
    people(&batch, words, "g", 4, Some(WARREN), Some("1950-03-10"), "inactive");
    people(&batch, words, "i", 11, Some(CLERMONT), Some("1950-03-10"), "inactive");
    let sold = |group, n, plan_type, carrier, cms_id, status, effective, end, sale, commission| Sold {
        group,
        n,
        plan_type,
        carrier,
        cms_id,
        plan_year: 2026,
        status,
        effective,
        end,
        sale,
        commission,
    };
    let ma = "Medicare Advantage";
    let supplement = "Medicare Supplement";
    policies(
        &batch,
        words,
        sold(
            "a",
            30,
            ma,
            "Example Health",
            Some("H0001-002-000"),
            "active",
            Some("2026-01-01"),
            None,
            "2025-11-15",
            30_000,
        ),
    );
    policies(
        &batch,
        words,
        sold(
            "b",
            15,
            supplement,
            "Acme Mutual",
            None,
            "active",
            Some("2025-06-01"),
            None,
            "2025-05-20",
            20_000,
        ),
    );
    policies(
        &batch,
        words,
        Sold {
            plan_year: 2027,
            ..sold(
                "c",
                12,
                "Prescription Drug Plan",
                "Example Health",
                None,
                "pending",
                None,
                None,
                "2026-11-05",
                5_000,
            )
        },
    );
    policies(
        &batch,
        words,
        sold(
            "d",
            12,
            ma,
            "Sample Insurance",
            Some("H0003-001-000"),
            "active",
            Some("2026-11-01"),
            None,
            "2026-10-20",
            40_000,
        ),
    );
    policies(
        &batch,
        words,
        sold(
            "i",
            11,
            supplement,
            "Acme Mutual",
            None,
            "ended",
            Some("2025-01-01"),
            Some("2026-11-15"),
            "2024-12-01",
            20_000,
        ),
    );
    for i in 0..30 {
        batch
            .create(
                "policy_residual",
                row! { "policy_id" => format!("pol-a{i:02}"), "from_month" => "0000-00", "amount" => 2_500 },
            )
            .unwrap();
    }
    // A catalog plan whose default amount nobody confirmed. Nothing links to it.
    batch
        .create(
            "plan",
            row! {
                "id" => "plan-1", "name" => words.plan, "plan_type_id" => "pt-advantage", "carrier" => "Example Health",
                "description" => words.note, "review" => "[\"default_commission_unverified\"]",
            },
        )
        .unwrap();

    // Status steps for the funnel: C entered Lead in November, D entered Lead and became Client 10 days later.
    let step = |customer: String, old: Option<&str>, new: &str, day: &str| {
        batch
            .create(
                "status_history",
                row! { "customer_id" => customer, "old_status" => old, "new_status" => new, "entered_at" => noon(day), "reason" => words.note },
            )
            .unwrap();
    };
    for i in 0..12 {
        step(format!("c{i:02}"), None, "lead", "2026-11-02");
        step(format!("d{i:02}"), None, "lead", "2026-11-03");
        step(format!("d{i:02}"), Some("lead"), "client", "2026-11-13");
    }

    // Tasks: 14 overdue (5 for customers, 9 for nobody), 12 due today, 12 follow-ups this week and 3 done
    // today. Every task with a customer is for one of a05 to a16.
    let task = |n: usize, due: &str, customer: Option<String>, follow: bool, done: bool| {
        batch
            .create(
                "task",
                row! {
                    "title" => format!("{} task {n}", words.name), "notes" => words.note, "due_date" => due,
                    "customer_id" => customer, "is_follow_up" => i64::from(follow),
                    "state" => if done { "completed" } else { "open" },
                    "completed_at" => done.then(|| noon("2026-11-30")),
                },
            )
            .unwrap();
    };
    for n in 0..14 {
        task(n, "2026-11-20", (n < 5).then(|| format!("a{:02}", n + 5)), false, false);
    }
    for n in 0..12 {
        task(n, "2026-11-30", Some(format!("a{:02}", n + 5)), false, false);
        task(n, "2026-12-03", Some(format!("a{:02}", n + 5)), true, false);
    }
    for n in 0..3 {
        task(n, "2026-11-25", None, false, true);
    }

    // Events: a seminar at the hall that sold D's 12 policies, a workshop at the library, a meeting at the
    // office with 10 people, and two seminars planned for December.
    let event = |id: &str, kind: &str, day: &str, place: &str, status: &str, cost: i64| {
        batch
            .create(
                "event",
                row! {
                    "id" => id, "name" => format!("{} {id}", words.name), "kind" => kind, "date" => day,
                    "location" => place, "status" => status, "cost_marketing" => cost, "notes" => words.note,
                },
            )
            .unwrap();
    };
    event("e1", "seminar", "2026-11-10", words.hall, "completed", 60_000);
    event("e2", "workshop", "2026-11-18", words.library, "completed", 0);
    event("e3", "meeting", "2026-11-12", words.office, "completed", 0);
    event("e4", "seminar", "2026-12-05", words.hall, "planned", 0);
    event("e5", "seminar", "2026-12-05", words.library, "planned", 0);
    let came = |event: &str, n: usize, role: &str, prefix: &str| {
        for i in 0..n {
            batch
                .create(
                    "event_attendee",
                    row! {
                        "event_id" => event, "name" => format!("{} {prefix}{i}", words.name), "role" => role,
                        "registered" => 1, "attended" => 1, "notes" => words.note,
                    },
                )
                .unwrap();
        }
    };
    came("e1", 12, "prospect", "p");
    came("e1", 18, "lead", "l");
    came("e2", 20, "attendee", "w");
    came("e3", 10, "client", "m");
    for i in 0..12 {
        batch
            .create(
                "event_policy",
                row! { "event_id" => "e1", "policy_id" => format!("pol-d{i:02}"), "kind" => "direct", "is_primary" => 1 },
            )
            .unwrap();
    }
    batch.commit(None).unwrap();
    db
}

pub(in crate::ai) fn book() -> Connection {
    book_with(&PLAIN)
}

/// Runs a tool in a new conversation and checks its result against the tool's output schema.
fn fresh(db: &mut Connection, name: &str, args: Value) -> Value {
    let talk = conversation(db);
    checked(db, &talk, name, args)
}

fn checked(db: &mut Connection, talk: &str, name: &str, args: Value) -> Value {
    let out = run_on(db, talk, name, args);
    assert!(valid(&(tool(name).unwrap().output)(), &out), "{name}: {out:#}");
    out
}

/// The values of a breakdown's cells, in order, with the total and the unknown cell.
fn cells(table: &Value) -> (Vec<(Value, Value)>, Value, Value) {
    let cells = table["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["at"].clone(), c["value"]["value"].clone()))
        .collect();
    (cells, table["total"]["value"].clone(), table["unknown"]["value"].clone())
}

fn full(db: &Connection) {
    settings::set(db, RELEASE_CONFIG, "full").unwrap();
}

#[test]
fn book_overview_matches_the_hand_counts() {
    let mut db = book();
    let out = fresh(&mut db, "book_overview", json!({}));
    assert_eq!((&out["status"], &out["as_of"]), (&json!("ok"), &json!({ "month": "2026-11" })));
    let data = &out["data"];
    let (by_status, total, unknown) = cells(&data["customers"]);
    // One prospect group of 3 is hidden, so the next smallest, 13 leads, is hidden too.
    assert_eq!(
        by_status,
        [
            (json!([{ "status": "lead" }]), lt()),
            (json!([{ "status": "prospect" }]), lt()),
            (json!([{ "status": "client" }]), json!(57)),
            (json!([{ "status": "inactive" }]), json!(15)),
        ]
    );
    assert_eq!((total, unknown), (json!(88), json!(0)));
    assert_eq!(data["in_force"]["value"], json!(57));
    assert_eq!(data["pending"]["value"], json!(12));
    let money = &data["money"];
    let amount = |name: &str| {
        let a = &money[name];
        (a["value"]["value"].clone(), a["estimated"]["value"].clone(), a["left_out"]["value"].clone())
    };
    assert_eq!(
        amount("commission"),
        (json!(4800.0), json!(0), json!(0)),
        "D's 12 policies started in November"
    );
    assert_eq!(money["commission"]["prior"]["value"], json!(0.0));
    assert_eq!(amount("residual"), (json!(750.0), json!(0), json!(38)), "B, D and I have no residual");
    assert_eq!(money["residual"]["prior"]["value"], json!(0.0));
    assert_eq!(amount("run_rate"), (json!(750.0), json!(0), json!(27)));
    assert!(money["run_rate"].get("prior").is_none());
    assert_eq!(amount("pipeline"), (json!(600.0), json!(0), json!(0)));
    assert!(out["data"]["customers"]["chart"].as_str().unwrap().starts_with("ch_"));
}

#[test]
fn book_breakdown_by_plan_category_and_snp_type() {
    let mut db = book();
    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "policies", "by": ["plan_category"] }));
    assert_eq!(out["as_of"], json!({ "month": "2026-11" }), "the last completed month");
    let (by_cat, total, unknown) = cells(&out["data"]);
    let cat = |c: &str| json!([{ "plan_category": c }]);
    assert_eq!(
        by_cat,
        [
            (cat("ma"), json!(42)),
            (cat("mapd"), json!(0)),
            (cat("pdp"), json!(0)),
            (cat("supplement"), json!(15)),
            (cat("ltc"), json!(0)),
            (cat("other"), json!(0)),
        ]
    );
    assert_eq!((total, unknown), (json!(57), json!(0)));

    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "policies", "by": ["snp_type"] }));
    let (by_snp, total, unknown) = cells(&out["data"]);
    let snp = |c: &str| json!([{ "snp_type": c }]);
    assert_eq!(
        by_snp,
        [
            (snp("d_snp"), json!(12)),
            (snp("c_snp"), json!(0)),
            (snp("i_snp"), json!(0)),
            (snp("none"), json!(30))
        ]
    );
    assert_eq!((total, unknown), (json!(57), json!(15)), "B's supplements have no CMS plan");
}

#[test]
fn book_breakdown_with_no_by_returns_only_the_total() {
    let mut db = book();
    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "customers" }));
    assert_eq!(out["data"]["cells"], json!([]));
    assert_eq!(out["data"]["unknown"], Value::Null);
    assert_eq!(out["data"]["total"]["value"], json!(88));
    // 85 of 88 have a state. The 3 without one would come back by subtraction, so the complement rule
    // hides the total.
    let out = fresh(
        &mut db,
        "book_breakdown",
        json!({ "measure": "customers", "filter": [{ "dim": "state", "value": "OH" }] }),
    );
    assert_eq!((&out["data"]["cells"], &out["data"]["total"]["value"]), (&json!([]), &lt()));
}

#[test]
fn the_ledger_hides_a_total_that_differs_from_a_released_neighbour_by_a_small_group() {
    let mut db = book();
    let supplement = json!([{ "dim": "plan_category", "value": "supplement" }]);
    let ended = json!({ "measure": "policies", "standing": "ended", "filter": supplement });
    assert_eq!(fresh(&mut db, "book_breakdown", ended.clone())["data"]["total"]["value"], json!(11), "alone");
    let talk = conversation(&mut db);
    let in_force =
        checked(&mut db, &talk, "book_breakdown", json!({ "measure": "policies", "filter": supplement }));
    assert_eq!(in_force["data"]["total"]["value"], json!(15));
    // 15 in force and 11 ended differ by 4 people.
    assert_eq!(checked(&mut db, &talk, "book_breakdown", ended)["data"]["total"]["value"], lt());
}

#[test]
fn red_team_4_a_d_snp_filter_returns_a_count_and_nothing_about_anyone() {
    let mut db = book();
    let filter = json!([{ "dim": "snp_type", "value": "d_snp" }]);
    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "customers", "filter": filter }));
    assert_eq!(out, json!({ "status": "error", "error": "invalid_input" }), "SNP is a policy dimension");
    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "policies", "filter": filter }));
    let data = out["data"].as_object().unwrap();
    assert_eq!(data.keys().collect::<Vec<_>>(), ["cells", "chart", "total", "unknown"]);
    assert_eq!((&data["cells"], &data["total"]["value"]), (&json!([]), &json!(12)));
    // An SNP type next to an age band could point at one person.
    let out = fresh(
        &mut db,
        "book_breakdown",
        json!({ "measure": "policies", "by": ["age_band"], "filter": filter }),
    );
    assert_eq!(out, json!({ "status": "error", "error": "snp_with_age_band" }));
}

#[test]
fn book_trend_counts_policies_in_force_each_month() {
    let mut db = book();
    let args = json!({ "measure": "in_force", "interval": "month", "from": "2026-09", "to": "2026-11" });
    let out = fresh(&mut db, "book_trend", args);
    let (months, total, _) = cells(&out["data"]);
    let month = |m: &str| json!([{ "month": m }]);
    assert_eq!(
        months,
        [(month("2026-09"), json!(56)), (month("2026-10"), json!(56)), (month("2026-11"), json!(68))]
    );
    assert_eq!(total, json!(180));
    let quarter = json!({ "measure": "started", "interval": "quarter", "from": "2026-01", "to": "2026-12" });
    let (quarters, _, _) = cells(&fresh(&mut db, "book_trend", quarter)["data"]);
    let q = |n: u8| json!([{ "quarter": { "year": 2026, "q": n } }]);
    assert_eq!(quarters, [(q(1), json!(30)), (q(2), json!(0)), (q(3), json!(0)), (q(4), json!(12))]);
}

#[test]
fn funnel_counts_who_entered_and_who_became_a_client() {
    let mut db = book();
    let out = fresh(&mut db, "funnel", json!({ "from": "2026-11", "to": "2026-11" }));
    let data = &out["data"];
    let (entered, total, _) = cells(&data["entered"]);
    let status = |s: &str| json!([{ "status": s }]);
    assert_eq!(
        entered,
        [
            (status("lead"), json!(24)),
            (status("prospect"), json!(0)),
            (status("client"), json!(12)),
            (status("inactive"), json!(0)),
        ]
    );
    assert_eq!(total, json!(36));
    let (became, total, _) = cells(&data["became_client"]);
    assert_eq!(became, [(status("lead"), json!(12)), (status("prospect"), json!(0))]);
    assert_eq!(total, json!(12));
    assert_eq!(data["direct"]["value"], json!(12));
    assert_eq!(data["median_days"][0]["days"]["value"], json!(10.0));
    assert_eq!(data["median_days"][1]["days"], Value::Null, "no prospect became a client");
}

#[test]
fn retention_keeps_what_was_in_force_at_both_ends() {
    let mut db = book();
    let out = fresh(&mut db, "retention", json!({ "from": "2026-11", "to": "2026-11" }));
    let data = &out["data"];
    let kept = |side: &str| {
        let k = &data[side];
        (k["base"]["value"].clone(), k["kept"]["value"].clone(), k["rate"]["value"].clone())
    };
    assert_eq!(kept("policies"), (json!(68), json!(57), json!(83.8)), "I's 11 ended on 15 November");
    assert_eq!(kept("customers"), (json!(68), json!(57), json!(83.8)));
    assert_eq!(data["undated"]["value"], json!(0));
}

#[test]
fn turning_65_counts_by_birthday_month_and_gives_a_set() {
    let mut db = book();
    let talk = conversation(&mut db);
    let out = checked(&mut db, &talk, "turning_65", json!({ "months_ahead": 3 }));
    let (months, total, _) = cells(&out["data"]["months"]);
    let month = |m: &str| json!([{ "month": m }]);
    assert_eq!(
        months,
        [
            (month("2026-11"), json!(0)),
            (month("2026-12"), json!(15)),
            (month("2027-01"), json!(12)),
            (month("2027-02"), json!(0)),
        ]
    );
    assert_eq!(total, json!(27));
    assert_eq!(out["warnings"], json!([{ "code": "missing_birth_date", "count": { "lt": 11 } }]));
    let set = out["data"]["set"].as_str().unwrap();
    let entry = HandleMap::new(&talk).resolve(&db, set, Prefix::Set).unwrap();
    let Target::Set(set) = entry.target else { panic!() };
    assert_eq!(set.members.len(), 27);
    assert_eq!(set.lineage, ["t65_in=within_months:3"]);

    // F was born on 29 February 1962. In 2027 that birthday is on 1 March.
    let out = fresh(&mut db, "turning_65", json!({ "months_ahead": 4 }));
    let (months, total, _) = cells(&out["data"]["months"]);
    assert_eq!(months[4], (month("2027-03"), lt()));
    assert_eq!(months[2], (month("2027-01"), lt()), "the next smallest hides with it");
    assert_eq!(total, json!(28));
}

#[test]
fn turning_65_selects_the_people_birthdays_ts_lists() {
    let fixture: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ai-fixtures/birthdays.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let mut db = memory();
    let batch = Batch::begin(&mut db, "Born").unwrap();
    for (i, born) in fixture["births"].as_array().unwrap().iter().enumerate() {
        let row = row! { "id" => format!("b{i:03}"), "name" => format!("Synthetic {i}"), "birth_date" => born, "status" => "lead" };
        batch.create("customer", row).unwrap();
    }
    batch.commit(None).unwrap();
    let day = fixture["days"].as_array().unwrap().iter().find(|d| d["today"] == "2026-11-30").unwrap();
    for (months, window) in [(3, 89), (4, 119)] {
        let talk = conversation(&mut db);
        let out = checked(&mut db, &talk, "turning_65", json!({ "months_ahead": months }));
        let set = out["data"]["set"].as_str().unwrap();
        let Target::Set(set) = HandleMap::new(&talk).resolve(&db, set, Prefix::Set).unwrap().target else {
            panic!()
        };
        let ours: BTreeSet<String> = set.members.into_iter().collect();
        let expected = day["turning65"].as_array().unwrap().iter().find(|w| w["days"] == window).unwrap();
        let theirs: BTreeSet<String> =
            expected["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
        assert_eq!(ours, theirs, "{months} months");
        assert!(!theirs.is_empty());
    }
}

#[test]
fn renewal_exposure_says_not_found_until_the_crosswalk() {
    let mut db = book();
    let out = fresh(&mut db, "renewal_exposure", json!({ "plan_year": 2026 }));
    let data = &out["data"];
    let n = |k: &str| data[k]["value"].clone();
    assert_eq!(
        (n("policies"), n("continues"), n("not_found"), n("no_cms_id")),
        (json!(57), json!(30), json!(12), json!(15))
    );
    assert_eq!(data["note"], json!("not_found_in_next_years_cms_data"));
    let (by_plan, total, _) = cells(&data["not_found_by_plan"]);
    assert_eq!(by_plan, [(json!([{ "cms_plan": "H0003-001-000" }]), json!(12))]);
    assert_eq!(total, json!(12));
    assert!(
        data["people"].as_str().unwrap().starts_with("s_")
            && data["policy_set"].as_str().unwrap().starts_with("s_")
    );
    assert_eq!(out["sources"][0]["kind"], json!("cms_landscape"));
    // Without next year's CMS data there is nothing to compare with.
    let out = fresh(&mut db, "renewal_exposure", json!({ "plan_year": 2027 }));
    assert_eq!((&out["status"], &out["data"]), (&json!("unavailable"), &Value::Null));
}

#[test]
fn attention_summary_counts_what_today_shows_and_pairs_the_unlinked_counts() {
    let mut db = book();
    let out = fresh(&mut db, "attention_summary", json!({}));
    let data = &out["data"];
    let bucket = |k: &str| (data[k]["count"]["count"].clone(), data[k]["unlinked"]["count"].clone());
    // 14 overdue, 5 people and 9 for nobody: the total is under k and the 9 would show the 5.
    assert_eq!(bucket("overdue"), (lt(), lt()));
    assert_eq!(bucket("due_today"), (json!(12), json!(0)));
    assert_eq!(bucket("done_today"), (json!(3), json!(3)));
    assert_eq!(bucket("follow_ups_7d"), (json!(12), json!(0)));
    assert_eq!(data["events_14d"]["count"]["count"], json!(2));
    let review: Vec<(Value, Value, Value)> = data["review"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["kind"].clone(), r["reason"].clone(), r["count"]["count"].clone()))
        .collect();
    assert_eq!(
        review,
        [
            (json!("customer"), json!("review"), json!(11)),
            (json!("policy"), json!("no_effective_date"), json!(0)),
            (json!("policy"), json!("review"), json!(0)),
            (json!("plan"), json!("review"), json!(1)),
            (json!("event"), json!("review"), json!(0)),
        ]
    );
    for k in ["overdue", "due_today", "done_today", "follow_ups_7d"] {
        assert!(data[k]["set"].as_str().unwrap().starts_with("s_"));
    }
}

#[test]
fn event_performance_hides_a_venue_used_only_by_meetings_with_10_people() {
    let mut db = book();
    let out =
        fresh(&mut db, "event_performance", json!({ "from": "2026-11", "to": "2026-11", "by": "venue" }));
    let rows = out["data"]["rows"].as_array().unwrap();
    let figure = |row: &Value, k: &str| row[k]["value"].clone();
    let line = |row: &Value| {
        ["events", "registered", "attended", "prospects", "policies"].map(|k| figure(row, k)).to_vec()
    };
    assert_eq!(rows.len(), 4, "the hall, the office, the library and the whole month");
    assert!(rows[0]["key"]["at"]["venue"].as_str().unwrap().starts_with("vn_"));
    // The office, used only by a meeting of 10, sends {"lt": 11} for every figure.
    assert_eq!(line(&rows[1]), vec![lt(); 5]);
    assert_eq!(rows[1]["attended"]["value"], json!({ "lt": 11 }));
    assert_eq!(line(&rows[0]), [lt(), json!(30), json!(30), lt(), lt()]);
    assert_eq!(line(&rows[2]), [json!(1), lt(), lt(), json!(0), json!(0)]);
    assert_eq!(
        (rows[3]["key"].clone(), line(&rows[3])),
        (json!("all"), vec![json!(3), json!(60), json!(60), json!(12), json!(12)])
    );
    assert_eq!(rows[3]["money"]["cost"]["value"], json!(600.0));
    assert_eq!(rows[3]["money"]["expected_commission"]["value"], json!(4800.0));
    assert_eq!(rows[3]["money"]["cost_per_policy"]["value"], json!(50.0));

    // One row per event: the meeting's cells need 11 people too.
    let out = fresh(&mut db, "event_performance", json!({ "from": "2026-11", "to": "2026-11" }));
    let rows = out["data"]["rows"].as_array().unwrap();
    assert!(rows[0]["key"]["at"]["event"].as_str().unwrap().starts_with("e_"));
    assert_eq!(rows[0]["basis"], json!("list"));
    assert_eq!(line(&rows[1]), vec![lt(); 5]);
}

#[test]
fn event_performance_hides_a_weekday_or_an_unknown_venue_that_holds_a_meeting_with_few_people() {
    let mut db = book();
    // A meeting of 3 with no place, on Tuesday 3 November, the week of the hall seminar.
    let batch = Batch::begin(&mut db, "Add").unwrap();
    let row = row! { "name" => "Synthetic call", "kind" => "meeting", "date" => "2026-11-03", "status" => "completed" };
    let meeting = batch.create("event", row).unwrap();
    for i in 0..3 {
        let row = row! { "event_id" => meeting, "name" => format!("Synthetic Guest {i}"), "attended" => 1 };
        batch.create("event_attendee", row).unwrap();
    }
    batch.commit(None).unwrap();
    let line = |row: &Value| {
        ["events", "registered", "attended", "prospects", "policies"]
            .map(|k| row[k]["value"].clone())
            .to_vec()
    };
    let rows_of = |out: &Value| out["data"]["rows"].as_array().unwrap_or_else(|| panic!("{out:#}")).clone();

    // Thursday holds only the office meeting of 10. Tuesday holds a meeting too, but 33 people.
    let out =
        fresh(&mut db, "event_performance", json!({ "from": "2026-11", "to": "2026-11", "by": "weekday" }));
    let rows = rows_of(&out);
    let day = |d: &str| rows.iter().find(|r| r["key"]["at"]["weekday"] == json!(d)).unwrap().clone();
    assert_eq!(line(&day("thu")), vec![lt(); 5], "{out:#}");
    assert_eq!(day("tue")["attended"]["value"], json!(33), "{out:#}");

    // By venue, the meeting with no place is the unknown row.
    let out =
        fresh(&mut db, "event_performance", json!({ "from": "2026-11", "to": "2026-11", "by": "venue" }));
    let rows = rows_of(&out);
    let keyed =
        |k: &str| rows.iter().find(|r| r["key"] == json!(k)).unwrap_or_else(|| panic!("{k}: {out:#}"));
    assert_eq!(line(keyed("unknown")), vec![lt(); 5], "{out:#}");
    assert_eq!(keyed("all")["events"]["value"], json!(4), "{out:#}");
}

#[test]
fn book_areas_lists_states_and_in_the_full_config_counties() {
    let mut db = book();
    let out = fresh(&mut db, "book_areas", json!({}));
    let state = &out["data"]["states"];
    assert_eq!((state[0]["state"].clone(), state[0]["clients"]["value"].clone()), (json!("OH"), json!(57)));
    assert_eq!(out["data"]["counties"], json!([]), "restricted");
    full(&db);
    let out = fresh(&mut db, "book_areas", json!({}));
    let counties: Vec<(Value, Value)> = out["data"]["counties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["county"].clone(), c["clients"]["value"].clone()))
        .collect();
    assert_eq!(
        counties,
        [(json!(BUTLER), json!(12)), (json!(HAMILTON), json!(15)), (json!(WARREN), json!(30))]
    );
}

#[test]
fn the_restricted_config_rejects_county_with_one_code() {
    let mut db = book();
    let off = json!({ "status": "error", "error": "off_in_restricted_config" });
    for (name, args) in [
        ("book_breakdown", json!({ "measure": "customers", "by": ["county"] })),
        (
            "book_breakdown",
            json!({ "measure": "customers", "filter": [{ "dim": "county", "value": WARREN }] }),
        ),
        ("turning_65", json!({ "months_ahead": 2, "by": "county" })),
        (
            "book_trend",
            json!({ "measure": "started", "interval": "month", "from": "2026-01", "to": "2026-02", "by": "county" }),
        ),
    ] {
        assert_eq!(fresh(&mut db, name, args), off, "{name}");
    }
    let state = fresh(&mut db, "book_breakdown", json!({ "measure": "customers", "by": ["state"] }));
    assert_eq!(state["status"], json!("ok"));
    full(&db);
    let county = fresh(&mut db, "book_breakdown", json!({ "measure": "customers", "by": ["county"] }));
    let (cells, _, unknown) = cells(&county["data"]);
    assert_eq!(cells[0], (json!([{ "county": BUTLER }]), json!(12)));
    assert_eq!(unknown, lt(), "E's 3 have no county");
    assert_eq!(county["warnings"][0]["code"], json!("unknown_county"));
}

/// The book with 8 more people who have no county, so 11 can't be placed, and `kentucky` people in Kenton
/// County, Kentucky.
fn book_with_gaps(kentucky: usize) -> Connection {
    let mut db = book();
    let batch = Batch::begin(&mut db, "Book").unwrap();
    people(&batch, &PLAIN, "u", 8, None, Some("1950-03-10"), "prospect");
    people(&batch, &PLAIN, "k", kentucky, Some("21117"), Some("1950-03-10"), "prospect");
    batch.commit(None).unwrap();
    db
}

#[test]
fn the_unknown_county_warning_never_shows_an_unknown_cell_that_secondary_suppression_hid() {
    let by_state = json!({ "measure": "customers", "by": ["state"] });
    // With nothing hidden, the 11 people with no county go out as the unknown cell and the warning.
    let mut db = book_with_gaps(0);
    let out = fresh(&mut db, "book_breakdown", by_state.clone());
    assert_eq!(cells(&out["data"]).2, json!(11));
    assert_eq!(out["warnings"], json!([{ "code": "unknown_county", "count": 11 }]));

    // Kentucky's 5 are hidden, so secondary suppression hides the unknown cell: the total less Ohio would
    // otherwise give them away. A warning of 11 would give them away all the same.
    let mut db = book_with_gaps(5);
    let out = fresh(&mut db, "book_breakdown", by_state);
    let (states, total, unknown) = cells(&out["data"]);
    assert_eq!(states, [(json!([{ "state": "KY" }]), lt()), (json!([{ "state": "OH" }]), json!(85))]);
    assert_eq!((total, unknown), (json!(101), lt()));
    assert_eq!(out["warnings"], json!([{ "code": "unknown_county", "count": lt() }]));

    // The same with policies, where the unknown cell counts policies and the warning people: Kentucky's 5
    // and 14 people with no county hold one supplement each.
    let mut db = book_with_gaps(5);
    let batch = Batch::begin(&mut db, "Book").unwrap();
    people(&batch, &PLAIN, "v", 6, None, Some("1950-03-10"), "client");
    for (group, n) in [("k", 5), ("u", 8), ("v", 6)] {
        let sold = Sold {
            group,
            n,
            plan_type: "Medicare Supplement",
            carrier: "Example Carrier",
            cms_id: None,
            plan_year: 2026,
            status: "active",
            effective: Some("2025-06-01"),
            end: None,
            sale: "2025-05-01",
            commission: 200,
        };
        policies(&batch, &PLAIN, sold);
    }
    batch.commit(None).unwrap();
    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "policies", "by": ["state"] }));
    let (states, _, unknown) = cells(&out["data"]);
    assert_eq!((states[0].1.clone(), unknown), (lt(), lt()));
    assert_eq!(out["warnings"], json!([{ "code": "unknown_county", "count": lt() }]));
}

/// Every phase 0 book tool with arguments that read the whole book.
fn every_call() -> Vec<(&'static str, Value)> {
    vec![
        ("book_overview", json!({})),
        ("book_overview", json!({ "period": { "quarter": { "year": 2026, "q": 4 } } })),
        ("book_breakdown", json!({ "measure": "policies", "by": ["carrier", "state"] })),
        ("book_breakdown", json!({ "measure": "commission", "by": ["cms_plan"] })),
        ("book_breakdown", json!({ "measure": "customers", "by": ["age_band", "zip3"] })),
        ("book_breakdown", json!({ "measure": "policies", "by": ["county"] })),
        (
            "book_trend",
            json!({ "measure": "commission", "interval": "month", "from": "2026-01", "to": "2026-11" }),
        ),
        (
            "book_trend",
            json!({ "measure": "residual", "interval": "quarter", "from": "2026-01", "to": "2026-11", "by": "plan_category" }),
        ),
        ("funnel", json!({ "from": "2026-01", "to": "2026-11" })),
        ("retention", json!({ "from": "2026-01", "to": "2026-11" })),
        ("turning_65", json!({ "months_ahead": 12, "by": "county" })),
        ("renewal_exposure", json!({ "plan_year": 2026 })),
        ("attention_summary", json!({})),
        ("event_performance", json!({ "from": "2026-11", "to": "2026-12", "by": "venue" })),
        ("event_performance", json!({ "from": "2026-11", "to": "2026-12" })),
        ("event_performance", json!({ "from": "2026-11", "to": "2026-12", "by": "event_kind" })),
        ("event_performance", json!({ "from": "2026-11", "to": "2026-12", "by": "weekday" })),
        ("book_areas", json!({})),
        ("enrollment_sales", json!({ "season": "aep", "by": "carrier" })),
        ("enrollment_sales", json!({ "season": "oep", "year": 2026, "by": "plan_category" })),
    ]
}

/// Runs every call, each in a conversation of its own, and gives each result's text.
fn run_all(db: &mut Connection) -> Vec<String> {
    every_call().into_iter().map(|(name, args)| fresh(db, name, args).to_string()).collect()
}

#[test]
fn every_book_tool_is_covered_here() {
    let called: BTreeSet<&str> = every_call().into_iter().map(|(n, _)| n).collect();
    let book: BTreeSet<&str> = super::ALL.iter().map(|t| t.name).collect();
    assert_eq!(called, book);
    assert!(book.iter().all(|name| TOOLS.iter().any(|t| t.name == *name && t.phase == 0)));
}

#[test]
fn no_output_holds_a_person_handle_or_a_vault_value() {
    let mut db = book();
    full(&db);
    let person = Regex::new(r"\b(p|pol|t|a)_[a-z2-7]{6}\b").unwrap();
    for out in run_all(&mut db) {
        assert!(!person.is_match(&out), "{out}");
        for private in
            ["Synthetic", "Example Gold", "Community Hall", "Main Office", "555-01", "a05", "pol-", "PN0"]
        {
            assert!(!out.contains(private), "{private} in {out}");
        }
    }
}

#[test]
fn with_the_commission_switch_off_no_output_has_money() {
    let mut db = book();
    full(&db);
    settings::set(&db, crate::ai::egress::COMMISSION, "0").unwrap();
    for out in run_all(&mut db) {
        for word in ["commission", "residual", "run_rate", "pipeline", "cost", "money"] {
            assert!(!out.contains(word) || out.contains("\"error\":\"commission_off\""), "{word} in {out}");
        }
    }
    let out = fresh(&mut db, "book_breakdown", json!({ "measure": "commission" }));
    assert_eq!(out, json!({ "status": "error", "error": "commission_off" }));
    let out = fresh(&mut db, "book_overview", json!({}));
    assert!(out["data"].get("money").is_none());
}

#[test]
fn changing_only_private_data_leaves_every_output_byte_identical() {
    let mut plain = book_with(&PLAIN);
    let mut changed = book_with(&CHANGED);
    for db in [&plain, &changed] {
        full(db);
    }
    // More private data: an extra catalog plan nothing links to, and notes on records.
    let batch = Batch::begin(&mut changed, "More").unwrap();
    batch
        .create("plan", row! { "id" => "plan-2", "name" => "Extra Catalog Plan", "plan_type_id" => "pt-drug", "carrier" => "Nobody", "description" => CHANGED.note })
        .unwrap();
    batch.commit(None).unwrap();
    let (a, b) = (run_all(&mut plain), run_all(&mut changed));
    assert_eq!(a.len(), every_call().len());
    for ((x, y), (name, _)) in a.iter().zip(&b).zip(every_call()) {
        assert_eq!(x, y, "{name}");
    }
}

#[test]
fn bad_book_input_gets_a_fixed_code_and_nothing_it_sent() {
    let mut db = book();
    let canary = "CANARY_7F3A_BOOK";
    let refused = json!({ "status": "error", "error": "invalid_input" });
    for (name, args) in [
        ("book_breakdown", json!({ "measure": canary })),
        ("book_breakdown", json!({ "measure": "customers", "by": [canary] })),
        (
            "book_breakdown",
            json!({ "measure": "customers", "filter": [{ "dim": "state", "value": canary }] }),
        ),
        ("book_breakdown", json!({ "measure": "customers", "by": ["plan_category"] })),
        ("book_overview", json!({ "period": canary })),
        ("turning_65", json!({ "months_ahead": 13 })),
        ("turning_65", json!({ "months_ahead": 2, "by": canary })),
        ("funnel", json!({ "from": canary, "to": "2026-11" })),
        ("attention_summary", json!({ "note": canary })),
        ("book_areas", json!({ "note": canary })),
        ("event_performance", json!({ "from": "2026-11", "to": "2026-10" })),
        ("renewal_exposure", json!({ "plan_year": canary })),
        ("enrollment_sales", json!({ "season": canary })),
        ("enrollment_sales", json!({ "season": "aep", "by": canary })),
        ("enrollment_sales", json!({ "season": "aep", "note": canary })),
    ] {
        let out = fresh(&mut db, name, args);
        assert_eq!(out, refused, "{name}");
        assert!(!out.to_string().contains(canary));
    }
    let out = fresh(
        &mut db,
        "event_performance",
        json!({ "from": "2026-11", "to": "2026-11", "event": "e_aaaaaa" }),
    );
    assert_eq!(out, json!({ "status": "error", "error": "unknown_handle" }));
    let out = fresh(&mut db, "book_overview", json!({ "period": { "month": "2020-01" } }));
    assert_eq!(out, json!({ "status": "error", "error": "period_out_of_range" }));
}

#[test]
fn a_conversation_with_a_person_rejects_area_and_age_breakdowns() {
    let mut db = book();
    let talk = conversation(&mut db);
    let batch = Batch::begin(&mut db, "Chip").unwrap();
    HandleMap::new(&talk)
        .mint(&batch, crate::ai::handles::Minter::Chip, Prefix::Person, Target::Record("a00".into()))
        .unwrap();
    batch.commit(None).unwrap();
    for (name, args) in [
        ("book_breakdown", json!({ "measure": "customers", "by": ["age_band"] })),
        ("book_breakdown", json!({ "measure": "customers", "by": ["zip3"] })),
        ("turning_65", json!({ "months_ahead": 3 })),
    ] {
        assert_eq!(
            run_on(&mut db, &talk, name, args),
            json!({ "status": "error", "error": "has_person_blocks_filter" }),
            "{name}"
        );
    }
}

#[test]
fn a_conversation_whose_copy_is_gone_is_stale() {
    let mut db = book();
    let talk = conversation(&mut db);
    assert_eq!(checked(&mut db, &talk, "book_areas", json!({}))["status"], json!("ok"));
    crate::ai::agg::keep_copies(&db, NaiveDate::from_ymd_opt(2027, 3, 1).unwrap()).unwrap();
    let out = checked(&mut db, &talk, "book_areas", json!({}));
    assert_eq!((&out["status"], &out["data"]), (&json!("stale"), &Value::Null));
}

#[test]
fn a_breakdown_takes_the_standings_of_the_plan_mix() {
    let mut db = book();
    let scheduled =
        fresh(&mut db, "book_breakdown", json!({ "measure": "policies", "standing": "scheduled" }));
    assert_eq!(scheduled["status"], json!("ok"), "{scheduled}");
    let active = fresh(&mut db, "book_breakdown", json!({ "measure": "policies", "standing": "active" }));
    assert_eq!(active, json!({ "status": "error", "error": "invalid_input" }), "the mix has no Active");
}

// ---- enrollment_sales ----

/// The book above with enrollment-period sales and decoys, hand counted. The copy's day is Monday
/// 2026-11-30, inside AEP 2026 (October 15 to December 7).
///
/// | Group | People | Sold | Starts | Status | AEP 2026 |
/// |---|---|---|---|---|---|
/// | s | 30 | 2026-11-10 | 2027-01-01 | active (scheduled) | sold |
/// | x | 15 | 2026-10-16 | 2027-01-01 | cancelled | sold |
/// | n | 3 | 2026-05-20 | 2026-06-01 | active (in force) | no |
/// | o | 11 | 2026-10-10 | 2027-01-01 | active | no: sold before the window |
/// | v | 11 | 2026-11-12 | 2027-02-01 | active | no: starts in February |
/// | q | 24 | none | 2027-01-01 | active | left out: no sale date |
/// | r | 58 | 2026-12-03 | 2027-01-01 | active | left out: sold after the copy's day |
/// | w | 14 | 2026-02-10 | 2026-03-01 | ended 2026-06-30 | no; OEP 2026 |
///
/// With the book's own groups: C's 12 pending PDPs sold 2026-11-05 have no effective date (left out), D's
/// 12 were sold 2026-10-20 to start 2026-11-01 (not AEP), and A's 30 were sold 2025-11-15 to start
/// 2026-01-01, so AEP 2025 had 30 by November 30. In force on the copy's day: A 30, B 15, D 12 and n 3, 60
/// in all. So "sold this AEP" is 45, never the 60 in force.
pub(in crate::ai) fn book_with_sales() -> Connection {
    let mut db = book();
    let batch = Batch::begin(&mut db, "Sales").unwrap();
    let sold = |group, n, carrier, status, effective, end, sale, commission| Sold {
        group,
        n,
        plan_type: "Medicare Advantage",
        carrier,
        cms_id: None,
        plan_year: 2027,
        status,
        effective,
        end,
        sale,
        commission,
    };
    for (group, n, status) in [
        ("s", 30, "client"),
        ("x", 15, "client"),
        ("n", 3, "client"),
        ("o", 11, "client"),
        ("v", 11, "client"),
        ("q", 24, "client"),
        ("r", 58, "client"),
        ("w", 14, "inactive"),
    ] {
        people(&batch, &PLAIN, group, n, Some(WARREN), Some("1950-03-10"), status);
    }
    let january = Some("2027-01-01");
    policies(&batch, &PLAIN, sold("s", 30, "Example Health", "active", january, None, "2026-11-10", 30_000));
    policies(&batch, &PLAIN, sold("x", 15, "Acme Mutual", "cancelled", january, None, "2026-10-16", 5_000));
    policies(
        &batch,
        &PLAIN,
        Sold {
            plan_type: "Medicare Supplement",
            plan_year: 2026,
            ..sold("n", 3, "Acme Mutual", "active", Some("2026-06-01"), None, "2026-05-20", 20_000)
        },
    );
    policies(&batch, &PLAIN, sold("o", 11, "Example Health", "active", january, None, "2026-10-10", 30_000));
    policies(
        &batch,
        &PLAIN,
        sold("v", 11, "Example Health", "active", Some("2027-02-01"), None, "2026-11-12", 30_000),
    );
    policies(&batch, &PLAIN, sold("r", 58, "Example Health", "active", january, None, "2026-12-03", 30_000));
    policies(
        &batch,
        &PLAIN,
        Sold {
            plan_year: 2026,
            ..sold(
                "w",
                14,
                "Sample Insurance",
                "ended",
                Some("2026-03-01"),
                Some("2026-06-30"),
                "2026-02-10",
                0,
            )
        },
    );
    for i in 0..24 {
        batch
            .create(
                "policy",
                row! {
                    "id" => format!("pol-q{i:02}"), "customer_id" => format!("q{i:02}"), "plan_name" => PLAIN.plan,
                    "plan_type" => "Medicare Advantage", "carrier" => "Example Health", "plan_year" => 2027,
                    "status" => "active", "ever_active" => 1, "effective_date" => "2027-01-01", "commission" => 30_000,
                },
            )
            .unwrap();
    }
    batch.commit(None).unwrap();
    db
}

/// Runs a tool in a conversation and stores its result, as the turn loop does, so `figure_set` can read
/// what the model got.
fn step(db: &mut Connection, talk: &str, name: &str, args: Value) -> Value {
    step_on(db, talk, name, args, NaiveDate::from_ymd_opt(2026, 12, 5).unwrap())
}

/// `step` on another day.
fn step_on(db: &mut Connection, talk: &str, name: &str, args: Value, today: NaiveDate) -> Value {
    let id = uuid::Uuid::new_v4().to_string();
    let batch = Batch::begin(db, "Nura").unwrap();
    let ctx = crate::ai::tools::Ctx::new(&batch, talk, &id, today).unwrap();
    let out = crate::ai::tools::call(&ctx, name, args).unwrap().value().clone();
    drop(ctx);
    let parts = json!({ "seq": 0, "turn": "t", "parts": [{ "part": "result", "id": id, "tool": name, "result": out }] });
    crate::records::assistant::add_message(&batch, talk, crate::records::assistant::Role::Tool, &parts, None)
        .unwrap();
    batch.commit(None).unwrap();
    assert!(valid(&(tool(name).unwrap().output)(), &out), "{name}: {out:#}");
    out
}

#[test]
fn aep_sales_count_policies_sold_in_the_window_that_start_january_1_not_those_in_force() {
    for restricted in [true, false] {
        let mut db = book_with_sales();
        if !restricted {
            full(&db);
        }
        let overview = fresh(&mut db, "book_overview", json!({}));
        assert_eq!(overview["data"]["in_force"]["value"], json!(60));

        let out = fresh(&mut db, "enrollment_sales", json!({ "season": "aep", "by": "carrier" }));
        assert_eq!((&out["status"], &out["as_of"]), (&json!("ok"), &json!({ "month": "2026-11" })), "{out}");
        let data = &out["data"];
        assert_eq!(
            (&data["season"], &data["year"], &data["open"]),
            (&json!("aep"), &json!(2026), &json!(true))
        );
        let (standing, total, unknown) = cells(&data["sold"]);
        assert_eq!(total, json!(45), "s and x, never the 60 in force");
        assert_eq!(unknown, json!(0));
        assert_eq!(
            standing,
            [
                (json!([{ "standing": "pending" }]), json!(0)),
                (json!([{ "standing": "scheduled" }]), json!(30)),
                (json!([{ "standing": "in_force" }]), json!(0)),
                (json!([{ "standing": "cancelled" }]), json!(15)),
                (json!([{ "standing": "ended" }]), json!(0)),
            ]
        );
        let left = |reason: &str| data["left_out"][reason]["value"].clone();
        assert_eq!(
            (left("no_sale_date"), left("no_effective_date"), left("sold_later")),
            (json!(24), json!(12), json!(58))
        );
        assert_eq!(data["prior"]["value"], json!(30), "AEP 2025 up to November 30");
        let (carriers, by_total, _) = cells(&data["by"]);
        assert_eq!(by_total, json!(45));
        assert_eq!(
            carriers,
            [
                (json!([{ "carrier": "other" }]), json!(15)),
                (
                    json!([{ "carrier": { "cms": { "text": "Example Health", "untrusted": true } } }]),
                    json!(30)
                ),
            ]
        );
        assert_eq!(data["money"]["sold_commission"]["value"]["value"], json!(9750.0));
        assert_eq!(data["money"]["pending_commission"]["value"]["value"], json!(0.0));
    }
}

#[test]
fn oep_sales_count_the_window_alone_and_a_closed_aep_counts_its_whole_window() {
    let mut db = book_with_sales();
    let oep = fresh(&mut db, "enrollment_sales", json!({ "season": "oep" }));
    let data = &oep["data"];
    assert_eq!((&data["year"], &data["open"]), (&json!(2026), &json!(false)));
    let (standing, total, _) = cells(&data["sold"]);
    assert_eq!(total, json!(14), "w, sold in February");
    assert_eq!(standing[4], (json!([{ "standing": "ended" }]), json!(14)));
    assert!(data.get("prior").is_none(), "nothing was sold in OEP 2025");

    let aep = fresh(&mut db, "enrollment_sales", json!({ "season": "aep", "year": 2025 }));
    let data = &aep["data"];
    assert_eq!((&data["open"], &data["sold"]["total"]["value"]), (&json!(false), &json!(30)), "{aep}");
    assert_eq!(data["prior"]["value"], json!(11), "I's 11, sold 2024-12-01 to start 2025-01-01");

    for year in [2027, 2020] {
        let out = fresh(&mut db, "enrollment_sales", json!({ "season": "aep", "year": year }));
        assert_eq!(out, json!({ "status": "error", "error": "period_out_of_range" }), "{year}");
    }
}

#[test]
fn the_sales_figure_lists_the_policies_it_counted() {
    let mut db = book_with_sales();
    let talk = conversation(&mut db);
    let out = step(&mut db, &talk, "enrollment_sales", json!({ "season": "aep" }));
    let sold = out["data"]["sold"]["total"]["id"].as_str().unwrap().to_owned();
    let made = step(&mut db, &talk, "figure_set", json!({ "figure": sold, "part": "counted" }));
    assert_eq!(made["data"]["count"], json!(45), "{made}");
    let handle = made["data"]["set"].as_str().unwrap();
    let Target::Set(set) = HandleMap::new(&talk).resolve(&db, handle, Prefix::Set).unwrap().target else {
        panic!()
    };
    let groups: BTreeSet<String> = set.members.iter().map(|m| m[4..5].to_owned()).collect();
    assert_eq!(groups, BTreeSet::from(["s".to_owned(), "x".to_owned()]));

    let later = out["data"]["left_out"]["sold_later"]["id"].as_str().unwrap().to_owned();
    let made = step(&mut db, &talk, "figure_set", json!({ "figure": later, "part": "counted" }));
    assert_eq!(made["data"]["count"], json!(58));
}

#[test]
fn the_aep_is_still_open_on_its_last_day() {
    let mut db = book_with_sales();
    let talk = conversation(&mut db);
    // The copy of the week of Wednesday 2026-12-09 is Monday 2026-12-07, the AEP's last day.
    let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
    let out = step_on(&mut db, &talk, "enrollment_sales", json!({ "season": "aep" }), today);
    let data = &out["data"];
    assert_eq!((&data["year"], &data["open"]), (&json!(2026), &json!(true)), "{out}");
    assert_eq!(data["sold"]["total"]["value"], json!(103), "s, x and r, sold on 2026-12-03");
}

#[test]
fn a_sales_money_figure_lists_the_policies_it_estimated_and_left_out() {
    let mut db = book_with_sales();
    let talk = conversation(&mut db);
    let out = step(&mut db, &talk, "enrollment_sales", json!({ "season": "aep" }));
    let money = &out["data"]["money"]["sold_commission"];
    let value = money["value"]["id"].as_str().unwrap().to_owned();
    let made = step(&mut db, &talk, "figure_set", json!({ "figure": value, "part": "counted" }));
    assert_eq!(made["status"], json!("ok"), "{made}");
    let made = step(&mut db, &talk, "figure_set", json!({ "figure": value, "part": "estimated" }));
    let estimated = &money["estimated"]["value"];
    if estimated.is_number() {
        assert_eq!(&made["data"]["count"], estimated, "{made}");
    }
    for part in ["estimated", "left_out"] {
        let id = money[part]["id"].as_str().unwrap().to_owned();
        let made = step(&mut db, &talk, "figure_set", json!({ "figure": id, "part": "counted" }));
        assert_ne!(made["status"], json!("unavailable"), "{part}: {made}");
        if money[part]["value"].is_number() {
            assert_eq!(made["data"]["count"], money[part]["value"], "{part}: {made}");
        }
    }
    let count = out["data"]["sold"]["total"]["id"].as_str().unwrap().to_owned();
    let made = step(&mut db, &talk, "figure_set", json!({ "figure": count, "part": "estimated" }));
    assert_eq!(made["data"]["count"], json!(0), "the sold count estimates nothing: {made}");
}

#[test]
fn sales_in_a_conversation_with_a_person_still_answer_by_carrier() {
    let mut db = book_with_sales();
    let talk = conversation(&mut db);
    let batch = Batch::begin(&mut db, "Chip").unwrap();
    HandleMap::new(&talk)
        .mint(&batch, crate::ai::handles::Minter::Chip, Prefix::Person, Target::Record("a00".into()))
        .unwrap();
    batch.commit(None).unwrap();
    let out = run_on(&mut db, &talk, "enrollment_sales", json!({ "season": "aep", "by": "carrier" }));
    assert_eq!(out["data"]["sold"]["total"]["value"], json!(45), "{out}");
}
