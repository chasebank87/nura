//! CMS plan data. This file reads three CSV files in Nura's own layout, which docs/cms-data.md describes.
//! The files CMS publishes, the Landscape and PBP zips, are read by `files`.

pub mod archive;
pub mod compare;
pub mod download;
pub mod figures;
pub mod files;
#[cfg(any(test, feature = "evals"))]
pub mod fixture;
pub mod landscape;
pub mod text;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Batch, Receipt, Row, live, plans, rows};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
    vault::attempts::now,
};

const PLAN_HEADERS: &[&str] =
    &["plan_year", "contract_id", "plan_id", "segment_id", "plan_name", "carrier", "kind", "monthly_premium"];
const AREA_HEADERS: &[&str] = &["contract_id", "plan_id", "segment_id", "county_fips"];
const REGION_HEADERS: &[&str] = &["region_code", "county_fips"];
const MAX_BYTES: usize = 64 * 1024 * 1024;
const YEARS: std::ops::RangeInclusive<i64> = 2000..=2100;

#[derive(Deserialize)]
pub struct Picked {
    name: String,
    text: String,
}

#[derive(Deserialize)]
pub struct Files {
    plans: Picked,
    areas: Picked,
    /// Needed only when an area row names a region.
    regions: Option<Picked>,
}

pub type Id = (String, String, String);

struct PlanRow {
    name: String,
    carrier: String,
    kind: &'static str,
    premium: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Missing {
    file: &'static str,
    headers: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Problem {
    file: &'static str,
    reason: &'static str,
    count: usize,
    /// The first few line numbers.
    lines: Vec<u64>,
}

#[derive(Default)]
struct Parsed {
    missing: Vec<Missing>,
    plans: BTreeMap<Id, PlanRow>,
    areas: BTreeSet<(Id, String)>,
    /// Plans whose service area had a bad row, so none of it is used.
    tainted: BTreeSet<Id>,
    problems: BTreeMap<(&'static str, &'static str), (usize, Vec<u64>)>,
}

impl Parsed {
    fn bad(&mut self, file: &'static str, reason: &'static str, line: u64) {
        let (count, lines) = self.problems.entry((file, reason)).or_default();
        *count += 1;
        if lines.len() < 5 {
            lines.push(line);
        }
    }

    fn ready(&self) -> bool {
        self.missing.is_empty() && !self.plans.is_empty() && !self.areas.is_empty()
    }
}

#[derive(Serialize, Debug)]
pub struct Preview {
    missing: Vec<Missing>,
    plans: usize,
    areas: usize,
    counties: usize,
    /// Plans that will show as unknown, because no usable service area is in the files.
    plans_without_area: usize,
    problems: Vec<Problem>,
    /// The plans in the dataset this would replace.
    replaces: u64,
    ready: bool,
}

/// `H0000`: a letter and four digits.
pub fn contract(text: &str) -> Option<String> {
    let clean = text.trim().to_ascii_uppercase();
    let bytes = clean.as_bytes();
    (bytes.len() == 5 && bytes[0].is_ascii_uppercase() && bytes[1..].iter().all(u8::is_ascii_digit))
        .then_some(clean)
}

/// `14` and `014` are the same plan.
pub fn three_digits(text: &str) -> Option<String> {
    let clean = text.trim();
    (matches!(clean.len(), 1..=3) && clean.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{clean:0>3}"))
}

/// A five-digit county code. A code that ends in 000 names a whole state.
pub fn county(text: &str) -> bool {
    text.len() == 5 && text.bytes().all(|b| b.is_ascii_digit()) && !text.ends_with("000")
}

/// Dollars as text to cents, without floating point. An empty value is unknown.
fn dollars(text: &str) -> Option<Option<i64>> {
    let clean: String = text.chars().filter(|c| !matches!(c, '$' | ',') && !c.is_whitespace()).collect();
    if clean.is_empty() {
        return Some(None);
    }
    let (whole, part) = clean.split_once('.').unwrap_or((&clean, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 7 || part.len() > 2 || !digits(whole) || !digits(part) {
        return None;
    }
    Some(Some(whole.parse::<i64>().ok()? * 100 + format!("{part:0<2}").parse::<i64>().ok()?))
}

/// Calls `each` with the line number and the wanted columns. A row with the wrong width is a problem.
fn each_row(
    parsed: &mut Parsed,
    file: &'static str,
    text: &str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
    mut each: impl FnMut(&mut Parsed, u64, &HashMap<&'static str, String>),
) {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes());
    let found: Vec<String> =
        reader.headers().map(|h| h.iter().map(str::to_ascii_lowercase).collect()).unwrap_or_default();
    // A header that is there twice is as unusable as one that is absent.
    let position = |name: &str| {
        let mut at = found.iter().enumerate().filter(|(_, h)| *h == name).map(|(i, _)| i);
        at.next().filter(|_| at.next().is_none())
    };
    let absent: Vec<String> =
        required.iter().filter(|h| position(h).is_none()).map(|h| (*h).to_owned()).collect();
    if !absent.is_empty() {
        parsed.missing.push(Missing { file, headers: absent });
        return;
    }
    let columns: Vec<(&'static str, usize)> =
        required.iter().chain(optional).filter_map(|name| Some((*name, position(name)?))).collect();
    for record in reader.records() {
        let Ok(record) = record else {
            parsed.bad(file, "unreadable", 0);
            continue;
        };
        let line = record.position().map_or(0, csv::Position::line);
        if record.len() != found.len() {
            parsed.bad(file, "column_count", line);
            continue;
        }
        if record.iter().any(|value| value.contains('\u{fffd}')) {
            parsed.bad(file, "text_encoding", line);
            continue;
        }
        let values = columns.iter().map(|(name, at)| (*name, record[*at].to_owned())).collect();
        each(parsed, line, &values);
    }
}

fn id_of(values: &HashMap<&'static str, String>) -> Option<Id> {
    Some((
        contract(&values["contract_id"])?,
        three_digits(&values["plan_id"])?,
        three_digits(&values["segment_id"])?,
    ))
}

fn parse(files: &Files, year: i64) -> Result<Parsed> {
    if !YEARS.contains(&year) {
        return invalid("plan_year", Reason::Format);
    }
    let all = [Some(&files.plans), Some(&files.areas), files.regions.as_ref()];
    if all.iter().flatten().map(|f| f.text.len()).sum::<usize>() > MAX_BYTES {
        return invalid("files", Reason::TooLong);
    }
    let mut parsed = Parsed::default();
    let mut doubtful = BTreeSet::new();
    each_row(&mut parsed, "plans", &files.plans.text, PLAN_HEADERS, &[], |parsed, line, v| {
        let reason = 'bad: {
            if v["plan_year"].parse() != Ok(year) {
                break 'bad "other_year";
            }
            let Some(id) = id_of(v) else { break 'bad "plan_id" };
            if v["plan_name"].is_empty() || v["carrier"].is_empty() {
                break 'bad "empty_name";
            }
            if v["plan_name"].chars().count() > 200 || v["carrier"].chars().count() > 200 {
                break 'bad "long_name";
            }
            let kind = match v["kind"].to_ascii_lowercase().as_str() {
                "advantage" => "advantage",
                "drug" => "drug",
                _ => break 'bad "kind",
            };
            let Some(premium) = dollars(&v["monthly_premium"]) else { break 'bad "premium" };
            // Two rows for one plan can't both be right, so neither is used.
            if doubtful.contains(&id) || parsed.plans.remove(&id).is_some() {
                doubtful.insert(id);
                break 'bad "repeated_plan";
            }
            let row = PlanRow { name: v["plan_name"].clone(), carrier: v["carrier"].clone(), kind, premium };
            parsed.plans.insert(id, row);
            return;
        };
        parsed.bad("plans", reason, line);
    });
    let mut regions: HashMap<String, Vec<String>> = HashMap::new();
    let mut bad_regions = BTreeSet::new();
    if let Some(file) = &files.regions {
        each_row(&mut parsed, "regions", &file.text, REGION_HEADERS, &[], |parsed, line, v| {
            let code = v["region_code"].clone();
            if code.is_empty() {
                parsed.bad("regions", "region", line);
            } else if !county(&v["county_fips"]) {
                parsed.bad("regions", "county", line);
                bad_regions.insert(code);
            } else {
                regions.entry(code).or_default().push(v["county_fips"].clone());
            }
        });
    }
    each_row(&mut parsed, "areas", &files.areas.text, AREA_HEADERS, &["region_code"], |parsed, line, v| {
        let Some(id) = id_of(v) else { return parsed.bad("areas", "plan_id", line) };
        if !parsed.plans.contains_key(&id) {
            return parsed.bad("areas", "plan_not_listed", line);
        }
        let region = v.get("region_code").map(String::as_str).unwrap_or_default();
        let counties = match (v["county_fips"].as_str(), region) {
            ("", "") => Err("county"),
            ("", code) if bad_regions.contains(code) => Err("region"),
            ("", code) => regions.get(code).cloned().ok_or("region"),
            (code, "") if county(code) => Ok(vec![code.to_owned()]),
            (_, "") => Err("county"),
            _ => Err("county_and_region"),
        };
        match counties {
            Ok(counties) => parsed.areas.extend(counties.into_iter().map(|c| (id.clone(), c))),
            Err(reason) => {
                parsed.bad("areas", reason, line);
                parsed.tainted.insert(id);
            }
        }
    });
    // A partly read service area would call a plan not available where it may be sold.
    let tainted = std::mem::take(&mut parsed.tainted);
    parsed.areas.retain(|(id, _)| !tainted.contains(id));
    Ok(parsed)
}

fn preview_of(db: &Connection, parsed: &Parsed, year: i64) -> Result<Preview> {
    let with_area: BTreeSet<&Id> = parsed.areas.iter().map(|(id, _)| id).collect();
    Ok(Preview {
        missing: parsed
            .missing
            .iter()
            .map(|m| Missing { file: m.file, headers: m.headers.clone() })
            .collect(),
        plans: parsed.plans.len(),
        areas: parsed.areas.len(),
        counties: parsed.areas.iter().map(|(_, c)| c).collect::<BTreeSet<_>>().len(),
        plans_without_area: parsed.plans.len() - with_area.len(),
        problems: parsed
            .problems
            .iter()
            .map(|((file, reason), (count, lines))| Problem {
                file,
                reason,
                count: *count,
                lines: lines.clone(),
            })
            .collect(),
        replaces: super::count(db, "SELECT count(*) FROM cms_plan WHERE plan_year = ?1", [year])?,
        ready: parsed.ready(),
    })
}

pub fn preview(db: &Connection, files: &Files, year: i64) -> Result<Preview> {
    preview_of(db, &parse(files, year)?, year)
}

/// Swaps one year's dataset in a single transaction. Any failure leaves the earlier one complete.
pub fn import(db: &mut Connection, files: &Files, year: i64, release: Option<String>) -> Result<Preview> {
    let parsed = parse(files, year)?;
    if !parsed.ready() {
        return invalid("files", Reason::Format);
    }
    let mut fields = row! { "release" => release };
    super::text(&mut fields, "release", 100, false)?;
    let names = [Some(&files.plans), Some(&files.areas), files.regions.as_ref()];
    let source = names.iter().flatten().map(|f| f.name.trim()).collect::<Vec<_>>().join(", ");
    if source.chars().count() > 500 {
        return invalid("files", Reason::TooLong);
    }
    let tx = db.transaction()?;
    let summary = preview_of(&tx, &parsed, year)?;
    tx.execute("DELETE FROM cms_dataset WHERE plan_year = ?1", [year])?;
    tx.execute(
        "INSERT INTO cms_dataset (plan_year, source, release, imported_at) VALUES (?1, ?2, ?3, ?4)",
        (year, source, fields["release"].as_str(), now() as i64),
    )?;
    {
        let mut add = tx.prepare("INSERT INTO cms_plan VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
        for ((c, p, s), row) in &parsed.plans {
            add.execute((year, c, p, s, &row.name, &row.carrier, row.kind, row.premium))?;
        }
        let mut add = tx.prepare("INSERT INTO cms_area VALUES (?1, ?2, ?3, ?4, ?5)")?;
        for ((c, p, s), county) in &parsed.areas {
            add.execute((year, c, p, s, county))?;
        }
    }
    tx.commit()?;
    Ok(summary)
}

/// CMS plans of a year, only those sold in the customer's county when a customer is given.
pub fn find(db: &Connection, year: i64, customer: Option<&str>, text: &str) -> Result<Vec<Row>> {
    let county = match customer {
        Some(id) => match live(db, "customer", id)?["county_fips"].as_str() {
            Some(county) => Some(county.to_owned()),
            None => return invalid("county_fips", Reason::Required),
        },
        None => None,
    };
    let mut found = rows(
        db,
        r"SELECT p.* FROM cms_plan p WHERE p.plan_year = ?1
            AND (?2 IS NULL OR EXISTS (SELECT 1 FROM cms_area a WHERE a.plan_year = p.plan_year
                AND a.contract = p.contract AND a.plan = p.plan AND a.segment = p.segment AND a.county_fips = ?2))
            AND (p.name LIKE ?3 ESCAPE '\' OR p.carrier LIKE ?3 ESCAPE '\'
                OR p.contract || '-' || p.plan || '-' || p.segment LIKE ?3 ESCAPE '\')
          ORDER BY p.carrier, p.name, p.contract, p.plan, p.segment LIMIT 300",
        (year, county, super::like(text)),
    )?;
    let catalog = rows(db, "SELECT * FROM plan WHERE deleted_at IS NULL AND plan_year = ?1", [year])?;
    for row in &mut found {
        let own = catalog.iter().find(|p| same_plan(db, p, row));
        let id = own.map(|p| p["id"].clone()).unwrap_or(Value::Null);
        row.insert("catalog_id".into(), id);
    }
    Ok(found)
}

pub(super) fn kind_type(kind: &Value) -> &'static str {
    if kind == "drug" { "pt-drug" } else { "pt-advantage" }
}

/// Whether a catalog plan is this CMS plan. A catalog plan without a segment matches a plan's only segment.
fn same_plan(db: &Connection, own: &Row, cms: &Row) -> bool {
    let part = |field: &str| own[field].as_str().unwrap_or_default();
    if own["plan_type_id"] != kind_type(&cms["kind"])
        || contract(part("cms_contract")).as_deref() != cms["contract"].as_str()
        || three_digits(part("cms_plan")).as_deref() != cms["plan"].as_str()
    {
        return false;
    }
    match own["cms_segment"].as_str() {
        Some(segment) => three_digits(segment).as_deref() == cms["segment"].as_str(),
        None => {
            super::count(
                db,
                "SELECT count(*) FROM cms_plan WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3",
                (cms["plan_year"].as_i64(), cms["contract"].as_str(), cms["plan"].as_str()),
            ) == Ok(1)
        }
    }
}

fn one(db: &Connection, year: i64, id: &Id) -> Result<Row> {
    rows(
        db,
        "SELECT * FROM cms_plan WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3 AND segment = ?4",
        (year, &id.0, &id.1, &id.2),
    )?
    .pop()
    .ok_or(AppError::NotFound)
}

/// What differs between a CMS plan and the one already in the catalog. Nothing is changed.
pub fn compare(db: &Connection, year: i64, id: &Id) -> Result<Value> {
    let cms = one(db, year, id)?;
    let own = rows(db, "SELECT * FROM plan WHERE deleted_at IS NULL AND plan_year = ?1", [year])?
        .into_iter()
        .find(|p| same_plan(db, p, &cms));
    let differences: Vec<Value> = match &own {
        Some(own) => ["name", "carrier", "premium"]
            .iter()
            .filter(|f| own[**f] != cms[**f])
            .map(|f| json!({ "field": f, "own": own[*f], "cms": cms[*f] }))
            .collect(),
        None => vec![],
    };
    Ok(json!({ "cms": cms, "existing": own, "differences": differences }))
}

/// The catalog plan that is this CMS plan, unchanged, or a new one added in `batch` with commission and
/// residual unknown. True when it was added.
/// The live catalog plans a CMS plan of `year` can be: those of the year, and those with no year, as the
/// sale form lists them.
fn own_plans(db: &Connection, year: i64) -> Result<Vec<Row>> {
    rows(db, "SELECT * FROM plan WHERE deleted_at IS NULL AND (plan_year = ?1 OR plan_year IS NULL)", [year])
}

/// The catalog plan that is this CMS plan. One that can still be sold wins over a retired one, and one of
/// the year wins over one with no year.
fn own_match<'a>(db: &Connection, own: &'a [Row], cms: &Row) -> Option<&'a Row> {
    let day = super::today();
    own.iter()
        .filter(|p| same_plan(db, p, cms))
        .min_by_key(|p| (plans::retired(p, day), p["plan_year"].is_null()))
}

/// The catalog plan a new policy can use for this CMS plan, added when it is not there. A match that is
/// retired is refused, because the sale form can't choose it.
fn plan_for_sale(batch: &Batch, year: i64, id: &Id) -> Result<(String, bool)> {
    let (plan, added) = catalog_plan(batch, year, id)?;
    if !added && plans::retired(&live(&batch.tx, "plan", &plan)?, super::today()) {
        return invalid("plan", Reason::NotAllowed);
    }
    Ok((plan, added))
}

pub(super) fn catalog_plan(batch: &Batch, year: i64, id: &Id) -> Result<(String, bool)> {
    let cms = one(&batch.tx, year, id)?;
    let own = own_plans(&batch.tx, year)?;
    if let Some(found) = own_match(&batch.tx, &own, &cms) {
        return Ok((found["id"].as_str().ok_or(AppError::Storage)?.to_owned(), false));
    }
    let plan = batch.create(
        "plan",
        row! {
            "name" => cms["name"], "carrier" => cms["carrier"], "plan_type_id" => kind_type(&cms["kind"]),
            "plan_year" => year, "cms_contract" => id.0, "cms_plan" => id.1, "cms_segment" => id.2,
            "premium" => cms["premium"],
        },
    )?;
    Ok((plan, true))
}

/// Adds a CMS plan to the catalog. Commission and residual stay unknown.
pub fn add(db: &mut Connection, year: i64, id: &Id) -> Result<Receipt> {
    let batch = Batch::begin(db, "Add plan from CMS data")?;
    match catalog_plan(&batch, year, id)? {
        (plan, true) => batch.commit(Some(plan)),
        (_, false) => Err(AppError::Conflict),
    }
}

/// Adds several plans as one action. Plans already in the catalog are left as they are.
pub fn add_many(db: &mut Connection, year: i64, ids: &[Id]) -> Result<Receipt> {
    if ids.is_empty() || ids.len() > 1_000 {
        return invalid("record", Reason::NotAllowed);
    }
    let batch = Batch::begin(db, "Add plans from CMS data")?;
    let mut added = 0;
    for id in ids {
        added += usize::from(catalog_plan(&batch, year, id)?.1);
    }
    if added == 0 {
        return Err(AppError::Conflict);
    }
    batch.commit(None)
}

/// Copies only the chosen fields from CMS data onto a catalog plan.
pub fn apply(
    db: &mut Connection,
    plan: &str,
    year: i64,
    id: &Id,
    fields: &[String],
    expected: i64,
) -> Result<Receipt> {
    let cms = one(db, year, id)?;
    let own = live(db, "plan", plan)?;
    if own["plan_year"] != year || !same_plan(db, &own, &cms) {
        return invalid("plan", Reason::NotAllowed);
    }
    let mut patch = Row::new();
    for field in fields {
        if !["name", "carrier", "premium"].contains(&field.as_str()) {
            return invalid("fields", Reason::NotAllowed);
        }
        patch.insert(field.clone(), cms[field].clone());
    }
    plans::save(db, Some(plan.to_owned()), patch, Some(expected), true)
}

#[tauri::command]
pub async fn cms_preview(shared: App<'_>, files: Files, year: i64) -> Result<Preview> {
    read(&shared, move |db| preview(db, &files, year)).await
}

#[tauri::command]
pub async fn cms_import(
    shared: App<'_>,
    files: Files,
    year: i64,
    release: Option<String>,
) -> Result<Preview> {
    write(&shared, move |db| import(db, &files, year, release)).await
}

#[tauri::command]
pub async fn cms_find(
    shared: App<'_>,
    year: i64,
    customer: Option<String>,
    text: String,
) -> Result<Vec<Row>> {
    read(&shared, move |db| find(db, year, customer.as_deref(), &text)).await
}

#[tauri::command]
pub async fn cms_compare(shared: App<'_>, year: i64, id: Id) -> Result<Value> {
    read(&shared, move |db| compare(db, year, &id)).await
}

#[tauri::command]
pub async fn cms_add(shared: App<'_>, year: i64, id: Id) -> Result<Receipt> {
    write(&shared, move |db| add(db, year, &id)).await
}

#[tauri::command]
pub async fn cms_add_many(shared: App<'_>, year: i64, ids: Vec<Id>) -> Result<Receipt> {
    write(&shared, move |db| add_many(db, year, &ids)).await
}

#[tauri::command]
pub async fn cms_apply(
    shared: App<'_>,
    plan: String,
    year: i64,
    id: Id,
    fields: Vec<String>,
    expected: i64,
) -> Result<Receipt> {
    write(&shared, move |db| apply(db, &plan, year, &id, &fields, expected)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::matching::match_plan, records::today, vault::db::memory};

    const PLANS: &str = "plan_year,contract_id,plan_id,segment_id,plan_name,carrier,kind,monthly_premium\n\
        2027,H0001,014,0,\"Example, Advantage\",Example Health,advantage,$0.00\n\
        2027,S0001,1,000,Example Rx,Example Health,drug,18.4\n";
    const AREAS: &str = "contract_id,plan_id,segment_id,county_fips,region_code\n\
        H0001,14,000,39165,\nS0001,001,000,,25\n";
    const REGIONS: &str = "region_code,county_fips\n25,39165\n25,39061\n";

    fn files(plans: &str, areas: &str, regions: Option<&str>) -> Files {
        let file = |name: &str, text: &str| Picked { name: name.into(), text: text.into() };
        Files {
            plans: file("plans.csv", plans),
            areas: file("areas.csv", areas),
            regions: regions.map(|r| file("regions.csv", r)),
        }
    }

    fn id(c: &str, p: &str, s: &str) -> Id {
        (c.into(), p.into(), s.into())
    }

    fn loaded() -> Connection {
        let mut db = memory();
        import(&mut db, &files(PLANS, AREAS, Some(REGIONS)), 2027, Some(" October ".into())).unwrap();
        db
    }

    #[test]
    fn preview_counts_and_changes_nothing_until_import() {
        let mut db = memory();
        let good = files(PLANS, AREAS, Some(REGIONS));
        let p = preview(&db, &good, 2027).unwrap();
        assert!(p.ready && p.missing.is_empty() && p.problems.is_empty());
        assert_eq!((p.plans, p.areas, p.counties, p.replaces), (2, 3, 2, 0));
        assert_eq!(super::super::count(&db, "SELECT count(*) FROM cms_plan", []).unwrap(), 0);
        import(&mut db, &good, 2027, Some(" October ".into())).unwrap();
        let set = crate::records::matching::dataset(&db, 2027, today()).unwrap().unwrap();
        assert_eq!(set.source, "plans.csv, areas.csv, regions.csv");
        assert_eq!(set.release.as_deref(), Some("October"));
        assert_eq!(set.imported_on, today().to_string());
        let plan = one(&db, 2027, &id("S0001", "001", "000")).unwrap();
        assert_eq!((plan["premium"].as_i64(), plan["kind"].as_str()), (Some(1840), Some("drug")));
        assert_eq!(preview(&db, &good, 2027).unwrap().replaces, 2);
    }

    #[test]
    fn region_counties_are_used_for_a_drug_plan() {
        let db = loaded();
        let plan = row! { "plan_type_id" => "pt-drug", "plan_year" => 2027, "cms_contract" => "S0001",
        "cms_plan" => "001", "cms_segment" => "000" };
        let state = |county| match_plan(&db, &plan, Some(county), today()).unwrap().state;
        assert_eq!((state("39061"), state("21227")), ("available", "not_available"));
    }

    #[test]
    fn missing_headers_are_named_and_the_old_dataset_stays() {
        let mut db = loaded();
        let raw = files("Contract ID,Plan Name\nH0001,A\n", "contract_id,plan_id,county_fips\n", None);
        let p = preview(&db, &raw, 2027).unwrap();
        assert!(!p.ready);
        assert_eq!(p.missing[1], Missing { file: "areas", headers: vec!["segment_id".into()] });
        assert!(p.missing[0].headers.contains(&"contract_id".to_owned()));
        assert!(import(&mut db, &raw, 2027, None).is_err());
        assert!(import(&mut db, &files("", "", None), 2027, None).is_err());
        assert!(one(&db, 2027, &id("H0001", "014", "000")).is_ok());
    }

    #[test]
    fn interrupted_import_keeps_the_complete_dataset() {
        let mut db = loaded();
        db.execute_batch(
            "CREATE TEMP TRIGGER stop BEFORE INSERT ON cms_area WHEN NEW.county_fips = '39061'
             BEGIN SELECT RAISE(ABORT, 'x'); END;",
        )
        .unwrap();
        assert!(import(&mut db, &files(PLANS, AREAS, Some(REGIONS)), 2027, None).is_err());
        assert_eq!(super::super::count(&db, "SELECT count(*) FROM cms_area", []).unwrap(), 3);
        let set = crate::records::matching::dataset(&db, 2027, today()).unwrap().unwrap();
        assert_eq!(set.release.as_deref(), Some("October"));
    }

    #[test]
    fn bad_rows_are_counted_by_reason() {
        let plans = format!(
            "{PLANS}2026,H0001,015,000,Old,C,advantage,1\n2027,X1,015,000,A,C,advantage,1\n\
             2027,H0001,016,000,A,C,other,1\n2027,H0001,017,000,A,C,drug,-1\n2027,H0001,018,000,A,C,drug,abc\n\
             2027,H0001,019,000,,C,drug,1\n2027,H0001\n2027,H0002,001,000,A,C,drug,1\n2027,H0002,1,0,B,C,drug,2\n"
        );
        let areas = format!("{AREAS}H0001,014,000,39000,\nH0009,001,000,39165,\nS0001,001,000,39165,25\n");
        let db = memory();
        let p = preview(&db, &files(&plans, &areas, Some(REGIONS)), 2027).unwrap();
        let count = |file, reason| {
            p.problems.iter().find(|x| x.file == file && x.reason == reason).map_or(0, |x| x.count)
        };
        for (file, reason, n) in [
            ("plans", "other_year", 1),
            ("plans", "plan_id", 1),
            ("plans", "kind", 1),
            ("plans", "premium", 2),
            ("plans", "empty_name", 1),
            ("plans", "column_count", 1),
            ("plans", "repeated_plan", 1),
            ("areas", "county", 1),
            ("areas", "plan_not_listed", 1),
            ("areas", "county_and_region", 1),
        ] {
            assert_eq!(count(file, reason), n, "{file} {reason}");
        }
        assert_eq!(
            (p.plans, p.plans_without_area),
            (2, 2),
            "a plan with one bad area row has no area at all"
        );
        assert!(!p.ready);
        let region = preview(&db, &files(PLANS, AREAS, None), 2027).unwrap();
        assert_eq!(region.problems[0].reason, "region");
        assert_eq!(region.plans_without_area, 1);
    }

    #[test]
    fn amounts_are_exact_cents() {
        assert_eq!(dollars("18.4"), Some(Some(1840)));
        assert_eq!(dollars("$1,234.05"), Some(Some(123_405)));
        assert_eq!(dollars("0"), Some(Some(0)));
        assert_eq!(dollars(" "), Some(None));
        for bad in ["-1", "1.234", "abc", "1e3", ".5"] {
            assert_eq!(dollars(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_plan_added_from_cms_has_unknown_commission() {
        let mut db = loaded();
        let key = id("H0001", "014", "000");
        let plan = add(&mut db, 2027, &key).unwrap().id.unwrap();
        let row = live(&db, "plan", &plan).unwrap();
        assert!(row["default_commission"].is_null() && row["default_residual"].is_null());
        assert_eq!((row["premium"].as_i64(), row["plan_type_id"].as_str()), (Some(0), Some("pt-advantage")));
        assert_eq!(add(&mut db, 2027, &key).unwrap_err(), AppError::Conflict);
    }

    #[test]
    fn several_plans_are_added_as_one_undo() {
        let mut db = loaded();
        let (ma, rx) = (id("H0001", "014", "000"), id("S0001", "001", "000"));
        add(&mut db, 2027, &ma).unwrap();
        let receipt = add_many(&mut db, 2027, &[ma.clone(), rx.clone()]).unwrap();
        let plans = |db: &Connection| {
            super::super::count(db, "SELECT count(*) FROM plan WHERE deleted_at IS NULL", []).unwrap()
        };
        assert_eq!(plans(&db), 2);
        assert_eq!(add_many(&mut db, 2027, &[ma, rx]).unwrap_err(), AppError::Conflict);
        crate::records::undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(plans(&db), 1);
        assert!(add_many(&mut db, 2027, &[]).is_err());
    }

    #[test]
    fn local_edits_stay_and_only_chosen_fields_are_applied() {
        let mut db = loaded();
        let key = id("H0001", "014", "000");
        let plan = add(&mut db, 2027, &key).unwrap().id.unwrap();
        plans::save(&mut db, Some(plan.clone()), row! { "name" => "Mine", "premium" => 900 }, None, false)
            .unwrap();
        let seen = compare(&db, 2027, &key).unwrap();
        let fields: Vec<_> =
            seen["differences"].as_array().unwrap().iter().map(|d| d["field"].as_str().unwrap()).collect();
        assert_eq!(fields, ["name", "premium"]);
        apply(&mut db, &plan, 2027, &key, &["premium".into()], 2).unwrap();
        let row = live(&db, "plan", &plan).unwrap();
        assert_eq!((row["name"].as_str(), row["premium"].as_i64()), (Some("Mine"), Some(0)));
        assert!(apply(&mut db, &plan, 2027, &key, &["default_commission".into()], 3).is_err());
    }

    #[test]
    fn finds_plans_for_the_county_and_marks_those_in_the_catalog() {
        let mut db = loaded();
        add(&mut db, 2027, &id("H0001", "014", "000")).unwrap();
        let mut customer = |county: Option<&str>| {
            let patch = row! { "name" => "Ann", "county_fips" => county };
            crate::records::customers::save(&mut db, None, patch, None, None).unwrap().id.unwrap()
        };
        let (warren, hamilton, none) = (customer(Some("39165")), customer(Some("39061")), customer(None));
        let found = find(&db, 2027, Some(&warren), "").unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found.iter().filter(|r| !r["catalog_id"].is_null()).count(), 1);
        assert_eq!(find(&db, 2027, Some(&hamilton), "").unwrap().len(), 1);
        assert!(find(&db, 2027, Some(&none), "").is_err());
        assert_eq!(find(&db, 2027, None, "h0001-014").unwrap().len(), 1);
    }
}
