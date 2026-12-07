//! The weekly digest on synthetic vaults. Every name, date and amount is invented. Most cases run on
//! Wednesday 2026-06-10, so the digest reads the Monday copy of 2026-06-08: no enrollment period is near.

use rusqlite::Connection;
use serde_json::Value;

use super::*;
use crate::{
    records::{self, Batch, cms::fixture},
    row,
    sync::fake_cloud::{FakeCloud, Replica, settle, shared_keys},
    vault::db::memory,
};

const WARREN: &str = "39165";
const HAMILTON: &str = "39061";

fn day(text: &str) -> NaiveDate {
    parse_date(text).unwrap()
}

const JUNE: &str = "2026-06-10";

/// A synthetic vault, written one record at a time.
struct Vault {
    db: Connection,
    next: usize,
}

impl Vault {
    fn new() -> Self {
        Vault { db: memory(), next: 0 }
    }

    fn add(&mut self, table: &str, row: Row) -> String {
        let batch = Batch::begin(&mut self.db, "Add").unwrap();
        let id = batch.create(table, row).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{:04}", self.next)
    }

    /// A customer named "Synthetic Person" and a number.
    fn person(&mut self, county: Option<&str>, born: Option<&str>, status: &str) -> String {
        let id = self.id("c");
        let name = format!("Synthetic Person {id}");
        self.add(
            "customer",
            row! { "id" => id, "name" => name, "county_fips" => county, "birth_date" => born, "status" => status },
        )
    }

    fn policy(&mut self, customer: &str, carrier: &str, end: Option<&str>) -> String {
        self.sold(customer, carrier, None, end)
    }

    fn sold(&mut self, customer: &str, carrier: &str, cms_id: Option<&str>, end: Option<&str>) -> String {
        let id = self.id("p");
        self.add(
            "policy",
            row! {
                "id" => id,
                "customer_id" => customer,
                "plan_name" => "Example Gold",
                "plan_type" => "Medicare Advantage",
                "carrier" => carrier,
                "cms_id" => cms_id,
                "plan_year" => 2026,
                "status" => if end.is_some() { "ended" } else { "active" },
                "ever_active" => 1,
                "effective_date" => "2026-01-01",
                "end_date" => end,
            },
        )
    }
}

/// Builds the digest for the week of `today` and returns its findings.
fn digest(db: &mut Connection, today: &str) -> Vec<Finding> {
    ensure(db, None, day(today)).unwrap();
    let week = week_of(agg::week_cut(day(today)));
    let stored = assistant::digest(db, &week).unwrap().expect("a digest");
    serde_json::from_value(stored.findings).unwrap()
}

fn found(db: &mut Connection, today: &str, detector: Detector) -> Option<Finding> {
    digest(db, today).into_iter().find(|f| f.detector == detector)
}

// ---- 1. Carrier concentration ----

#[test]
fn the_share_rule_fires_above_40_percent_only() {
    assert!(concentrated(401, 1000));
    assert!(!concentrated(400, 1000));
    assert!(!concentrated(2, 5));
    assert!(concentrated(3, 5));
    assert!(!concentrated(0, 0));
    assert_eq!(percent(401, 1000), "40.1%");
    assert_eq!(percent(2, 5), "40%");
}

/// 1000 in-force policies on 100 people, `top` of them with one carrier and the rest split between two.
fn carriers(top: usize) -> Vault {
    let mut v = Vault::new();
    let people: Vec<String> =
        (0..100).map(|_| v.person(Some(WARREN), Some("1950-03-10"), "client")).collect();
    let batch = Batch::begin(&mut v.db, "Book").unwrap();
    for i in 0..1000 {
        let carrier = if i < top {
            "Example Health"
        } else if i % 2 == 0 {
            "Sample Insurance"
        } else {
            "Demo Mutual"
        };
        batch
            .create(
                "policy",
                row! {
                    "customer_id" => people[i % 100], "plan_name" => "Example Gold", "plan_type" => "Medicare Advantage",
                    "carrier" => carrier, "status" => "active", "ever_active" => 1, "effective_date" => "2026-01-01",
                },
            )
            .unwrap();
    }
    batch.commit(None).unwrap();
    v
}

#[test]
fn carrier_concentration_fires_at_40_1_percent_and_not_at_40_0() {
    let mut v = carriers(401);
    let f = found(&mut v.db, JUNE, Detector::CarrierConcentration).expect("401 of 1000 fires");
    assert_eq!(f.text, "Example Health holds 401 of your 1000 in-force policies. That's 40.1%.");
    assert_eq!(f.figures["carrier_policies"], 401);
    assert_eq!(f.actions, [Action::OpenSet]);
    assert_eq!(f.button, "See the 100 people");
    assert_eq!(f.chart.as_ref().unwrap().bars[0], Bar { label: "Example Health".into(), value: 401 });
    let mut v = carriers(400);
    assert_eq!(found(&mut v.db, JUNE, Detector::CarrierConcentration), None, "400 of 1000 is 40.0%");
}

// ---- 2. Renewal exposure ----

fn renewal(premium_next: i64) -> Vault {
    renewal_in(premium_next, WARREN)
}

/// Three clients in Warren County on a plan that next year has `premium_next` and is sold in `county`.
fn renewal_in(premium_next: i64, county: &str) -> Vault {
    let mut v = Vault::new();
    fixture::dataset(&v.db, 2026, "2026-09", false);
    fixture::dataset(&v.db, 2027, "2027-09", false);
    let id = ["H0001", "002", "000"];
    fixture::plan(&v.db, 2026, id, "Example Plan", "Example Health", "advantage", Some(0), "HMO", None);
    fixture::plan(
        &v.db,
        2027,
        id,
        "Example Plan",
        "Example Health",
        "advantage",
        Some(premium_next),
        "HMO",
        None,
    );
    fixture::area(&v.db, 2026, id, WARREN);
    fixture::area(&v.db, 2027, id, county);
    for _ in 0..3 {
        let who = v.person(Some(WARREN), Some("1950-03-10"), "client");
        v.sold(&who, "Example Health", Some("H0001-002-000"), None);
    }
    v
}

#[test]
fn renewal_exposure_fires_when_next_years_premium_rises_and_not_when_it_stays() {
    let mut v = renewal(2500);
    let f = found(&mut v.db, JUNE, Detector::RenewalExposure).expect("a premium rise");
    assert_eq!(f.text, "3 people have a plan that leaves or changes for 2027.");
    assert_eq!(f.figures["premium_up"], 3);
    assert_eq!(f.actions, [Action::OpenSet, Action::ComparePlans, Action::CreateTasks]);
    let mut v = renewal(0);
    assert_eq!(found(&mut v.db, JUNE, Detector::RenewalExposure), None);
}

#[test]
fn a_cms_id_that_matches_no_plan_this_year_is_not_renewal_exposure() {
    let mut v = renewal(0);
    let who = v.person(Some(WARREN), Some("1950-03-10"), "client");
    // A mistyped id: no 2026 plan and no 2027 plan has it.
    v.sold(&who, "Example Health", Some("H0001-099-000"), None);
    assert_eq!(found(&mut v.db, JUNE, Detector::RenewalExposure), None);
}

#[test]
fn renewal_exposure_needs_next_years_data_and_counts_a_plan_that_leaves_the_county() {
    let mut v = Vault::new();
    fixture::dataset(&v.db, 2026, "2026-09", false);
    let id = ["H0001", "002", "000"];
    fixture::plan(&v.db, 2026, id, "Example Plan", "Example Health", "advantage", Some(0), "HMO", None);
    let who = v.person(Some(WARREN), Some("1950-03-10"), "client");
    v.sold(&who, "Example Health", Some("H0001-002-000"), None);
    assert_eq!(found(&mut v.db, JUNE, Detector::RenewalExposure), None, "2027 isn't loaded");
    let mut v = renewal_in(0, HAMILTON);
    let f = found(&mut v.db, JUNE, Detector::RenewalExposure).expect("the plan leaves Warren County");
    assert_eq!(f.figures["leaves"], 3);
}

// ---- 3. Turning 65 ----

#[test]
fn turning_65_fires_for_a_birthday_within_6_months_by_county() {
    let mut v = Vault::new();
    v.person(Some(WARREN), Some("1961-09-20"), "lead");
    v.person(Some(HAMILTON), Some("1961-10-02"), "lead");
    v.person(Some(HAMILTON), Some("1961-11-30"), "prospect");
    v.person(Some(WARREN), Some("1962-01-20"), "lead");
    let f = found(&mut v.db, JUNE, Detector::TurningSixtyFive).expect("three birthdays");
    assert_eq!(f.text, "3 people turn 65 in the next 6 months. The most are in Hamilton County, OH.");
    assert_eq!(f.set.as_ref().unwrap().ids.len(), 3);
    assert_eq!(f.button, "See the 3 people");
    let mut v = Vault::new();
    v.person(Some(WARREN), Some("1950-03-10"), "client");
    v.person(Some(WARREN), Some("1962-01-20"), "lead");
    assert_eq!(found(&mut v.db, JUNE, Detector::TurningSixtyFive), None);
}

// ---- 4. Lapses ----

#[test]
fn lapses_fire_when_last_month_beats_the_3_months_before() {
    let mut v = Vault::new();
    let who = v.person(Some(WARREN), Some("1950-03-10"), "client");
    v.policy(&who, "Example Health", Some("2026-05-04"));
    v.policy(&who, "Example Health", Some("2026-05-20"));
    v.policy(&who, "Example Health", Some("2026-03-10"));
    let f = found(&mut v.db, JUNE, Detector::Lapses).expect("2 against an average of 0.3");
    assert_eq!(f.text, "2 policies lapsed in May 2026. The 3 months before averaged 0.3.");
    assert_eq!(f.set.as_ref().unwrap().kind, Kind::Policy);
    let mut v = Vault::new();
    let who = v.person(Some(WARREN), Some("1950-03-10"), "client");
    for end in ["2026-05-04", "2026-04-04", "2026-03-04", "2026-02-04"] {
        v.policy(&who, "Example Health", Some(end));
    }
    assert_eq!(found(&mut v.db, JUNE, Detector::Lapses), None, "1 against an average of 1");
}

// ---- 5. Follow-up backlog ----

fn activity(v: &mut Vault, customer: &str, date: &str) {
    v.add("activity", row! { "type_id" => "at-call", "date" => date, "customer_id" => customer });
}

#[test]
fn the_backlog_fires_for_overdue_tasks_and_quiet_clients() {
    let mut v = Vault::new();
    let quiet = v.person(Some(WARREN), None, "client");
    activity(&mut v, &quiet, "2025-10-01");
    v.person(Some(WARREN), None, "client");
    v.add("task", row! { "title" => "Call back", "due_date" => "2026-06-01" });
    let f = found(&mut v.db, JUNE, Detector::FollowUpBacklog).expect("a backlog");
    assert_eq!(f.text, "1 task is overdue and 2 clients have had no contact in 180 days.");
    assert_eq!(f.set.as_ref().unwrap().kind, Kind::Customer);
    let mut v = Vault::new();
    let called = v.person(Some(WARREN), None, "client");
    activity(&mut v, &called, "2026-05-01");
    v.person(Some(WARREN), None, "lead");
    v.add("task", row! { "title" => "Call back", "due_date" => "2026-06-20" });
    assert_eq!(found(&mut v.db, JUNE, Detector::FollowUpBacklog), None);
}

// ---- 6. Consent and Scopes of Appointment ----

#[test]
fn consent_fires_for_an_expiring_scope_and_a_client_without_permission() {
    let mut v = Vault::new();
    let soon = v.person(Some(WARREN), None, "lead");
    v.add("appointment_proof", row! { "customer_id" => soon, "date" => "2025-06-20" });
    v.person(Some(WARREN), None, "client");
    let f = found(&mut v.db, JUNE, Detector::ConsentAndScope).expect("both");
    assert_eq!(
        f.text,
        "1 Scope of Appointment expires in the next 30 days. 1 client has no contact permission."
    );
    assert_eq!(f.set.unwrap().ids, [soon]);
    let mut v = Vault::new();
    let fine = v.add(
        "customer",
        row! { "name" => "Synthetic Person", "status" => "client", "permission" => "granted" },
    );
    v.add("appointment_proof", row! { "customer_id" => fine, "date" => "2026-01-01" });
    assert_eq!(found(&mut v.db, JUNE, Detector::ConsentAndScope), None);
}

#[test]
fn a_scope_of_appointment_is_valid_expiring_expired_undated_or_none() {
    let day = day(JUNE);
    let held = |newest: Option<&str>, undated: bool| {
        Some(Proofs { newest: newest.map(|d| parse_date(d).unwrap()), undated })
    };
    let cases = [
        (None, "none"),
        (held(Some("2026-01-01"), false), "valid"),
        (held(Some("2025-06-20"), false), "expiring_30_days"),
        (held(Some("2025-06-10"), false), "expiring_30_days"),
        (held(Some("2025-06-09"), false), "expired"),
        (held(Some("2025-06-09"), true), "date_unknown"),
        (held(None, true), "date_unknown"),
        (held(Some("2026-01-01"), true), "valid"),
    ];
    for (proofs, state) in cases {
        assert_eq!(proof_state(proofs, day), state, "{proofs:?}");
        assert!(crate::ai::egress::Form::ProofState.values().unwrap().contains(&state));
    }
    assert_eq!(crate::ai::egress::Form::ProofState.values().unwrap().len(), 5, "tools.md §6.1 lists five");
}

// ---- 7. Event return ----

fn event(v: &mut Vault, date: &str, cents: i64) -> String {
    v.add("event", row! { "name" => "Community Hall talk", "kind" => "seminar", "date" => date, "cost_marketing" => cents })
}

#[test]
fn event_return_fires_for_events_with_costs_in_the_last_3_months() {
    let mut v = Vault::new();
    let e = event(&mut v, "2026-04-15", 60_000);
    for _ in 0..2 {
        let who = v.person(Some(WARREN), None, "client");
        let p = v.policy(&who, "Example Health", None);
        v.add(
            "event_policy",
            row! { "event_id" => e, "policy_id" => p, "kind" => "direct", "is_primary" => 1 },
        );
    }
    let f = found(&mut v.db, JUNE, Detector::EventReturn).expect("an event with a cost");
    assert_eq!(
        f.text,
        "Events in the last 3 months cost $600 and brought 2 new policies. That's $300 per policy."
    );
    assert_eq!(f.button, "See the 1 event");
    let mut v = Vault::new();
    event(&mut v, "2026-01-10", 60_000);
    event(&mut v, "2026-05-10", 0);
    assert_eq!(found(&mut v.db, JUNE, Detector::EventReturn), None);
}

// ---- 8. Calendar ----

#[test]
fn the_calendar_fires_for_an_initial_enrollment_period_and_is_quiet_in_june() {
    let mut v = Vault::new();
    v.person(Some(WARREN), Some("1961-10-15"), "lead");
    let f = found(&mut v.db, JUNE, Detector::Calendar).expect("an IEP from July 1");
    assert_eq!(f.text, "1 person starts their Initial Enrollment Period in the next 30 days.");
    assert_eq!(f.actions, [Action::OpenSet, Action::OpenCalendar, Action::CreateTasks]);
    let mut v = Vault::new();
    v.person(Some(WARREN), Some("1950-03-10"), "client");
    assert_eq!(found(&mut v.db, JUNE, Detector::Calendar), None);
}

#[test]
fn the_calendar_warns_before_aep_and_drops_outreach_in_the_ma_oep() {
    let mut v = Vault::new();
    let f = found(&mut v.db, "2026-09-30", Detector::Calendar).expect("AEP is near");
    assert_eq!(f.text, "AEP starts on October 15, in 17 days.");
    assert_eq!(f.actions, [Action::OpenCalendar]);
    let mut v = Vault::new();
    // 1962-07-15: eligible July 2027, so the IEP starts on April 1, within 30 days of 2027-03-08.
    v.person(Some(WARREN), Some("1962-07-15"), "lead");
    let f = found(&mut v.db, "2027-03-10", Detector::Calendar).expect("the MA OEP");
    assert!(
        f.text.starts_with("The Medicare Advantage Open Enrollment Period runs until March 31."),
        "{}",
        f.text
    );
    assert_eq!(f.actions, [Action::OpenSet, Action::OpenCalendar], "no tasks from January to March");
}

#[test]
fn renewal_exposure_has_no_outreach_action_from_january_to_march() {
    let mut v = Vault::new();
    fixture::dataset(&v.db, 2027, "2027-09", false);
    fixture::dataset(&v.db, 2028, "2028-09", false);
    let id = ["H0001", "002", "000"];
    fixture::plan(&v.db, 2027, id, "Example Plan", "Example Health", "advantage", Some(0), "HMO", None);
    let who = v.person(Some(WARREN), Some("1950-03-10"), "client");
    v.add(
        "policy",
        row! {
            "customer_id" => who, "plan_name" => "Example Gold", "plan_type" => "Medicare Advantage",
            "carrier" => "Example Health", "cms_id" => "H0001-002-000", "plan_year" => 2027, "status" => "active",
            "ever_active" => 1, "effective_date" => "2027-01-01",
        },
    );
    let f = found(&mut v.db, "2027-02-03", Detector::RenewalExposure).expect("the plan is gone in 2028");
    assert_eq!(f.actions, [Action::OpenSet]);
    assert_eq!(f.figures["leaves"], 1);
}

// ---- 9. New plans rated 4.5 stars or more ----

fn new_plan(stars: i64, old_year_too: bool) -> Vault {
    let mut v = Vault::new();
    v.person(Some(WARREN), Some("1950-03-10"), "client");
    fixture::dataset(&v.db, 2026, "2026-09", false);
    fixture::dataset(&v.db, 2027, "2027-09", false);
    let id = ["H0009", "001", "000"];
    if old_year_too {
        fixture::plan(&v.db, 2026, id, "Example Star", "Example Health", "advantage", Some(0), "HMO", None);
        fixture::area(&v.db, 2026, id, WARREN);
    }
    fixture::plan(&v.db, 2027, id, "Example Star", "Example Health", "advantage", Some(0), "HMO", None);
    fixture::area(&v.db, 2027, id, WARREN);
    fixture::figure(&v.db, 2027, id, "stars_overall", "stars", Some(stars), None);
    v
}

#[test]
fn a_new_plan_rated_4_5_stars_in_a_book_county_fires_and_others_do_not() {
    let mut v = new_plan(45, false);
    let f = found(&mut v.db, JUNE, Detector::NewTopRatedPlans).expect("a new 4.5 star plan");
    assert_eq!(f.text, "1 plan rated 4.5 stars or more is new in your counties for 2027.");
    assert_eq!(f.actions, [Action::ComparePlans]);
    assert_eq!(f.button, "Compare plans in Warren County, OH");
    assert_eq!(f.link.as_deref(), Some("/plans/compare?county=39165&year=2027"));
    let mut v = new_plan(40, false);
    assert_eq!(found(&mut v.db, JUNE, Detector::NewTopRatedPlans), None, "4 stars");
    let mut v = new_plan(50, true);
    assert_eq!(found(&mut v.db, JUNE, Detector::NewTopRatedPlans), None, "sold there last year");
}

// ---- The whole digest ----

/// A book where every detector before ticket 17 has something to say.
fn everything() -> Vault {
    let mut v = renewal(2500);
    for born in ["1961-09-20", "1961-10-15", "1961-11-02"] {
        let who = v.person(Some(HAMILTON), Some(born), "client");
        v.policy(&who, "Example Health", Some("2026-05-10"));
        v.add("appointment_proof", row! { "customer_id" => who, "date" => "2025-06-25" });
    }
    v.add("task", row! { "title" => "Call back", "due_date" => "2026-06-01" });
    let e = event(&mut v, "2026-04-15", 60_000);
    let who = v.person(Some(WARREN), None, "client");
    let p = v.policy(&who, "Example Health", None);
    v.add("event_policy", row! { "event_id" => e, "policy_id" => p, "kind" => "direct", "is_primary" => 1 });
    v
}

#[test]
fn detectors_10_and_11_report_nothing_before_the_market_feeds() {
    let mut v = everything();
    let all = digest(&mut v.db, JUNE);
    assert!(all.len() >= 8, "{all:?}");
    assert!(all.iter().all(|f| !matches!(f.detector, Detector::MarketShifts | Detector::FederalRules)));
}

#[test]
fn detectors_10_and_11_fire_on_the_market_fixtures() {
    use crate::ai::news::tests::{filled, switch_on};
    let book = || {
        let mut v = Vault::new();
        for _ in 0..3 {
            let person = v.person(Some(WARREN), Some("1958-02-01"), "client");
            v.policy(&person, "Example Health", None);
        }
        v
    };
    let dir = tempfile::tempdir().unwrap();
    let cache = filled(dir.path());
    // A year-old month where Warren County's penetration was 4 points lower.
    let then = records::market::Penetration {
        state: "OH".into(),
        county_fips: WARREN.into(),
        county_name: "Warren".into(),
        eligibles: Some(47_000),
        enrolled: Some(21_620),
        penetration: Some(46.0),
    };
    cache.put_penetration("2025-12", &[then]).unwrap();
    // The week of Monday 2026-11-30: the newsroom item tagged Ohio and the untagged final rule are new.
    let today = day("2026-12-02");
    let week = week_of(agg::week_cut(today));
    let findings = |v: &mut Vault| -> Vec<Finding> {
        assert!(ensure(&mut v.db, Some(dir.path()), today).unwrap());
        serde_json::from_value(assistant::digest(&v.db, &week).unwrap().unwrap().findings).unwrap()
    };
    // With Market news off on this device, the cache isn't read.
    let mut off = book();
    assert!(
        findings(&mut off)
            .iter()
            .all(|f| !matches!(f.detector, Detector::MarketShifts | Detector::FederalRules))
    );
    let mut on = book();
    switch_on(&on.db);
    let all = findings(&mut on);
    let shifts = all.iter().find(|f| f.detector == Detector::MarketShifts).expect("detector 10");
    assert_eq!(shifts.text, "MA penetration moved 2 points or more in 1 of your counties since 2025-12.");
    let chart = shifts.chart.as_ref().unwrap();
    assert_eq!((chart.bars[0].label.as_str(), chart.bars[0].value), ("Warren County, OH", 4));
    let rules = all.iter().find(|f| f.detector == Detector::FederalRules).expect("detector 11");
    assert_eq!(rules.text, "2 new items from CMS and the Federal Register touch your states this week.");
    assert!(!serde_json::to_string(&all).unwrap().contains("Synthetic Person"));
}

#[test]
fn findings_rank_by_their_fixed_score_and_name_no_customer() {
    let mut v = everything();
    let all = digest(&mut v.db, JUNE);
    let scores: Vec<u32> = all.iter().map(|f| f.score).collect();
    let mut ranked = scores.clone();
    ranked.sort_by(|a, b| b.cmp(a));
    assert_eq!(scores, ranked);
    assert_eq!(all[0].detector, Detector::ConsentAndScope);
    for f in &all {
        let shown = serde_json::to_string(&(&f.text, &f.button, &f.chart)).unwrap();
        assert!(!shown.contains("Synthetic Person"), "{shown}");
        assert!(!f.actions.is_empty(), "{}", f.id);
        assert_eq!(f.id, id_of(f.detector));
    }
}

#[test]
fn every_count_goes_through_the_release_policy_with_the_digests_ledger() {
    let mut v = everything();
    let all = digest(&mut v.db, JUNE);
    let turning = all.iter().find(|f| f.detector == Detector::TurningSixtyFive).unwrap();
    // Three people turn 65, so the narration may only see "fewer than 11".
    assert_eq!(turning.released[0]["data"]["total"], json!({ "lt": 11 }));
    let week = week_of(agg::week_cut(day(JUNE)));
    assert!(!assistant::released(&v.db, Which::Digest(&week)).unwrap().is_empty());
    let text = serde_json::to_string(&all.iter().map(|f| &f.released).collect::<Vec<_>>()).unwrap();
    assert!(!text.contains("Synthetic") && !text.contains("c0"), "{text}");
}

#[test]
fn with_ai_off_and_no_network_an_unlock_writes_one_digest_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = crate::vault::Vault::new(dir.path().to_owned()).unwrap();
    vault.create("orchard teacup sunday").unwrap();
    vault.lock();
    vault.unlock_passphrase("orchard teacup sunday").unwrap();
    let rows = |vault: &crate::vault::Vault| -> i64 {
        let db = vault.require_open().unwrap();
        assert!(!crate::ai::enabled(db).unwrap());
        assistant::digests(db, 100).unwrap().len() as i64
    };
    assert_eq!(rows(&vault), 1);
    let week = week_of(agg::week_cut(records::today()));
    assert!(assistant::has_digest(vault.require_open().unwrap(), &week).unwrap());
    vault.lock();
    vault.unlock_passphrase("orchard teacup sunday").unwrap();
    assert_eq!(rows(&vault), 1, "a second unlock in the week writes nothing");
}

#[test]
fn with_insights_off_nothing_is_built_and_the_page_hides_the_week() {
    let mut v = everything();
    set_on(&v.db, false).unwrap();
    assert!(!ensure(&mut v.db, None, day(JUNE)).unwrap());
    let page = get(&mut v.db, None, day(JUNE)).unwrap();
    assert!(!page.on && page.current.is_none());
    set_on(&v.db, true).unwrap();
    let page = get(&mut v.db, None, day(JUNE)).unwrap();
    assert!(page.on);
    assert!(!page.current.unwrap().findings.is_empty());
    let setting = crate::sync::classes::table("setting").unwrap();
    assert!(setting.syncs_key(SWITCH), "the switch holds for every device");
}

#[test]
fn an_empty_book_gets_a_digest_with_no_findings() {
    let mut v = Vault::new();
    let page = get(&mut v.db, None, day(JUNE)).unwrap();
    assert!(page.on);
    assert_eq!(page.current.unwrap().findings, Vec::<Finding>::new());
}

#[test]
fn a_findings_list_opens_with_names_on_the_device() {
    let mut v = Vault::new();
    let a = v.person(Some(WARREN), Some("1961-09-20"), "lead");
    v.person(Some(WARREN), Some("1950-03-10"), "lead");
    let week = week_of(agg::week_cut(day(JUNE)));
    digest(&mut v.db, JUNE);
    let (kind, list) = members(&v.db, &week, "turning_sixty_five").unwrap();
    assert_eq!(kind, Kind::Customer);
    assert_eq!(list, [Member { id: a.clone(), label: format!("Synthetic Person {a}") }]);
    assert!(members(&v.db, &week, "market_shifts").is_err());
    assert_eq!(members(&v.db, "2020-W01", "turning_sixty_five").unwrap_err(), AppError::NotFound);
}

// ---- Two devices ----

fn pair() -> (Replica, Replica) {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    a.meet(&[&b]);
    b.meet(&[&a]);
    (a, b)
}

/// The digest row's synced fields, without the clocks of when each device wrote it.
fn stored(db: &Connection, week: &str) -> Value {
    let row = records::image(db, "ai_digest", &assistant::digest_id(week)).unwrap();
    json!([row["id"], row["week"], row["findings"], row["narration"], row["narrated_by"], row["deleted_at"]])
}

fn add_person(db: &mut Connection, id: &str, born: &str) {
    let batch = Batch::begin(db, "Add").unwrap();
    batch
        .create(
            "customer",
            row! { "id" => id, "name" => format!("Synthetic Person {id}"), "county_fips" => WARREN, "birth_date" => born },
        )
        .unwrap();
    batch.commit(None).unwrap();
}

#[test]
fn two_devices_with_the_same_data_build_the_same_row_and_the_later_build_wins_after_sync() {
    let (mut a, mut b) = pair();
    add_person(&mut a.db, "c1", "1961-09-20");
    add_person(&mut a.db, "c2", "1961-10-02");
    settle(&mut [&mut a, &mut b]);
    let week = week_of(agg::week_cut(day(JUNE)));
    assert!(ensure(&mut a.db, None, day(JUNE)).unwrap());
    assert!(ensure(&mut b.db, None, day(JUNE)).unwrap());
    assert_eq!(stored(&a.db, &week), stored(&b.db, &week), "byte-identical before sync");
    settle(&mut [&mut a, &mut b]);
    assert_eq!(stored(&a.db, &week), stored(&b.db, &week));

    // A week later the phone builds before it hears of a new person on the Mac.
    let next = "2026-06-17";
    let week = week_of(agg::week_cut(day(next)));
    add_person(&mut a.db, "c3", "1961-11-05");
    assert!(ensure(&mut a.db, None, day(next)).unwrap());
    assert!(ensure(&mut b.db, None, day(next)).unwrap());
    let (on_a, on_b) = (stored(&a.db, &week), stored(&b.db, &week));
    assert_ne!(on_a, on_b);
    settle(&mut [&mut a, &mut b]);
    assert_eq!(stored(&a.db, &week), stored(&b.db, &week));
    assert_eq!(stored(&a.db, &week), on_b, "the later build wins field by field");
    assert_eq!(assistant::digests(&a.db, 100).unwrap().len(), 2);
}
