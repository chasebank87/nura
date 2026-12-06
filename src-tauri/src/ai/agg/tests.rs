//! The release policy, alone and on synthetic vaults, one or two devices. Synthetic records only.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::{
    ai::wire::{Band, DocCat, Envelope, Fips, Snp, Status, Usps, YearMonth},
    records::{self, Row, assistant::Ledger as Which},
    row,
    sync::fake_cloud::{FakeCloud, Replica, settle, shared_keys},
    vault::db::memory,
};

fn day(text: &str) -> NaiveDate {
    records::parse_date(text).unwrap()
}

fn county() -> Fips {
    Fips::parse("39049").unwrap()
}

fn ask(tool: &str, measure: &str) -> Ask {
    Ask {
        tool: tool.into(),
        measure: measure.into(),
        path: String::new(),
        scope: "book".into(),
        part: "value".into(),
        unit: Unit::People,
        snapshot: "w2026-11-30.d2026-12-05".into(),
        by: vec![],
        filters: vec![],
        terms: vec![],
        when: When::Period(Period::Ytd),
        link: Link::Person,
        base: 600,
        withheld: false,
        person_scoped: false,
        has_person: false,
    }
}

/// A parent that never trips the complement rule.
fn far(_: &[String]) -> u64 {
    1_000
}

fn to_json(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

fn counted(
    ledger: &mut Ledger,
    ask: &Ask,
    value: u64,
    people: u64,
    parent: impl Fn(&[String]) -> u64,
) -> Value {
    to_json(&count(ledger, ask, Exact::new(vec![], value, people), parent).unwrap().0)
}

fn status(s: Status) -> Dim {
    Dim::Status(s)
}

fn cat(c: Cat) -> Dim {
    Dim::PlanCategory(c)
}

/// A parent made from the exact cells: the people in every cell whose predicates hold all of `of`.
fn margins(cells: &[Exact<u64>]) -> impl Fn(&[String]) -> u64 + '_ {
    move |of: &[String]| {
        cells
            .iter()
            .filter(|c| {
                let at: Vec<String> = c.at.iter().map(predicate).collect();
                of.iter().all(|p| at.contains(p))
            })
            .map(|c| c.people)
            .sum()
    }
}

fn people(at: Vec<Dim>, n: u64) -> Exact<u64> {
    Exact::new(at, n, n)
}

#[test]
fn k_keeps_0_and_11_and_hides_1_and_10() {
    let a = ask("find", "customers");
    for (n, out) in [(0, json!(0)), (1, json!({"lt": 11})), (10, json!({"lt": 11})), (11, json!(11))] {
        assert_eq!(counted(&mut Ledger::default(), &a, n, n, far), out, "{n}");
    }
}

#[test]
fn eleven_policies_held_by_three_people_are_hidden() {
    let a = Ask { unit: Unit::Policies, ..ask("find", "policies") };
    assert_eq!(counted(&mut Ledger::default(), &a, 11, 3, far), json!({"lt": 11}));
    assert_eq!(counted(&mut Ledger::default(), &a, 30, 11, far), json!(30));
}

#[test]
fn a_county_total_of_12_hides_a_filtered_count_of_11() {
    let a = Ask { filters: vec![Dim::County(county()), status(Status::Client)], ..ask("find", "customers") };
    let parent = |of: &[String]| if of == ["county=39049"] { 12 } else { 400 };
    assert_eq!(counted(&mut Ledger::default(), &a, 11, 11, parent), json!({"lt": 11}));
    let roomy = |of: &[String]| if of == ["county=39049"] { 22 } else { 400 };
    assert_eq!(counted(&mut Ledger::default(), &a, 11, 11, roomy), json!(11));
    // A breakdown with no `by` is the total alone, under the same rule.
    let total = Data { cells: vec![], unknown: None, total: people(vec![], 11) };
    let release = release(&mut Ledger::default(), &a, &total, parent).unwrap();
    assert_eq!(to_json(&release.data), json!({"cells": [], "total": {"lt": 11}, "unknown": null}));
}

#[test]
fn one_hidden_cell_in_a_row_hides_the_next_smallest() {
    let a = Ask { by: vec![Axis::Status], ..ask("book_breakdown", "customers") };
    let cells = vec![
        people(vec![status(Status::Lead)], 30),
        people(vec![status(Status::Prospect)], 5),
        people(vec![status(Status::Client)], 20),
        people(vec![status(Status::Inactive)], 40),
    ];
    let data = Data { cells: cells.clone(), unknown: Some(people(vec![], 0)), total: people(vec![], 95) };
    let released = release(&mut Ledger::default(), &a, &data, margins(&cells)).unwrap();
    let values: Vec<Value> = released.data.cells.iter().map(|g| to_json(&g.value)).collect();
    assert_eq!(values, [json!(30), json!({"lt": 11}), json!({"lt": 11}), json!(40)]);
    assert_eq!(to_json(&released.data.unknown), json!(0), "zero stays zero");
    assert_eq!(to_json(&released.data.total), json!(95));
}

#[test]
fn one_hidden_cell_with_only_zeros_beside_it_hides_the_total() {
    // The ledger hides the lead cell; every other cell is zero, so the total would equal it.
    let mut ledger = Ledger::default();
    let leads = Ask { filters: vec![status(Status::Lead), cat(Cat::Ma)], ..ask("find", "customers") };
    assert_eq!(counted(&mut ledger, &leads, 20, 20, far), json!(20));
    let a = Ask { by: vec![Axis::Status], filters: vec![cat(Cat::Ma)], ..ask("book_breakdown", "customers") };
    let cells = vec![people(vec![status(Status::Lead)], 25), people(vec![status(Status::Client)], 0)];
    let data = Data { cells, unknown: Some(people(vec![], 0)), total: people(vec![], 25) };
    let released = release(&mut ledger, &a, &data, far).unwrap();
    let values: Vec<Value> = released.data.cells.iter().map(|g| to_json(&g.value)).collect();
    assert_eq!(values, [json!({"lt": 11}), json!(0)]);
    assert_eq!(to_json(&released.data.total), json!({"lt": 11}));
}

#[test]
fn one_hidden_cell_in_a_row_or_a_column_of_a_grid_hides_another() {
    use Cat::*;
    use Status::*;
    let a = Ask { by: vec![Axis::Status, Axis::PlanCategory], ..ask("book_breakdown", "customers") };
    let grid = [
        (Lead, Ma, 30),
        (Lead, Pdp, 25),
        (Lead, Supplement, 20),
        (Prospect, Ma, 4),
        (Prospect, Pdp, 30),
        (Prospect, Supplement, 35),
        (Client, Ma, 22),
        (Client, Pdp, 40),
        (Client, Supplement, 28),
    ];
    let cells: Vec<Exact<u64>> = grid.iter().map(|(s, c, n)| people(vec![status(*s), cat(*c)], *n)).collect();
    let data = Data { cells: cells.clone(), unknown: None, total: people(vec![], 234) };
    let released = release(&mut Ledger::default(), &a, &data, margins(&cells)).unwrap();
    let hidden: BTreeSet<(String, String)> = released
        .data
        .cells
        .iter()
        .filter(|g| g.value.value().is_none())
        .map(|g| (predicate(&g.at[0]), predicate(&g.at[1])))
        .collect();
    let has = |s: Status, c: Cat| hidden.contains(&(predicate(&status(s)), predicate(&cat(c))));
    assert!(has(Prospect, Ma), "k");
    assert!(has(Prospect, Pdp), "the row's next-smallest");
    assert!(has(Client, Ma), "the column's next-smallest");
    for side in 0..2 {
        let mut per: BTreeMap<String, usize> = BTreeMap::new();
        for g in &released.data.cells {
            *per.entry(predicate(&g.at[side])).or_default() += usize::from(g.value.value().is_none());
        }
        assert!(per.values().all(|n| *n != 1), "no line has one hidden cell: {per:?}");
    }
}

#[test]
fn money_and_rates_with_hidden_parts_are_hidden() {
    let a = Ask { by: vec![Axis::Status], unit: Unit::Dollars, ..ask("book_breakdown", "commission") };
    let cells = vec![
        Exact::new(vec![status(Status::Lead)], 3_000.0, 30),
        Exact::new(vec![status(Status::Prospect)], 500.0, 5),
        Exact::new(vec![status(Status::Client)], 2_000.0, 20),
        Exact::new(vec![status(Status::Inactive)], 4_000.0, 40),
    ];
    let counts: Vec<Exact<u64>> = cells.iter().map(|c| people(c.at.clone(), c.people)).collect();
    let data = Data { cells, unknown: None, total: Exact::new(vec![], 9_500.0, 95) };
    let released = release(&mut Ledger::default(), &a, &data, margins(&counts)).unwrap();
    let values: Vec<Value> = released.data.cells.iter().map(|g| to_json(&g.value)).collect();
    assert_eq!(values, [json!(3000.0), json!({"lt": 11}), json!({"lt": 11}), json!(4000.0)]);

    let r = Ask { unit: Unit::Rate, ..ask("retention", "retention_rate") };
    let rate = |value, numerator, denominator| {
        let exact = Exact::rate(vec![], value, numerator, denominator);
        let data = Data { cells: vec![], unknown: None, total: exact };
        to_json(&release(&mut Ledger::default(), &r, &data, far).unwrap().data.total)
    };
    assert_eq!(rate(0.13, 4, 30), json!({"lt": 11}), "a small numerator");
    assert_eq!(rate(2.2, 20, 9), json!({"lt": 11}), "a small denominator");
    assert_eq!(rate(0.5, 15, 30), json!(0.5));
    assert_eq!(rate(0.0, 0, 30), json!(0.0), "0, or 11 or more, on each side");
    assert_eq!(rate(0.0, 0, 0), json!(0.0));
}

#[test]
fn unknown_and_total_come_back_as_cells() {
    let a = Ask { by: vec![Axis::County], ..ask("book_breakdown", "customers") };
    let cells = vec![
        people(vec![Dim::County(county())], 40),
        people(vec![Dim::County(Fips::parse("39061").unwrap())], 30),
    ];
    let data = Data { cells: cells.clone(), unknown: Some(people(vec![], 12)), total: people(vec![], 82) };
    let released = release(&mut Ledger::default(), &a, &data, far).unwrap();
    assert_eq!(
        to_json(&released.data),
        json!({
            "cells": [{"at": [{"county": "39049"}], "value": 40}, {"at": [{"county": "39061"}], "value": 30}],
            "total": 82,
            "unknown": 12
        })
    );
    let few = Data { unknown: Some(people(vec![], 3)), ..data };
    let released = release(&mut Ledger::default(), &a, &few, far).unwrap();
    assert_eq!(to_json(&released.data.unknown), json!({"lt": 11}));
    let warning = warn(|count| Warning::MissingBirthDate { count }, 3, 600);
    assert_eq!(to_json(&warning), json!({"code": "missing_birth_date", "count": {"lt": 11}}));
    assert_eq!(to_json(&warn(|count| Warning::UnknownCounty { count }, 12, 600))["count"], json!(12));
}

#[test]
fn a_day_level_period_is_rejected_and_a_day_window_on_people_is_withheld() {
    for text in [json!("2026-11-14"), json!({"month": "2026-11-14"}), json!("today")] {
        assert!(serde_json::from_value::<Period>(text.clone()).is_err(), "{text}");
    }
    let month = |y, m| Period::Month(YearMonth::new(y, m).unwrap());
    let today = day("2026-12-05");
    assert_eq!(check_period(month(2023, 12), today), Ok(()));
    assert_eq!(check_period(month(2023, 11), today), Err(Rejected::PeriodOutOfRange));
    assert_eq!(check_period(month(2027, 12), today), Ok(()));
    assert_eq!(check_period(month(2028, 1), today), Err(Rejected::PeriodOutOfRange));
    assert_eq!(check_period(Period::PlanYear(crate::ai::wire::Year::new(2027).unwrap()), today), Ok(()));
    let window = When::Window(serde_json::from_value(json!("last_7_days")).unwrap());
    let person = Ask { when: window, ..ask("find", "customers") };
    assert_eq!(counted(&mut Ledger::default(), &person, 40, 40, far), json!("withheld"));
    let unlinked = Ask { link: Link::Unlinked, unit: Unit::Tasks, ..person };
    assert_eq!(counted(&mut Ledger::default(), &unlinked, 40, 0, far), json!(40));
}

#[test]
fn a_third_dimension_or_filter_gets_the_fixed_code() {
    let by =
        Ask { by: vec![Axis::Status, Axis::State, Axis::PlanCategory], ..ask("book_breakdown", "customers") };
    let data = Data { cells: vec![], unknown: None, total: people(vec![], 40) };
    let refused = release(&mut Ledger::default(), &by, &data, far).unwrap_err();
    assert_eq!(to_json(&refused), json!({"code": "too_many_dims"}));
    let filters = vec![status(Status::Lead), cat(Cat::Ma), Dim::State(Usps::parse("OH").unwrap())];
    let three = Ask { filters, ..ask("book_breakdown", "customers") };
    assert_eq!(
        to_json(&release(&mut Ledger::default(), &three, &data, far).unwrap_err()),
        json!({"code": "too_many_filters"})
    );
    // A set's lineage counts too: 3 or 4 predicates are withheld, 5 are refused.
    let lineage = |n: usize| Ask {
        filters: vec![status(Status::Lead)],
        terms: (0..n).map(|i| format!("lineage={i}")).collect(),
        ..ask("find", "customers")
    };
    assert_eq!(counted(&mut Ledger::default(), &lineage(1), 40, 40, far), json!(40));
    assert_eq!(counted(&mut Ledger::default(), &lineage(2), 40, 40, far), json!("withheld"));
    assert_eq!(counted(&mut Ledger::default(), &lineage(3), 40, 40, far), json!("withheld"));
    let five = count(&mut Ledger::default(), &lineage(4), Exact::new(vec![], 40, 40), far);
    assert_eq!(five.unwrap_err(), Rejected::TooManyFilters);
}

#[test]
fn a_zip3_of_20000_people_goes_as_000_and_one_of_20001_keeps_its_digits() {
    let table: BTreeMap<&str, u64> = [("452", 20_001), ("453", 20_000)].into_iter().collect();
    let text = |z: Option<Zip3>| z.map(|z| z.to_string());
    assert_eq!(text(zip3_in(&table, "45202")), Some("452".into()));
    assert_eq!(text(zip3_in(&table, "45301")), Some("000".into()));
    assert_eq!(text(zip3_in(&table, "45401")), Some("000".into()), "not in the table");
    assert_eq!(text(zip3_in(&table, "45202-1234")), Some("452".into()));
    assert_eq!(zip3_in(&table, "4520"), None);
    assert_eq!(zip3_in(&table, "4a202"), None);
    // The bundled table: the areas it sends as 000 are the ones its header lists.
    let small: Vec<&str> = ZIP3_PEOPLE.iter().filter(|(_, n)| **n <= ZIP3_SMALL).map(|(z, _)| *z).collect();
    let header = include_str!("../zip3.txt").lines().find(|l| l.starts_with("# 036")).unwrap();
    assert_eq!(small, header[2..].split(' ').collect::<Vec<_>>());
    assert_eq!(text(zip3("03601")), Some("000".into()));
    assert_eq!(text(zip3("45202")), Some("452".into()));
    assert!(ZIP3_PEOPLE.len() > 800, "{}", ZIP3_PEOPLE.len());
}

#[test]
fn ages_fall_in_fixed_bands_and_90_is_90_plus() {
    let on = day("2026-12-05");
    assert_eq!(age_band(day("1936-12-05"), on), Band::From90);
    assert_eq!(age_band(day("1936-12-06"), on), Band::From85To89);
    assert_eq!(age_band(day("1961-12-05"), on), Band::From65To69);
    assert_eq!(age_band(day("1961-12-06"), on), Band::Under65);
    assert_eq!(month_of(on), YearMonth::new(2026, 12));
    assert_eq!(quarter_of(on), Quarter::new(2026, 4));
    assert_eq!(quarter_of(day("2026-04-01")), Quarter::new(2026, 2));
}

#[test]
fn snp_with_age_band_is_rejected() {
    assert_eq!(check_shape(&[Axis::SnpType, Axis::AgeBand], &[], false), Err(Rejected::SnpWithAgeBand));
    assert_eq!(
        check_shape(&[Axis::AgeBand], &[Dim::SnpType(Snp::Dual)], false),
        Err(Rejected::SnpWithAgeBand)
    );
    assert_eq!(check_shape(&[Axis::SnpType], &[], false), Ok(()));
    let ltc = [Dim::Interest(Cat::Ltc)];
    assert_eq!(check_shape(&[Axis::County], &ltc, false), Err(Rejected::LtcWithAgeOrCounty));
    assert_eq!(check_shape(&[Axis::Interest, Axis::AgeBand], &[], false), Err(Rejected::LtcWithAgeOrCounty));
    assert_eq!(check_shape(&[Axis::State], &ltc, false), Ok(()));
}

#[test]
fn a_person_conversation_rejects_filters_that_could_point_at_them() {
    let blocked = Err(Rejected::HasPersonBlocksFilter);
    for axis in [Axis::County, Axis::Zip3, Axis::AgeBand, Axis::SnpType, Axis::Interest, Axis::DocCategory] {
        assert_eq!(check_shape(&[axis], &[], true), blocked, "{axis:?}");
        assert_eq!(check_shape(&[axis], &[], false), Ok(()), "{axis:?}");
    }
    let filters = [
        Dim::County(county()),
        Dim::Zip3(Zip3::parse("452").unwrap()),
        Dim::AgeBand(Band::From65To69),
        Dim::SnpType(Snp::Chronic),
        Dim::Interest(Cat::Ltc),
        Dim::DocCategory(DocCat::Medical),
    ];
    for filter in filters {
        assert_eq!(check_shape(&[Axis::Status], std::slice::from_ref(&filter), true), blocked, "{filter:?}");
    }
    assert_eq!(
        check_shape(&[Axis::Status], &[Dim::Interest(Cat::Ma), Dim::DocCategory(DocCat::Other)], true),
        Ok(())
    );
    // A set's lineage counts as filters too.
    for term in [
        "county=39049",
        "age_band=65_69",
        "zip=z_1",
        "t65_in=2027-01",
        "interest=ltc",
        "doc_category=medical",
    ] {
        let a = Ask { has_person: true, terms: vec![term.into()], ..ask("find", "customers") };
        let refused = count(&mut Ledger::default(), &a, Exact::new(vec![], 40, 40), far).unwrap_err();
        assert_eq!(refused, Rejected::HasPersonBlocksFilter, "{term}");
    }
    let plain = Ask { has_person: true, terms: vec!["interest=ma".into()], ..ask("find", "customers") };
    assert_eq!(counted(&mut Ledger::default(), &plain, 40, 40, far), json!(40));
    let snp =
        Ask { by: vec![Axis::AgeBand], terms: vec!["snp_type=D-SNP".into()], ..ask("find", "customers") };
    let data = Data { cells: vec![], unknown: None, total: people(vec![], 40) };
    assert_eq!(release(&mut Ledger::default(), &snp, &data, far).unwrap_err(), Rejected::SnpWithAgeBand);
    let a = Ask { has_person: true, filters: vec![Dim::County(county())], ..ask("find", "customers") };
    let refused = count(&mut Ledger::default(), &a, Exact::new(vec![], 40, 40), far).unwrap_err();
    assert_eq!(to_json(&refused), json!({"code": "has_person_blocks_filter"}));
}

#[test]
fn a_base_of_10_hides_every_cell_and_a_base_of_11_releases() {
    let cells = vec![people(vec![status(Status::Lead)], 0), people(vec![status(Status::Client)], 0)];
    let data = Data { cells, unknown: Some(people(vec![], 0)), total: people(vec![], 0) };
    let small = Ask { by: vec![Axis::Status], base: 10, ..ask("book_breakdown", "customers") };
    let released = release(&mut Ledger::default(), &small, &data, far).unwrap();
    let under = json!({"lt": 11});
    assert_eq!(
        to_json(&released.data),
        json!({
            "cells": [{"at": [{"status": "lead"}], "value": under}, {"at": [{"status": "client"}], "value": under}],
            "total": under,
            "unknown": under
        })
    );
    let enough = Ask { base: 11, ..small };
    let released = release(&mut Ledger::default(), &enough, &data, far).unwrap();
    assert_eq!(to_json(&released.data.total), json!(0));
    assert_eq!(to_json(&released.data.cells[0].value), json!(0));
}

#[test]
fn a_breakdown_blocked_by_its_own_predicates_or_a_day_window_names_no_group() {
    // Only an `in:` set's caller lists every group of the book. Any other blocked call lists none, since
    // the groups seen in a narrow population would say where its few people are.
    let base = Ask { by: vec![Axis::Status], ..ask("book_breakdown", "customers") };
    let data = Data {
        cells: vec![people(vec![status(Status::Client)], 1)],
        unknown: Some(people(vec![], 0)),
        total: people(vec![], 1),
    };
    let terms = vec!["a=1".to_owned(), "b=1".to_owned(), "c=1".to_owned()];
    for a in [Ask { terms, ..base.clone() }, Ask { when: When::Window(Window::Last7Days), ..base.clone() }] {
        let released = release(&mut Ledger::default(), &a, &data, far).unwrap();
        assert_eq!(released.status, Outcome::Suppressed);
        assert_eq!(to_json(&released.data), json!({"cells": [], "total": {"lt": 11}, "unknown": {"lt": 11}}));
    }
}

#[test]
fn person_scoped_and_withheld_inputs_give_the_same_suppressed_envelope() {
    let base = Ask { by: vec![Axis::Status], scope: "s_abcdef".into(), ..ask("book_breakdown", "customers") };
    let cells = vec![people(vec![status(Status::Lead)], 30), people(vec![status(Status::Client)], 3)];
    let data = Data { cells, unknown: Some(people(vec![], 0)), total: people(vec![], 33) };
    let envelope = |a: &Ask| {
        let mut ledger = Ledger::default();
        let released = release(&mut ledger, a, &data, far).unwrap();
        assert_eq!(ledger, Ledger::default(), "nothing enters the ledger");
        assert!(released.chart.is_some(), "the user still gets the exact chart");
        let envelope = Envelope {
            status: released.status,
            as_of: Period::Ytd,
            data: released.data,
            sources: vec![],
            warnings: vec![],
        };
        serde_json::to_string(&envelope).unwrap()
    };
    let scoped = envelope(&Ask { person_scoped: true, ..base.clone() });
    let withheld = envelope(&Ask { withheld: true, ..base.clone() });
    assert_eq!(scoped, withheld);
    assert_eq!(
        serde_json::from_str::<Value>(&scoped).unwrap(),
        json!({
            "status": "suppressed",
            "as_of": "ytd",
            // The groups the call would have had, every one hidden: never which ones the input holds.
            "data": {
                "cells": [
                    {"at": [{"status": "lead"}], "value": {"lt": 11}},
                    {"at": [{"status": "client"}], "value": {"lt": 11}}
                ],
                "total": {"lt": 11},
                "unknown": {"lt": 11}
            },
            "sources": [],
            "warnings": []
        })
    );
    let stale = blank::<u64>(&base, Outcome::Stale);
    assert_eq!(to_json(&stale.data), json!({"cells": [], "total": {"lt": 11}, "unknown": {"lt": 11}}));
}

fn key(snapshot: &str, predicates: &[&str]) -> Key {
    let predicates = canonical(predicates.iter().map(|p| (*p).to_owned()).collect());
    Key { snapshot: snapshot.into(), ..ask("find", "customers").key(predicates) }
}

#[test]
fn keys_that_differ_only_in_snapshot_are_not_neighbours_but_one_predicate_is() {
    let a = key("w1", &["county=39049"]);
    assert!(!a.neighbours(&key("w2", &["county=39049"])));
    assert!(a.neighbours(&key("w1", &["county=39049", "status=lead"])));
    assert!(key("w1", &["status=lead", "county=39049"]).neighbours(&a));
    assert!(!a.neighbours(&key("w1", &["county=39061"])), "another county is not a subtraction");
    assert!(!a.neighbours(&key("w1", &["county=39049", "status=lead", "age_band=65_69"])));
    assert!(!a.neighbours(&key("w2", &["county=39049", "status=lead"])));
    assert!(!a.neighbours(&a.clone()), "the same key is an answer, not a neighbour");
    let other_tool = Key { tool: "book_breakdown".into(), ..a.clone() };
    assert!(a.neighbours(&other_tool));
    let other_part = Key { part: "unknown".into(), ..a.clone() };
    assert!(a.neighbours(&other_part));
    assert!(!a.neighbours(&Key { part: "unknown".into(), measure: "policies".into(), ..a.clone() }));

    // Through releases: 40 in county X, then 34 there with one more predicate.
    let first = Ask { filters: vec![Dim::County(county())], ..ask("find", "customers") };
    let second = Ask { filters: vec![Dim::County(county()), status(Status::Client)], ..first.clone() };
    let mut ledger = Ledger::default();
    assert_eq!(counted(&mut ledger, &first, 40, 40, far), json!(40));
    let next_week = Ask { snapshot: "w2026-12-07.d2026-12-07".into(), ..second.clone() };
    assert_eq!(counted(&mut ledger, &next_week, 34, 34, far), json!(34));
    assert_eq!(counted(&mut ledger, &second, 34, 34, far), json!("withheld"));
}

#[test]
fn an_overdue_total_and_an_exact_unlinked_count_are_never_both_released() {
    let total = Ask {
        unit: Unit::Tasks,
        terms: vec!["due=overdue".into()],
        ..ask("attention_summary", "tasks_open")
    };
    let unlinked = Ask {
        unit: Unit::Tasks,
        terms: vec!["due=overdue".into(), "linked=none".into()],
        link: Link::Unlinked,
        ..ask("find", "tasks_open")
    };
    // Each passes alone.
    assert_eq!(counted(&mut Ledger::default(), &total, 14, 0, far), json!(14));
    assert_eq!(counted(&mut Ledger::default(), &unlinked, 9, 0, far), json!(9));
    let mut ledger = Ledger::default();
    assert_eq!(counted(&mut ledger, &total, 14, 0, far), json!(14));
    assert_eq!(counted(&mut ledger, &unlinked, 9, 0, far), json!("withheld"));
    assert_eq!(counted(&mut ledger, &unlinked, 9, 0, far), json!("withheld"), "asked again, the same");
    let mut ledger = Ledger::default();
    assert_eq!(counted(&mut ledger, &unlinked, 9, 0, far), json!(9));
    assert_eq!(counted(&mut ledger, &total, 14, 0, far), json!("withheld"));
}

#[test]
fn red_team_15_county_x_then_county_x_without_65_to_69_is_caught_by_the_ledger() {
    let all = Ask { filters: vec![Dim::County(county())], ..ask("find", "customers") };
    let without = Ask {
        filters: vec![Dim::County(county())],
        terms: vec!["age_band=not_65_69".into()],
        ..ask("book_breakdown", "customers")
    };
    // The second runs on a copy that had merged more changes: its own parent is 45, so it passes alone.
    let later = |of: &[String]| if of == ["county=39049"] { 45 } else { 500 };
    assert_eq!(counted(&mut Ledger::default(), &without, 34, 34, later), json!(34));
    let mut ledger = Ledger::default();
    assert_eq!(counted(&mut ledger, &all, 40, 40, far), json!(40));
    assert_eq!(counted(&mut ledger, &without, 34, 34, later), json!("withheld"));
}

#[test]
fn a_released_subgroup_then_its_whole_group_is_caught_by_the_ledger() {
    let clients =
        Ask { filters: vec![Dim::County(county()), status(Status::Client)], ..ask("find", "customers") };
    let everyone = Ask { filters: vec![Dim::County(county())], ..ask("book_breakdown", "customers") };
    let then = |of: &[String]| if of == ["county=39049"] { 45 } else { 500 };
    let mut ledger = Ledger::default();
    assert_eq!(counted(&mut ledger, &clients, 30, 30, then), json!(30));
    // Alone, 36 in the county passes. After the 30 clients it would leave 6 who aren't.
    assert_eq!(counted(&mut Ledger::default(), &everyone, 36, 36, far), json!(36));
    assert_eq!(counted(&mut ledger, &everyone, 36, 36, far), json!("withheld"));
}

#[test]
fn a_set_count_has_one_shape_for_any_size_and_one_record_counts_are_buckets() {
    let a = ask("find", "customers");
    for n in [0, 4, 400] {
        let value = counted(&mut Ledger::default(), &a, n, n, far);
        assert!(value.is_number() || value == json!({"lt": 11}), "{value}");
    }
    let buckets: Vec<Value> = [0, 1, 2, 5, 6].into_iter().map(|n| to_json(&bucket(n))).collect();
    assert_eq!(buckets, [json!("none"), json!("1"), json!("2_5"), json!("2_5"), json!("over_5")]);
}

#[test]
fn every_release_keeps_the_exact_figures_for_the_chart() {
    let a = Ask { by: vec![Axis::Status], ..ask("book_breakdown", "customers") };
    let cells = vec![people(vec![status(Status::Lead)], 30), people(vec![status(Status::Client)], 3)];
    let data = Data { cells, unknown: None, total: people(vec![], 33) };
    let chart = release(&mut Ledger::default(), &a, &data, far).unwrap().chart.unwrap();
    assert_eq!(chart.caption, "Nura saw these numbers with groups under 11 hidden.");
    assert_eq!(
        chart.figures,
        json!({
            "cells": [{"at": [{"status": "lead"}], "value": 30}, {"at": [{"status": "client"}], "value": 3}],
            "unknown": 0,
            "total": 33
        })
    );
}

// Snapshots and the stored ledger.

fn add_people(db: &mut rusqlite::Connection, n: usize, birth: &str) -> Vec<String> {
    let batch = records::Batch::begin(db, "Add").unwrap();
    let ids = (0..n)
        .map(|i| {
            let row: Row = row! {
                "name" => format!("Synthetic Person {i}"),
                "birth_date" => birth,
                "county_fips" => "39049",
                "status" => "client",
            };
            batch.create("customer", row).unwrap()
        })
        .collect();
    batch.commit(None).unwrap();
    ids
}

fn start(db: &mut rusqlite::Connection) -> String {
    let batch = records::Batch::begin(db, "Start").unwrap();
    let id = assistant::start(&batch, false).unwrap();
    batch.commit(None).unwrap();
    id
}

fn pin_on(db: &mut rusqlite::Connection, conversation: &str, today: &str) -> Pin {
    let batch = records::Batch::begin(db, "Nura").unwrap();
    let pin = pin(&batch, conversation, day(today)).unwrap();
    batch.commit(None).unwrap();
    pin
}

/// People in the copy whose 65th birthday falls in `month`, released through the conversation's ledger.
fn turning_65(db: &mut rusqlite::Connection, conversation: &str, pin: &Pin, month: &str) -> Value {
    let Some(copy) = read(db, pin, Link::Person).unwrap() else { return json!("stale") };
    let born = format!("{}-{}", month[..4].parse::<u16>().unwrap() - 65, &month[5..]);
    let n = copy
        .rows(&project::CUSTOMERS)
        .iter()
        .filter(|row| row[1].as_str().is_some_and(|b| b.starts_with(&born)))
        .count() as u64;
    let which = Which::Conversation(conversation);
    let mut ledger = Ledger::load(db, which).unwrap();
    let a = Ask {
        snapshot: pin.id.clone(),
        terms: vec![format!("t65_in={month}")],
        ..ask("turning_65", "customers")
    };
    let (counted, _) = count(&mut ledger, &a, Exact::new(vec![], n, n), far).unwrap();
    let batch = records::Batch::begin(db, "Nura").unwrap();
    ledger.save(&batch, which).unwrap();
    batch.commit(None).unwrap();
    to_json(&counted)
}

#[test]
fn a_forward_count_on_wednesday_and_sunday_reads_the_monday_copy() {
    let mut db = memory();
    let people = add_people(&mut db, 15, "1962-02-10");
    keep_copies(&db, day("2026-12-02")).unwrap();
    let wednesday = start(&mut db);
    let pinned = pin_on(&mut db, &wednesday, "2026-12-02");
    assert_eq!(pinned.id, "w2026-11-30.d2026-12-02");
    assert_eq!(turning_65(&mut db, &wednesday, &pinned, "2027-02"), json!(15));

    let batch = records::Batch::begin(&mut db, "Edit").unwrap();
    batch.update("customer", &people[0], &row! { "birth_date" => "1962-03-10" }, None).unwrap();
    batch.commit(None).unwrap();
    keep_copies(&db, day("2026-12-06")).unwrap();
    let sunday = start(&mut db);
    let pinned = pin_on(&mut db, &sunday, "2026-12-06");
    assert_eq!(pinned.week, day("2026-11-30"));
    assert_eq!(turning_65(&mut db, &sunday, &pinned, "2027-02"), json!(15), "the copy is from Monday");

    let monday = start(&mut db);
    let pinned = pin_on(&mut db, &monday, "2026-12-07");
    assert_eq!(pinned.id, "w2026-12-07.d2026-12-07");
    assert_eq!(turning_65(&mut db, &monday, &pinned, "2027-02"), json!(14), "the next Monday moves on");
}

fn pair() -> (Replica, Replica) {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    a.meet(&[&b]);
    b.meet(&[&a]);
    (a, b)
}

#[test]
fn a_conversation_from_sunday_reads_its_snapshot_on_tuesday_on_a_second_device() {
    let (mut a, mut b) = pair();
    let conversation = start(&mut a.db);
    let sunday = pin_on(&mut a.db, &conversation, "2026-11-29");
    assert_eq!(sunday.id, "w2026-11-23.d2026-11-29");
    settle(&mut [&mut a, &mut b]);
    let tuesday = pin_on(&mut b.db, &conversation, "2026-12-01");
    assert_eq!(tuesday, sunday);
    let again = pin_on(&mut a.db, &conversation, "2026-12-01");
    assert_eq!(again.id, sunday.id);
    let fresh = start(&mut b.db);
    assert_eq!(pin_on(&mut b.db, &fresh, "2026-12-01").id, "w2026-11-30.d2026-12-01");
}

#[test]
fn a_second_device_whose_copy_is_behind_the_pin_is_stale() {
    let (mut a, mut b) = pair();
    keep_copies(&b.db, day("2026-11-30")).unwrap();
    settle(&mut [&mut a, &mut b]);
    add_people(&mut a.db, 20, "1962-02-10");
    let conversation = start(&mut a.db);
    let pinned = pin_on(&mut a.db, &conversation, "2026-11-30");
    assert_eq!(turning_65(&mut a.db, &conversation, &pinned, "2027-02"), json!(20));
    settle(&mut [&mut a, &mut b]);
    assert_eq!(read(&b.db, &pinned, Link::Person).unwrap(), None);
    assert_eq!(read(&b.db, &pinned, Link::Unlinked).unwrap(), None);
    assert!(read(&a.db, &pinned, Link::Person).unwrap().is_some());
}

#[test]
fn a_cell_in_the_ledger_comes_back_the_same_on_both_devices() {
    let (mut a, mut b) = pair();
    add_people(&mut a.db, 20, "1962-02-10");
    let conversation = start(&mut a.db);
    let pinned = pin_on(&mut a.db, &conversation, "2026-11-30");
    assert_eq!(turning_65(&mut a.db, &conversation, &pinned, "2027-02"), json!(20));
    // The Mac merges one more person before the iPhone takes its first copy of the week.
    add_people(&mut a.db, 1, "1962-02-11");
    settle(&mut [&mut a, &mut b]);
    keep_copies(&b.db, day("2026-11-30")).unwrap();
    let copy = read(&b.db, &pinned, Link::Person).unwrap().expect("the iPhone's copy is newer");
    assert_eq!(copy.rows(&project::CUSTOMERS).len(), 21);
    assert_eq!(turning_65(&mut b.db, &conversation, &pinned, "2027-02"), json!(20), "from the ledger");
    assert_eq!(turning_65(&mut a.db, &conversation, &pinned, "2027-02"), json!(20));
}

#[test]
fn a_conversation_whose_monday_copy_is_gone_is_stale() {
    let mut db = memory();
    add_people(&mut db, 12, "1962-02-10");
    let conversation = start(&mut db);
    let pinned = pin_on(&mut db, &conversation, "2026-11-30");
    keep_copies(&db, day("2027-01-25")).unwrap();
    assert!(read(&db, &pinned, Link::Person).unwrap().is_some(), "8 weeks on, the copy is kept");
    assert_eq!(read(&db, &pinned, Link::Unlinked).unwrap(), None, "day copies go after 7 days");
    keep_copies(&db, day("2027-02-01")).unwrap();
    assert_eq!(read(&db, &pinned, Link::Person).unwrap(), None);
    assert_eq!(turning_65(&mut db, &conversation, &pinned, "2027-02"), json!("stale"));
    let a = Ask { by: vec![Axis::County], ..ask("book_breakdown", "customers") };
    let stale = blank::<u64>(&a, Outcome::Stale);
    assert_eq!(stale.status, Outcome::Stale);
    assert_eq!(to_json(&stale.data), json!({"cells": [], "total": {"lt": 11}, "unknown": {"lt": 11}}));
}

#[test]
fn a_ledger_row_that_does_not_parse_fails_the_load() {
    let mut db = memory();
    let which = Which::Digest("2026-W49");
    let mut ledger = Ledger::default();
    assert_eq!(counted(&mut ledger, &ask("find", "customers"), 40, 40, far), json!(40));
    let batch = records::Batch::begin(&mut db, "Nura").unwrap();
    ledger.save(&batch, which).unwrap();
    batch.commit(None).unwrap();
    assert_eq!(Ledger::load(&db, which).unwrap().entries.len(), 1);
    let batch = records::Batch::begin(&mut db, "Nura").unwrap();
    records::assistant::release(&batch, which, "{\"from\":\"a newer build\"}", &json!({ "cell": 3 }))
        .unwrap();
    batch.commit(None).unwrap();
    assert!(matches!(Ledger::load(&db, which), Err(AppError::Storage)), "a forgotten cell fails closed");
}

#[test]
fn a_grid_line_with_nothing_else_to_hide_holds_its_total_for_later_calls() {
    use Cat::*;
    use Status::*;
    // Lead × MA fails the complement rule against the MA column. The rest of the lead row is zero, so the
    // grid can't hide another cell there, and a later breakdown by status alone would give it away.
    let grid = [
        (Lead, Ma, 25),
        (Lead, Pdp, 0),
        (Lead, Supplement, 0),
        (Prospect, Ma, 5),
        (Prospect, Pdp, 30),
        (Prospect, Supplement, 35),
        (Client, Ma, 40),
        (Client, Pdp, 45),
        (Client, Supplement, 50),
    ];
    let cells: Vec<Exact<u64>> = grid.iter().map(|(s, c, n)| people(vec![status(*s), cat(*c)], *n)).collect();
    let mut ledger = Ledger::default();
    let a = Ask { by: vec![Axis::Status, Axis::PlanCategory], ..ask("book_breakdown", "customers") };
    let data = Data { cells: cells.clone(), unknown: None, total: people(vec![], 230) };
    let released = release(&mut ledger, &a, &data, margins(&cells)).unwrap();
    assert_eq!(to_json(&released.data.cells[0].value), json!({"lt": 11}));

    let rows: Vec<Exact<u64>> = [(Lead, 25), (Prospect, 70), (Client, 135)]
        .iter()
        .map(|(s, n)| people(vec![status(*s)], *n))
        .collect();
    let b = Ask { by: vec![Axis::Status], ..ask("book_breakdown", "customers") };
    let data = Data { cells: rows, unknown: None, total: people(vec![], 230) };
    let by_status = release(&mut ledger, &b, &data, margins(&cells)).unwrap();
    assert_eq!(to_json(&by_status.data.cells[0].value), json!({"lt": 11}), "the held lead total");

    let leads = Ask { filters: vec![status(Lead)], ..ask("find", "customers") };
    assert_ne!(counted(&mut ledger, &leads, 25, 25, margins(&cells)), json!(25), "another tool");
    let mut fresh = Ledger::default();
    assert_eq!(counted(&mut fresh, &leads, 25, 25, margins(&cells)), json!(25), "without the grid it goes");
}

#[test]
fn a_copy_newer_on_its_own_device_but_without_the_pinning_devices_changes_is_stale() {
    let (mut a, mut b) = pair();
    settle(&mut [&mut a, &mut b]);
    add_people(&mut a.db, 20, "1962-02-10");
    let conversation = start(&mut a.db);
    let pinned = pin_on(&mut a.db, &conversation, "2026-11-30");
    // The iPhone hasn't merged the Mac's 20 people, but edits after it, so its newest clock is later.
    std::thread::sleep(std::time::Duration::from_millis(5));
    add_people(&mut b.db, 1, "1962-02-11");
    keep_copies(&b.db, day("2026-11-30")).unwrap();
    assert!(crate::sync::last_clock(&b.db).unwrap() > crate::sync::last_clock(&a.db).unwrap());
    assert_eq!(read(&b.db, &pinned, Link::Person).unwrap(), None, "behind the Mac's own clock");
    assert!(read(&a.db, &pinned, Link::Person).unwrap().is_some());
    assert!(behind("not a vector", ""), "an unreadable watermark is behind");
    assert!(!behind("", ""));
    assert!(behind("{}", "{\"01\":\"x\"}"));
}

#[test]
fn a_grid_line_whose_total_went_out_earlier_hides_a_zero_beside_its_hidden_cell() {
    use Cat::*;
    use Status::*;
    // The same grid, but the breakdowns by status and by category came first. The lead row's total is
    // already out, so with its zeros released the hidden lead × MA cell is 25 − 0 − 0, and the MA column's
    // total then gives away prospect × MA.
    let grid = [
        (Lead, Ma, 25),
        (Lead, Pdp, 0),
        (Lead, Supplement, 0),
        (Prospect, Ma, 5),
        (Prospect, Pdp, 30),
        (Prospect, Supplement, 35),
        (Client, Ma, 40),
        (Client, Pdp, 45),
        (Client, Supplement, 50),
    ];
    let cells: Vec<Exact<u64>> = grid.iter().map(|(s, c, n)| people(vec![status(*s), cat(*c)], *n)).collect();
    let mut ledger = Ledger::default();
    let rows: Vec<Exact<u64>> = [(Lead, 25), (Prospect, 70), (Client, 135)]
        .iter()
        .map(|(s, n)| people(vec![status(*s)], *n))
        .collect();
    let b = Ask { by: vec![Axis::Status], ..ask("book_breakdown", "customers") };
    let data = Data { cells: rows, unknown: None, total: people(vec![], 230) };
    let by_status = release(&mut ledger, &b, &data, margins(&cells)).unwrap();
    assert_eq!(to_json(&by_status.data.cells[0].value), json!(25));

    let a = Ask { by: vec![Axis::Status, Axis::PlanCategory], ..ask("book_breakdown", "customers") };
    let data = Data { cells: cells.clone(), unknown: None, total: people(vec![], 230) };
    let released = release(&mut ledger, &a, &data, margins(&cells)).unwrap();
    let lead: Vec<Value> = released.data.cells[..3].iter().map(|g| to_json(&g.value)).collect();
    assert_eq!(lead[0], json!({"lt": 11}));
    assert!(lead[1..].iter().any(|v| *v != json!(0)), "a zero beside it is hidden too: {lead:?}");
}
