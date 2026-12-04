//! Says whether a plan is sold in a customer's county, from CMS data already on this Mac. Never uses the network.

use chrono::{Datelike, Local, Months, NaiveDate, TimeZone};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::{Row, cms, live, plans, rows, today};
use crate::{
    app::{App, read},
    error::Result,
};

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Dataset {
    pub plan_year: i64,
    pub source: String,
    pub release: Option<String>,
    pub imported_on: String,
    /// `csv` for Nura's own layout, `file` for CMS files the user picked, `download` for a download.
    pub origin: String,
    /// The CMS files, each with its name, size and download date.
    pub files: Value,
    /// Whether PBP benefit files were imported.
    pub pbp: bool,
    pub months: i32,
    /// More than 12 months since import.
    pub old: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub state: &'static str,
    pub reason: &'static str,
    pub dataset: Option<Dataset>,
}

pub fn dataset(db: &Connection, year: i64, today: NaiveDate) -> Result<Option<Dataset>> {
    let found = db
        .query_row(
            "SELECT source, release, imported_at, origin, files, pbp FROM cms_dataset WHERE plan_year = ?1",
            [year],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?, r.get(3)?, r.get::<_, String>(4)?, r.get(5)?)),
        )
        .optional()?;
    Ok(found.map(|(source, release, at, origin, files, pbp)| {
        let on = Local.timestamp_opt(at, 0).single().map_or(today, |t| t.date_naive());
        Dataset {
            plan_year: year,
            source,
            release,
            imported_on: on.to_string(),
            origin,
            files: serde_json::from_str(&files).unwrap_or_default(),
            pbp,
            months: whole_months(on, today),
            old: on.checked_add_months(Months::new(12)).is_some_and(|limit| today > limit),
        }
    }))
}

fn whole_months(from: NaiveDate, to: NaiveDate) -> i32 {
    let months = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32;
    (months - i32::from(to.day() < from.day())).max(0)
}

pub fn match_plan(db: &Connection, plan: &Row, county: Option<&str>, today: NaiveDate) -> Result<Match> {
    let year = plan["plan_year"].as_i64();
    let dataset = match year {
        Some(year) => dataset(db, year, today)?,
        None => None,
    };
    let (state, reason) = judge(db, plan, county, dataset.is_some())?;
    Ok(Match { state, reason, dataset })
}

fn judge(
    db: &Connection,
    plan: &Row,
    county: Option<&str>,
    has_data: bool,
) -> Result<(&'static str, &'static str)> {
    let unknown = |reason| Ok(("unknown", reason));
    if !matches!(plan["plan_type_id"].as_str(), Some("pt-advantage" | "pt-drug")) {
        return unknown("type_without_data");
    }
    let Some(year) = plan["plan_year"].as_i64() else { return unknown("no_year") };
    if !has_data {
        return unknown("no_dataset");
    }
    let part = |field: &str| plan[field].as_str().filter(|s| !s.is_empty());
    let (Some(contract), Some(number)) =
        (part("cms_contract").and_then(cms::contract), part("cms_plan").and_then(cms::three_digits))
    else {
        return unknown("no_id");
    };
    let segments: Vec<String> = db
        .prepare_cached("SELECT segment FROM cms_plan WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3")?
        .query_map((year, &contract, &number), |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let segment = match part("cms_segment") {
        Some(given) => match cms::three_digits(given) {
            Some(given) if segments.contains(&given) => given,
            _ => return unknown("id_absent"),
        },
        None => match &segments[..] {
            [] => return unknown("id_absent"),
            [only] => only.clone(),
            _ => return unknown("no_segment"),
        },
    };
    let Some(county) = county.filter(|c| cms::county(c)) else { return unknown("no_county") };
    let (areas, here): (i64, i64) = db.query_row(
        "SELECT count(*), coalesce(sum(county_fips = ?5), 0) FROM cms_area
         WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3 AND segment = ?4",
        (year, &contract, &number, &segment, county),
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    match (areas, here) {
        // The service area was missing or could not be read. That is not the same as "not sold here".
        (0, _) => unknown("no_area"),
        (_, 0) => Ok(("not_available", "county_not_listed")),
        _ => Ok(("available", "county_listed")),
    }
}

/// Plans that can be sold for a year, best match first. No plan is left out because of its match.
pub fn for_customer(
    db: &Connection,
    customer: Option<&str>,
    year: i64,
    today: NaiveDate,
) -> Result<Vec<Row>> {
    let county = match customer {
        Some(id) => live(db, "customer", id)?["county_fips"].as_str().map(str::to_owned),
        None => None,
    };
    let mut found = plans::selectable(db, year, today)?;
    for plan in &mut found {
        let result = match_plan(db, plan, county.as_deref(), today)?;
        plan.insert("match".into(), serde_json::to_value(result).unwrap_or_default());
    }
    let rank = |plan: &Row| match plan["match"]["state"].as_str() {
        Some("available") => 0,
        Some("unknown") => 1,
        _ => 2,
    };
    found.sort_by_key(rank);
    Ok(found)
}

#[derive(Serialize)]
pub struct Matches {
    county_fips: Option<String>,
    dataset: Option<Dataset>,
    plans: Vec<Row>,
}

#[tauri::command]
pub async fn plan_matches(shared: App<'_>, customer: Option<String>, year: i64) -> Result<Matches> {
    read(&shared, move |db| {
        let county_fips = match &customer {
            Some(id) => live(db, "customer", id)?["county_fips"].as_str().map(str::to_owned),
            None => None,
        };
        Ok(Matches {
            county_fips,
            dataset: dataset(db, year, today())?,
            plans: for_customer(db, customer.as_deref(), year, today())?,
        })
    })
    .await
}

/// Every dataset, newest year first.
#[tauri::command]
pub async fn cms_datasets(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, |db| {
        let mut found = rows(
            db,
            "SELECT d.plan_year, (SELECT count(*) FROM cms_plan p WHERE p.plan_year = d.plan_year) AS plans,
                (SELECT count(DISTINCT county_fips) FROM cms_area a WHERE a.plan_year = d.plan_year) AS counties
             FROM cms_dataset d ORDER BY d.plan_year DESC",
            [],
        )?;
        for row in &mut found {
            let detail = dataset(db, row["plan_year"].as_i64().unwrap_or(0), today())?;
            row.insert("dataset".into(), serde_json::to_value(detail).unwrap_or_default());
        }
        Ok(found)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::parse_date, row, vault::db::memory};

    /// Two segments of one plan in different counties, one drug plan, and one plan with no area.
    fn data() -> Connection {
        let db = memory();
        db.execute_batch(
            "INSERT INTO cms_dataset (plan_year, source, release, imported_at) VALUES (2027, 'plans.csv', 'October', unixepoch());
             INSERT INTO cms_plan VALUES
                (2027, 'H0001', '014', '001', 'A', 'C', 'advantage', 0),
                (2027, 'H0001', '014', '002', 'A', 'C', 'advantage', 0),
                (2027, 'H0001', '020', '000', 'B', 'C', 'advantage', NULL),
                (2027, 'H0001', '030', '000', 'No area', 'C', 'advantage', NULL),
                (2027, 'S0001', '001', '000', 'D', 'C', 'drug', 1840);
             INSERT INTO cms_area VALUES
                (2027, 'H0001', '014', '001', '39165'), (2027, 'H0001', '014', '002', '39061'),
                (2027, 'H0001', '020', '000', '39165'), (2027, 'S0001', '001', '000', '39165');",
        )
        .unwrap();
        db
    }

    fn plan(kind: &str, year: Option<i64>, id: [&str; 3]) -> Row {
        let part = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        row! { "plan_type_id" => kind, "plan_year" => year,
        "cms_contract" => part(id[0]), "cms_plan" => part(id[1]), "cms_segment" => part(id[2]) }
    }

    fn state(db: &Connection, plan: &Row, county: &str) -> (&'static str, &'static str) {
        let county = (!county.is_empty()).then_some(county);
        let m = match_plan(db, plan, county, today()).unwrap();
        (m.state, m.reason)
    }

    #[test]
    fn every_match_state() {
        let db = data();
        let ma = |id| plan("pt-advantage", Some(2027), id);
        let cases = [
            (ma(["H0001", "014", "001"]), "39165", ("available", "county_listed")),
            (ma(["H0001", "014", "002"]), "39165", ("not_available", "county_not_listed")),
            (ma(["H0001", "014", ""]), "39165", ("unknown", "no_segment")),
            (ma(["H0001", "020", ""]), "39165", ("available", "county_listed")),
            (ma(["h0001", "20", "0"]), "39165", ("available", "county_listed")),
            (ma(["", "", ""]), "39165", ("unknown", "no_id")),
            (ma(["H0001", "", "001"]), "39165", ("unknown", "no_id")),
            (ma(["H0001", "014", "003"]), "39165", ("unknown", "id_absent")),
            (ma(["H9999", "014", "001"]), "39165", ("unknown", "id_absent")),
            (ma(["H0001", "014", "001"]), "", ("unknown", "no_county")),
            (ma(["H0001", "014", "001"]), "39000", ("unknown", "no_county")),
            (ma(["H0001", "030", "000"]), "39165", ("unknown", "no_area")),
            (plan("pt-drug", Some(2027), ["S0001", "001", ""]), "39165", ("available", "county_listed")),
            (
                plan("pt-supplement", Some(2027), ["H0001", "014", "001"]),
                "39165",
                ("unknown", "type_without_data"),
            ),
            (plan("pt-ltc", Some(2027), ["", "", ""]), "39061", ("unknown", "type_without_data")),
            (plan("pt-advantage", Some(2026), ["H0001", "014", "001"]), "39165", ("unknown", "no_dataset")),
            (plan("pt-advantage", None, ["H0001", "014", "001"]), "39165", ("unknown", "no_year")),
        ];
        for (plan, county, expected) in cases {
            assert_eq!(state(&db, &plan, county), expected, "{plan:?} {county}");
        }
    }

    #[test]
    fn county_of_the_same_name_in_another_state_does_not_match() {
        // Warren County is 39165 in Ohio and 21227 in Kentucky.
        let db = data();
        let p = plan("pt-advantage", Some(2027), ["H0001", "014", "001"]);
        assert_eq!(state(&db, &p, "39165").0, "available");
        assert_eq!(state(&db, &p, "21227").0, "not_available");
    }

    #[test]
    fn age_is_shown_after_twelve_months() {
        let db = data();
        let day = |s| parse_date(s).unwrap();
        let at = Local.with_ymd_and_hms(2026, 1, 15, 12, 0, 0).unwrap().timestamp();
        db.execute("UPDATE cms_dataset SET imported_at = ?1", [at]).unwrap();
        let set = |s| dataset(&db, 2027, day(s)).unwrap().unwrap();
        assert!(!set("2027-01-15").old);
        assert!(set("2027-01-16").old);
        let old = set("2027-02-15");
        assert_eq!((old.old, old.months, old.imported_on.as_str()), (true, 13, "2026-01-15"));
        assert!(dataset(&db, 2030, day("2027-01-01")).unwrap().is_none());
    }

    #[test]
    fn matches_are_ranked_and_none_is_hidden() {
        let mut db = data();
        let mut add = |name: &str, patch: Row| {
            let mut full = row! { "name" => name, "carrier" => "C", "plan_type_id" => "pt-advantage" };
            full.extend(patch);
            plans::save(&mut db, None, full, None, false).unwrap().id.unwrap()
        };
        add(
            "Not here",
            row! { "plan_year" => 2027, "cms_contract" => "H0001", "cms_plan" => "014", "cms_segment" => "002" },
        );
        add("No year", Row::new());
        add("Here", row! { "plan_year" => 2027, "cms_contract" => "H0001", "cms_plan" => "020" });
        add("Other year", row! { "plan_year" => 2026 });
        let customer = crate::records::customers::save(
            &mut db,
            None,
            row! { "name" => "Ann", "county_fips" => "39165" },
            None,
            None,
        )
        .unwrap()
        .id
        .unwrap();
        let found = for_customer(&db, Some(&customer), 2027, today()).unwrap();
        let names: Vec<_> = found.iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Here", "No year", "Not here"]);
    }
}
