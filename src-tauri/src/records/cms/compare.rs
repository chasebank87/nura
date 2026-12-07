//! Compares the stored CMS plans sold in one county, and records the plan the agent chooses for a
//! customer. Every value comes from a stored figure with its file and columns. Nothing is estimated.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{
    Id,
    figures::{FIGURES, Scope},
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    records::{Batch, Row, counties, live, matching, plans, rows, settings, today},
    row,
};

/// The most plans shown side by side.
pub const MOST: usize = 4;
/// The activity type comparisons are logged with, here and from Nura's comparison card.
pub const ACTIVITY_TYPE: &str = "at-plan-comparison";
pub const ACTIVITY_NAME: &str = "Plan comparison";

/// The groups of the comparison, in order, each with its figures.
const GROUPS: &[(&str, &str, &[&str])] = &[
    (
        "costs",
        "Costs",
        &[
            "premium_total",
            "premium_c",
            "premium_d",
            "part_b_reduction",
            "deductible",
            "moop_in",
            "moop_combined",
            "moop_out",
        ],
    ),
    ("doctor_visits", "Doctor visits", &["copay_pcp", "copay_specialist", "copay_emergency", "copay_urgent"]),
    ("hospital", "Hospital", &["hospital_stay"]),
    (
        "drugs",
        "Drugs",
        &["drugs", "part_d_deductible", "drug_deductible", "tier_1", "tier_2", "tier_3", "tier_4", "tier_5"],
    ),
    ("extras", "Extras", &["dental_max", "eyewear", "hearing_aids", "otc", "fitness"]),
    ("ratings", "Ratings", &["stars_overall", "stars_c", "stars_d"]),
];

/// Rows where a lower value costs the customer less. Allowances and ratings are not among them.
const COSTS: &[&str] = &[
    "premium_total",
    "premium_c",
    "premium_d",
    "deductible",
    "moop_in",
    "moop_combined",
    "moop_out",
    "copay_pcp",
    "copay_specialist",
    "copay_emergency",
    "copay_urgent",
    "hospital_stay",
    "part_d_deductible",
    "drug_deductible",
    "tier_1",
    "tier_2",
    "tier_3",
    "tier_4",
    "tier_5",
];

const LABELS: &[(&str, &str)] = &[
    ("premium_total", "Total monthly premium"),
    ("premium_c", "Part C premium"),
    ("premium_d", "Part D premium"),
    ("part_b_reduction", "Part B premium reduction"),
    ("deductible", "Medical deductible"),
    ("moop_in", "In-network out-of-pocket maximum"),
    ("moop_combined", "Combined out-of-pocket maximum"),
    ("moop_out", "Out-of-network out-of-pocket maximum"),
    ("copay_pcp", "Primary care visit"),
    ("copay_specialist", "Specialist visit"),
    ("copay_emergency", "Emergency room"),
    ("copay_urgent", "Urgent care"),
    ("hospital_stay", "Hospital stay"),
    ("drugs", "Drug coverage"),
    ("part_d_deductible", "Part D deductible"),
    ("drug_deductible", "Drug deductible"),
    ("tier_1", "Drug tier 1"),
    ("tier_2", "Drug tier 2"),
    ("tier_3", "Drug tier 3"),
    ("tier_4", "Drug tier 4"),
    ("tier_5", "Drug tier 5"),
    ("dental_max", "Dental yearly maximum"),
    ("eyewear", "Eyewear allowance"),
    ("hearing_aids", "Hearing aids"),
    ("otc", "Over-the-counter allowance"),
    ("fitness", "Fitness"),
    ("stars_overall", "Overall star rating"),
    ("stars_c", "Part C star rating"),
    ("stars_d", "Part D star rating"),
];

fn label(figure: &str) -> &'static str {
    LABELS.iter().find(|(k, _)| *k == figure).map_or("Figure", |(_, l)| l)
}

/// One stored figure of one plan, with the text the comparison shows for it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub kind: String,
    pub low: Option<i64>,
    pub high: Option<i64>,
    pub per: Option<String>,
    pub days: Option<String>,
    /// Why it is unknown, or what else to know about it.
    pub note: Option<String>,
    /// The file and columns it came from. None when nothing was stored for it.
    pub file: Option<String>,
    pub columns: Option<String>,
    pub text: String,
}

impl Cell {
    fn unknown(note: &str) -> Self {
        let mut cell = Self {
            kind: "unknown".into(),
            low: None,
            high: None,
            per: None,
            days: None,
            note: Some(note.into()),
            file: None,
            columns: None,
            text: String::new(),
        };
        cell.text = text(&cell);
        cell
    }

    /// The same value, whatever file it came from.
    fn same_as(&self, other: &Self) -> bool {
        (&self.kind, self.low, self.high, &self.per, &self.days, &self.note)
            == (&other.kind, other.low, other.high, &other.per, &other.days, &other.note)
    }
}

/// Cents as dollars, such as `$1,234.50`.
fn dollars(cents: i64) -> String {
    let whole = (cents.abs() / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{}${grouped}.{:02}", if cents < 0 { "-" } else { "" }, cents.abs() % 100)
}

/// Hundredths of a percent, such as `20%` or `12.5%`.
fn percent(hundredths: i64) -> String {
    let whole = hundredths / 100;
    match hundredths % 100 {
        0 => format!("{whole}%"),
        part if part % 10 == 0 => format!("{whole}.{}%", part / 10),
        part => format!("{whole}.{part:02}%"),
    }
}

fn per_text(per: Option<&str>) -> &'static str {
    match per {
        Some("day") => " a day",
        Some("stay") => " a stay",
        Some("month") => " a month",
        Some("3_months") => " every 3 months",
        Some("6_months") => " every 6 months",
        Some("year") => " a year",
        Some("2_years") => " every 2 years",
        Some("3_years") => " every 3 years",
        _ => "",
    }
}

/// What the comparison shows for a value. The note of an unknown value is shown apart from it.
pub fn text(cell: &Cell) -> String {
    let note = cell.note.as_deref();
    let low = cell.low.unwrap_or_default();
    let high = cell.high.unwrap_or_default();
    let mut out = match cell.kind.as_str() {
        "amount" => dollars(low),
        "amount_range" => format!("{} to {}", dollars(low), dollars(high)),
        "percent" => percent(low),
        "percent_range" => format!("{} to {}", percent(low), percent(high)),
        "yes" if note == Some("no_limit") => "Yes, no limit".into(),
        "yes" => "Yes".into(),
        "no" => "No".into(),
        "none" if note == Some("no_limit") => "No limit".into(),
        "none" if note == Some("not_applicable") => "Not applicable".into(),
        "none" if note == Some("no_out_of_network") => "No out-of-network coverage".into(),
        "none" => "None".into(),
        "not_covered" => "Not covered".into(),
        "stars" if low % 10 == 0 => format!("{} stars", low / 10),
        "stars" => format!("{}.{} stars", low / 10, low % 10),
        _ => return "Unknown".into(),
    };
    if matches!(cell.kind.as_str(), "amount" | "amount_range" | "percent" | "percent_range") {
        out.push_str(per_text(cell.per.as_deref()));
        if let Some(days) = &cell.days {
            out.push_str(&format!(", days {days}"));
        }
    }
    out.push_str(match note {
        Some("and_coinsurance") => " plus coinsurance",
        Some("varies_by_hospital") => ", varies by hospital",
        Some("standard_retail") => " at a standard pharmacy",
        Some("comprehensive") => " for comprehensive care",
        Some("comprehensive_separate") => " for preventive care, comprehensive is separate",
        Some("with_eye_exams") => ", shared with eye exams",
        Some("separate_limits") => ", with separate limits",
        Some("per_ear") => " per ear",
        Some("no_cost_share") => ", no copay or coinsurance",
        Some("no_deductible") => ", no deductible",
        Some("shared_with_other_benefits") => ", shared with other benefits",
        _ => "",
    });
    out
}

/// What the agent narrows the list by. A plan whose value is unknown is never removed by a value filter.
#[derive(Deserialize, Debug, Default, Clone)]
#[serde(default)]
pub struct Filters {
    pub plan_type: Option<String>,
    pub drugs: Option<bool>,
    pub carrier: Option<String>,
    /// In cents.
    pub max_premium: Option<i64>,
    /// In cents.
    pub max_moop: Option<i64>,
    /// In tenths of a star.
    pub min_stars: Option<i64>,
    pub show_snp: bool,
    pub sort: Sort,
}

#[derive(Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Premium,
    Moop,
    Stars,
}

#[derive(Serialize, Debug, Clone)]
pub struct Listed {
    pub contract: String,
    pub plan: String,
    pub segment: String,
    pub name: String,
    pub carrier: String,
    /// `advantage` or `drug`.
    pub kind: String,
    /// As CMS writes it, such as `HMO` or `Local PPO`. None for Nura's own CSV layout.
    pub plan_type: Option<String>,
    pub snp_type: Option<String>,
    pub drugs: Option<bool>,
    pub pbp: bool,
    pub premium: Cell,
    pub moop: Cell,
    pub stars: Cell,
    pub catalog_id: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Listing {
    pub year: i64,
    /// The county the list is for.
    pub county: Option<String>,
    pub county_name: Option<String>,
    /// The customer has no county, so one has to be picked from `candidates` or the full list.
    pub needs_county: bool,
    /// The counties the customer's ZIP can be in. None is picked for the agent.
    pub candidates: Vec<String>,
    pub dataset: Option<matching::Dataset>,
    /// Whether the opt-in download is on, so an empty year can offer it.
    pub download: bool,
    pub plans: Vec<Listed>,
    /// Every plan sold in the county, before filters.
    pub total: usize,
    /// Special Needs Plans that pass the other filters but are hidden.
    pub hidden_snp: usize,
    pub types: Vec<String>,
    pub carriers: Vec<String>,
}

struct Plan {
    id: Id,
    name: String,
    carrier: String,
    kind: String,
    premium: Option<i64>,
    detail: Option<(String, Option<String>, Option<bool>, bool)>,
}

/// A county in words, such as "Hamilton County, OH", or its code when the list doesn't have it.
pub fn county_text(fips: &str) -> String {
    counties::find(fips).map_or_else(|| format!("county {fips}"), |(name, state)| format!("{name}, {state}"))
}

fn plan(db: &Connection, year: i64, id: &Id) -> Result<Plan> {
    db.query_row(
        "SELECT p.name, p.carrier, p.kind, p.premium, d.plan_type, d.snp_type, d.drugs, d.pbp
         FROM cms_plan p LEFT JOIN cms_plan_detail d ON d.plan_year = p.plan_year AND d.contract = p.contract
            AND d.plan = p.plan AND d.segment = p.segment
         WHERE p.plan_year = ?1 AND p.contract = ?2 AND p.plan = ?3 AND p.segment = ?4",
        (year, &id.0, &id.1, &id.2),
        |r| {
            let plan_type: Option<String> = r.get(4)?;
            Ok(Plan {
                id: id.clone(),
                name: r.get(0)?,
                carrier: r.get(1)?,
                kind: r.get(2)?,
                premium: r.get(3)?,
                detail: match plan_type {
                    Some(t) => Some((t, r.get(5)?, r.get(6)?, r.get(7)?)),
                    None => None,
                },
            })
        },
    )
    .optional()?
    .ok_or(AppError::NotFound)
}

/// The figure of one plan. A plan from Nura's own CSV layout has only its premium.
fn cell(db: &Connection, year: i64, plan: &Plan, source: &str, figure: &str) -> Result<Cell> {
    let (c, p, s) = &plan.id;
    let stored = db
        .prepare_cached(
            "SELECT kind, low, high, per, days, note, source_file, source_columns FROM cms_figure
             WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3 AND segment = ?4 AND figure = ?5",
        )?
        .query_row((year, c, p, s, figure), |r| {
            Ok(Cell {
                kind: r.get(0)?,
                low: r.get(1)?,
                high: r.get(2)?,
                per: r.get(3)?,
                days: r.get(4)?,
                note: r.get(5)?,
                file: r.get(6)?,
                columns: r.get(7)?,
                text: String::new(),
            })
        })
        .optional()?;
    let mut found = match stored {
        Some(found) => found,
        None if plan.detail.is_none() && figure == "premium_total" => {
            let file = source.split(", ").next().unwrap_or(source).to_owned();
            let mut cell = match plan.premium {
                Some(cents) => {
                    Cell { kind: "amount".into(), low: Some(cents), note: None, ..Cell::unknown("") }
                }
                None => Cell::unknown("empty"),
            };
            cell.file = Some(file);
            cell.columns = Some("monthly_premium".into());
            cell
        }
        None if plan.detail.is_none() => Cell::unknown("csv_only"),
        None => {
            let medical = FIGURES.iter().any(|f| f.key == figure && f.scope == Scope::Medical);
            Cell::unknown(if medical && plan.kind == "drug" { "drug_plan" } else { "not_stored" })
        }
    };
    found.text = text(&found);
    Ok(found)
}

/// The live catalog plans of a year, read once for a whole list.
fn catalog(db: &Connection, year: i64) -> Result<Vec<Row>> {
    super::own_plans(db, year)
}

fn catalog_id(db: &Connection, own: &[Row], year: i64, id: &Id) -> Result<Option<String>> {
    let cms = super::one(db, year, id)?;
    Ok(super::own_match(db, own, &cms).and_then(|p| p["id"].as_str().map(str::to_owned)))
}

fn source(db: &Connection, year: i64) -> Result<String> {
    Ok(db
        .query_row("SELECT source FROM cms_dataset WHERE plan_year = ?1", [year], |r| r.get(0))
        .optional()?
        .unwrap_or_default())
}

/// A value filter keeps a plan whose value is unknown or does not apply. A plan with no limit at all
/// is never under a limit.
fn at_most(cell: &Cell, limit: Option<i64>) -> bool {
    match (limit, cell.kind.as_str()) {
        (Some(limit), "amount" | "amount_range") => cell.low.is_some_and(|low| low <= limit),
        (Some(_), "none") => cell.note.as_deref() != Some("no_limit"),
        _ => true,
    }
}

/// Known values first, in order. Values that do not apply come next, and unknown ones last.
fn sort_key(cell: &Cell, high_first: bool) -> (u8, i64) {
    match cell.kind.as_str() {
        "amount" | "amount_range" | "stars" => {
            let low = cell.low.unwrap_or_default();
            (0, if high_first { -low } else { low })
        }
        "unknown" => (2, 0),
        _ => (1, 0),
    }
}

/// The plans sold in a county for a year. A customer's own county wins over `county`.
pub fn list(
    db: &Connection,
    year: i64,
    customer: Option<&str>,
    county: Option<&str>,
    filters: &Filters,
) -> Result<Listing> {
    let dataset = matching::dataset(db, year, today())?;
    let download = settings::get(db, "cms_download")?.as_deref() == Some("1");
    let mut listing = Listing {
        year,
        county: None,
        county_name: None,
        needs_county: false,
        candidates: vec![],
        dataset,
        download,
        plans: vec![],
        total: 0,
        hidden_snp: 0,
        types: vec![],
        carriers: vec![],
    };
    let own = match customer {
        Some(id) => {
            let person = live(db, "customer", id)?;
            match person["county_fips"].as_str() {
                Some(fips) => Some(fips.to_owned()),
                None => {
                    let zip = person["zip"].as_str().unwrap_or_default();
                    listing.candidates = counties::candidates(zip).iter().map(|c| (*c).to_owned()).collect();
                    None
                }
            }
        }
        None => None,
    };
    let Some(fips) = own.or_else(|| county.map(str::to_owned)).filter(|c| super::county(c)) else {
        listing.needs_county = true;
        return Ok(listing);
    };
    listing.county_name = Some(county_text(&fips));
    listing.county = Some(fips.clone());
    if listing.dataset.is_none() {
        return Ok(listing);
    }
    let source = source(db, year)?;
    let own_plans = catalog(db, year)?;
    let ids: Vec<Id> = db
        .prepare_cached(
            "SELECT contract, plan, segment FROM cms_area WHERE plan_year = ?1 AND county_fips = ?2
             ORDER BY contract, plan, segment",
        )?
        .query_map((year, &fips), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut types = BTreeSet::new();
    let mut carriers = BTreeSet::new();
    let mut shown = vec![];
    for id in ids {
        let found = plan(db, year, &id)?;
        let (plan_type, snp_type, drugs, pbp) = match &found.detail {
            Some((t, snp, drugs, pbp)) => (Some(t.clone()), snp.clone(), *drugs, *pbp),
            None => (None, None, (found.kind == "drug").then_some(true), false),
        };
        types.extend(plan_type.clone());
        carriers.insert(found.carrier.clone());
        let listed = Listed {
            premium: cell(db, year, &found, &source, "premium_total")?,
            moop: cell(db, year, &found, &source, "moop_in")?,
            stars: cell(db, year, &found, &source, "stars_overall")?,
            catalog_id: catalog_id(db, &own_plans, year, &id)?,
            contract: id.0,
            plan: id.1,
            segment: id.2,
            name: found.name,
            carrier: found.carrier,
            kind: found.kind,
            plan_type,
            snp_type,
            drugs,
            pbp,
        };
        let keep =
            filters.plan_type.as_ref().is_none_or(|t| listed.plan_type.as_ref().is_none_or(|p| p == t))
                && filters.drugs.is_none_or(|d| listed.drugs.is_none_or(|has| has == d))
                && filters.carrier.as_ref().is_none_or(|c| *c == listed.carrier)
                && at_most(&listed.premium, filters.max_premium)
                && at_most(&listed.moop, filters.max_moop)
                && match (filters.min_stars, listed.stars.kind.as_str()) {
                    (Some(least), "stars") => listed.stars.low.is_some_and(|s| s >= least),
                    _ => true,
                };
        listing.total += 1;
        if !keep {
            continue;
        }
        if listed.snp_type.is_some() && !filters.show_snp {
            listing.hidden_snp += 1;
            continue;
        }
        shown.push(listed);
    }
    shown.sort_by(|a, b| {
        let key = |p: &Listed| match filters.sort {
            Sort::Premium => sort_key(&p.premium, false),
            Sort::Moop => sort_key(&p.moop, false),
            Sort::Stars => sort_key(&p.stars, true),
        };
        key(a).cmp(&key(b)).then_with(|| (&a.carrier, &a.name).cmp(&(&b.carrier, &b.name)))
    });
    listing.plans = shown;
    listing.types = types.into_iter().collect();
    listing.carriers = carriers.into_iter().collect();
    Ok(listing)
}

#[derive(Serialize, Debug, Clone)]
pub struct Compared {
    pub contract: String,
    pub plan: String,
    pub segment: String,
    pub name: String,
    pub carrier: String,
    pub kind: String,
    pub plan_type: Option<String>,
    pub snp_type: Option<String>,
    pub pbp: bool,
    /// False for a plan from Nura's own CSV layout, which has only name, carrier and premium.
    pub figures: bool,
    pub catalog_id: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Line {
    pub figure: &'static str,
    pub label: &'static str,
    /// Whether lower costs the customer less.
    pub cost: bool,
    pub cells: Vec<Cell>,
    /// Every plan has the same value.
    pub same: bool,
    /// The plans marked lowest. Empty unless every value in the row is known and comparable.
    pub lowest: Vec<usize>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Group {
    pub key: &'static str,
    pub label: &'static str,
    pub rows: Vec<Line>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Grid {
    pub year: i64,
    pub dataset: Option<matching::Dataset>,
    pub plans: Vec<Compared>,
    pub groups: Vec<Group>,
    /// Rows where every plan has the same value.
    pub same: usize,
}

/// The plans with the lowest value. Only single amounts or single percents of one kind, for the same
/// period, are compared, and only when they differ.
fn lowest(cells: &[Cell]) -> Vec<usize> {
    let Some(first) = cells.first() else { return vec![] };
    let comparable = cells.len() > 1
        && matches!(first.kind.as_str(), "amount" | "percent")
        && cells.iter().all(|c| {
            c.kind == first.kind
                && c.per == first.per
                && c.days == first.days
                && c.low.is_some()
                && c.note.as_deref() != Some("and_coinsurance")
        });
    if !comparable {
        return vec![];
    }
    let least = cells.iter().filter_map(|c| c.low).min();
    if cells.iter().all(|c| c.low == least) {
        return vec![];
    }
    cells.iter().enumerate().filter(|(_, c)| c.low == least).map(|(i, _)| i).collect()
}

fn check_ids(ids: &[Id]) -> Result<()> {
    if ids.is_empty() {
        return invalid("plans", Reason::Required);
    }
    if ids.len() > MOST {
        return invalid("plans", Reason::TooLong);
    }
    if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
        return invalid("plans", Reason::NotAllowed);
    }
    Ok(())
}

/// Up to four plans side by side, one row per figure.
pub fn grid(db: &Connection, year: i64, ids: &[Id]) -> Result<Grid> {
    check_ids(ids)?;
    let source = source(db, year)?;
    let plans = ids.iter().map(|id| plan(db, year, id)).collect::<Result<Vec<_>>>()?;
    let own_plans = catalog(db, year)?;
    let mut groups = vec![];
    let mut same = 0;
    for (key, name, figures) in GROUPS {
        let mut lines = vec![];
        for figure in *figures {
            let cells =
                plans.iter().map(|p| cell(db, year, p, &source, figure)).collect::<Result<Vec<_>>>()?;
            let alike = cells.len() > 1 && cells.iter().all(|c| c.same_as(&cells[0]));
            same += usize::from(alike);
            let cost = COSTS.contains(figure);
            lines.push(Line {
                figure,
                label: label(figure),
                cost,
                lowest: if cost { lowest(&cells) } else { vec![] },
                cells,
                same: alike,
            });
        }
        groups.push(Group { key, label: name, rows: lines });
    }
    let compared = plans
        .into_iter()
        .map(|p| {
            Ok(Compared {
                catalog_id: catalog_id(db, &own_plans, year, &p.id)?,
                contract: p.id.0,
                plan: p.id.1,
                segment: p.id.2,
                name: p.name,
                carrier: p.carrier,
                kind: p.kind,
                plan_type: p.detail.as_ref().map(|d| d.0.clone()),
                snp_type: p.detail.as_ref().and_then(|d| d.1.clone()),
                pbp: p.detail.as_ref().is_some_and(|d| d.3),
                figures: p.detail.is_some(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Grid { year, dataset: matching::dataset(db, year, today())?, plans: compared, groups, same })
}

/// The plan the agent chose from a comparison, and the plans that were on screen with it.
#[derive(Deserialize, Debug, Clone)]
pub struct Choice {
    pub year: i64,
    pub customer: String,
    /// The county the comparison was for. The customer's own county when it is not given.
    pub county: Option<String>,
    pub plan: Id,
    pub compared: Vec<Id>,
}

#[derive(Serialize, Debug)]
pub struct Chosen {
    pub batch: String,
    /// The catalog plan to open the sale form with.
    pub id: String,
    /// Whether the plan was added to the catalog now.
    pub added: bool,
    pub activity: String,
}

fn plan_id(id: &Id) -> String {
    format!("{}-{}-{}", id.0, id.1, id.2)
}

/// The timeline text: the year, the county, the plans and every value shown.
fn summary(grid: &Grid, chosen: &Id, county: &str) -> String {
    let name = |p: &Compared| format!("{} ({}-{}-{})", p.name, p.contract, p.plan, p.segment);
    let picked =
        grid.plans.iter().find(|p| (&p.contract, &p.plan, &p.segment) == (&chosen.0, &chosen.1, &chosen.2));
    let mut out = format!(
        "Compared {} for {} in {}.\nChosen: {}\nCompared: {}\n",
        if grid.plans.len() == 1 { "1 plan".to_owned() } else { format!("{} plans", grid.plans.len()) },
        grid.year,
        county_text(county),
        picked.map_or_else(|| plan_id(chosen), name),
        grid.plans.iter().map(name).collect::<Vec<_>>().join("; "),
    );
    if let Some(set) = &grid.dataset {
        out.push_str(&format!(
            "CMS data imported {}{}.\n",
            set.imported_on,
            set.release.as_ref().map(|r| format!(", release {r}")).unwrap_or_default()
        ));
    }
    for group in &grid.groups {
        out.push_str(&format!("\n{}\n", group.label));
        for line in &group.rows {
            let values: Vec<String> = line.cells.iter().map(|c| c.text.clone()).collect();
            out.push_str(&format!("{}: {}\n", line.label, values.join(" | ")));
        }
    }
    out
}

/// The live Plan comparison activity type, by its id or its name, without making one.
pub fn activity_type_id(db: &Connection) -> Result<Option<String>> {
    if live(db, "activity_type", ACTIVITY_TYPE).is_ok() {
        return Ok(Some(ACTIVITY_TYPE.into()));
    }
    let named = rows(
        db,
        "SELECT id FROM activity_type WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL",
        [ACTIVITY_NAME],
    )?;
    Ok(named.first().and_then(|r| r["id"].as_str()).map(str::to_owned))
}

/// The activity type comparisons are logged with. It is made the first time, as part of the same step.
pub fn activity_type(batch: &Batch) -> Result<String> {
    if live(&batch.tx, "activity_type", ACTIVITY_TYPE).is_ok() {
        return Ok(ACTIVITY_TYPE.into());
    }
    let named = rows(
        &batch.tx,
        "SELECT id FROM activity_type WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL",
        [ACTIVITY_NAME],
    )?;
    if let Some(id) = named.first().and_then(|r| r["id"].as_str()) {
        return Ok(id.to_owned());
    }
    let taken = crate::records::image(&batch.tx, "activity_type", ACTIVITY_TYPE).is_ok();
    let mut fields = row! { "name" => ACTIVITY_NAME, "icon" => "star", "color" => "mauve" };
    if !taken {
        fields.insert("id".into(), ACTIVITY_TYPE.into());
    }
    batch.create("activity_type", fields)
}

/// Adds the chosen plan to the catalog when it is not there, and logs what was compared on the
/// customer's timeline. Both are one step, so one undo takes both back.
pub fn choose(db: &mut Connection, choice: &Choice) -> Result<Chosen> {
    check_ids(&choice.compared)?;
    if !choice.compared.contains(&choice.plan) {
        return invalid("plan", Reason::NotAllowed);
    }
    let person = live(db, "customer", &choice.customer)?;
    // The county the plans were compared in, or the customer's own.
    let picked = choice.county.as_deref().filter(|c| super::county(c));
    let Some(county) = picked.or(person["county_fips"].as_str()).map(str::to_owned) else {
        return invalid("county_fips", Reason::Required);
    };
    let grid = grid(db, choice.year, &choice.compared)?;
    let notes = summary(&grid, &choice.plan, &county);
    let batch = Batch::begin(db, "Choose plan from comparison")?;
    let (plan, added) = super::plan_for_sale(&batch, choice.year, &choice.plan)?;
    let kind = activity_type(&batch)?;
    let mut fields: Row = row! {
        "type_id" => kind, "date" => today().to_string(), "customer_id" => choice.customer.clone(), "notes" => notes,
    };
    crate::records::text(&mut fields, "notes", 20_000, false)?;
    let activity = batch.create("activity", fields)?;
    let receipt = batch.commit(Some(plan.clone()))?;
    Ok(Chosen { batch: receipt.batch, id: plan, added, activity })
}

/// CMS plans sold in a customer's county that are not in the catalog yet, for the sale form's plan
/// picker. The catalog plans are listed by `matching::for_customer`.
#[derive(Serialize, Debug, Clone)]
pub struct Offered {
    pub year: i64,
    pub county: Option<String>,
    pub county_name: Option<String>,
    /// Why nothing can be listed: `no_customer`, `no_county` or `no_dataset`. None when the list is real.
    pub reason: Option<&'static str>,
    /// Cheapest total premium first, unknown last.
    pub plans: Vec<Listed>,
    /// Special Needs Plans left out until they are shown.
    pub hidden_snp: usize,
    /// Plans left out because their catalog plan is retired, so a new policy can't use them.
    pub retired: usize,
}

/// The plans `list` finds in the customer's county, without those already in the catalog.
pub fn offered(db: &Connection, year: i64, customer: Option<&str>, show_snp: bool) -> Result<Offered> {
    let mut out = Offered {
        year,
        county: None,
        county_name: None,
        reason: None,
        plans: vec![],
        hidden_snp: 0,
        retired: 0,
    };
    let Some(customer) = customer.filter(|c| !c.is_empty()) else {
        out.reason = Some("no_customer");
        return Ok(out);
    };
    // Every plan comes back, so the hidden count leaves out SNPs that are already in the catalog.
    let all = Filters { show_snp: true, ..Filters::default() };
    let listing = list(db, year, Some(customer), None, &all)?;
    out.county = listing.county;
    out.county_name = listing.county_name;
    if out.county.is_none() {
        out.reason = Some("no_county");
        return Ok(out);
    }
    if listing.dataset.is_none() {
        out.reason = Some("no_dataset");
        return Ok(out);
    }
    let day = today();
    let retired: BTreeSet<String> = catalog(db, year)?
        .into_iter()
        .filter(|p| plans::retired(p, day))
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect();
    for plan in listing.plans {
        match &plan.catalog_id {
            Some(id) if retired.contains(id) => out.retired += 1,
            Some(_) => {}
            None if plan.snp_type.is_some() && !show_snp => out.hidden_snp += 1,
            None => out.plans.push(plan),
        }
    }
    Ok(out)
}

#[derive(Serialize, Debug)]
pub struct ForSale {
    /// The catalog plan to sell.
    pub id: String,
    /// Whether it was added now. False means the catalog already had it and nothing changed.
    pub added: bool,
    /// The step that added it, for undo. None when nothing was added.
    pub batch: Option<String>,
}

/// The catalog plan for a CMS plan, added through the same path as `cms_add` and "Choose" when it is not
/// there yet. Commission and residual stay unknown.
pub fn for_sale(db: &mut Connection, year: i64, id: &Id) -> Result<ForSale> {
    let batch = Batch::begin(db, "Add plan from CMS data")?;
    let (plan, added) = super::plan_for_sale(&batch, year, id)?;
    if !added {
        // Nothing was written, so dropping the batch rolls back an empty transaction.
        return Ok(ForSale { id: plan, added, batch: None });
    }
    let receipt = batch.commit(Some(plan.clone()))?;
    Ok(ForSale { id: plan, added, batch: Some(receipt.batch) })
}

#[tauri::command]
pub async fn compare_sale_plans(
    shared: App<'_>,
    year: i64,
    customer: Option<String>,
    show_snp: bool,
) -> Result<Offered> {
    read(&shared, move |db| offered(db, year, customer.as_deref(), show_snp)).await
}

#[tauri::command]
pub async fn compare_sale_add(shared: App<'_>, year: i64, id: Id) -> Result<ForSale> {
    write(&shared, move |db| for_sale(db, year, &id)).await
}

#[tauri::command]
pub async fn compare_list(
    shared: App<'_>,
    year: i64,
    customer: Option<String>,
    county: Option<String>,
    filters: Filters,
) -> Result<Listing> {
    read(&shared, move |db| list(db, year, customer.as_deref(), county.as_deref(), &filters)).await
}

#[tauri::command]
pub async fn compare_grid(shared: App<'_>, year: i64, ids: Vec<Id>) -> Result<Grid> {
    read(&shared, move |db| grid(db, year, &ids)).await
}

#[tauri::command]
pub async fn compare_choose(shared: App<'_>, choice: Choice) -> Result<Chosen> {
    write(&shared, move |db| choose(db, &choice)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{customers, plans, undo},
        vault::db::memory,
    };

    fn id(c: &str, p: &str) -> Id {
        (c.into(), p.into(), "000".into())
    }

    /// Contract, plan, name, kind, type, SNP type, premium, MOOP and stars.
    type Invented = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    );

    /// An invented dataset for 2027 in Warren County, Ohio, with figures stored as the import stores them.
    fn loaded() -> Connection {
        let db = memory();
        db.execute_batch(
            "INSERT INTO cms_dataset (plan_year, source, release, imported_at, origin, files, pbp)
                VALUES (2027, 'CY2027_Landscape_202611.zip, pbp-benefits-2027.zip', '202611', 100, 'file', '[]', 1);",
        )
        .unwrap();
        let plans: &[Invented] = &[
            ("H0001", "001", "Example Gold", "advantage", "HMO", None, Some(0), Some(450_000), Some(45)),
            ("H0001", "002", "Example Silver", "advantage", "Local PPO", None, Some(2500), None, Some(40)),
            ("H0002", "001", "Sample Care", "advantage", "HMO", None, Some(4000), Some(670_000), None),
            (
                "H0003",
                "001",
                "Sample Duals",
                "advantage",
                "HMO",
                Some("D-SNP"),
                Some(0),
                Some(900_000),
                Some(35),
            ),
            ("S0001", "001", "Example Rx", "drug", "PDP", None, Some(1840), None, Some(30)),
        ];
        for (c, p, name, kind, plan_type, snp, premium, moop, stars) in plans {
            let carrier = if c.starts_with("H0001") { "Example Health" } else { "Sample Insurance" };
            db.execute(
                "INSERT INTO cms_plan VALUES (2027, ?1, ?2, '000', ?3, ?4, ?5, ?6)",
                (c, p, name, carrier, kind, premium),
            )
            .unwrap();
            db.execute(
                "INSERT INTO cms_plan_detail VALUES (2027, ?1, ?2, '000', ?3, ?4, NULL, 1, 1)",
                (c, p, plan_type, snp),
            )
            .unwrap();
            db.execute("INSERT INTO cms_area VALUES (2027, ?1, ?2, '000', '39165')", (c, p)).unwrap();
            let figure = |key: &str, kind: &str, low: Option<i64>, note: Option<&str>| {
                db.execute(
                    "INSERT INTO cms_figure VALUES (2027, ?1, ?2, '000', ?3, ?4, ?5, NULL, NULL, NULL, ?6,
                        'CY2027_Landscape_202611.csv', 'Example Column')",
                    (c, p, key, kind, low, note),
                )
                .unwrap();
            };
            figure("premium_total", premium.map_or("unknown", |_| "amount"), *premium, None);
            match moop {
                Some(m) => figure("moop_in", "amount", Some(*m), None),
                None if *kind == "drug" => figure("moop_in", "none", None, None),
                None => figure("moop_in", "unknown", None, Some("empty")),
            }
            match stars {
                Some(s) => figure("stars_overall", "stars", Some(*s), None),
                None => figure("stars_overall", "unknown", None, Some("too_new")),
            }
            if *kind == "advantage" {
                let pcp = if *p == "002" { 1000 } else { 0 };
                figure("copay_pcp", "amount", Some(pcp), None);
                figure("fitness", "yes", None, None);
            }
        }
        // Sample Care has no specialist copay in the files.
        for (c, p, kind, low) in [
            ("H0001", "001", "amount", Some(4000)),
            ("H0001", "002", "amount", Some(3500)),
            ("H0002", "001", "unknown", None),
        ] {
            db.execute(
                "INSERT INTO cms_figure VALUES (2027, ?1, ?2, '000', 'copay_specialist', ?3, ?4, NULL, NULL,
                    NULL, NULL, 'pbp_b7_health_prof.txt', 'pbp_b7d_copay_amt_mc_min')",
                (c, p, kind, low),
            )
            .unwrap();
        }
        db
    }

    fn names(listing: &Listing) -> Vec<&str> {
        listing.plans.iter().map(|p| p.name.as_str()).collect()
    }

    fn customer(db: &mut Connection, county: Option<&str>, zip: Option<&str>) -> String {
        let patch = row! { "name" => "Ann Example", "county_fips" => county, "zip" => zip };
        customers::save(db, None, patch, None, None).unwrap().id.unwrap()
    }

    #[test]
    fn special_needs_plans_are_hidden_and_counted_until_shown() {
        let db = loaded();
        let listing = list(&db, 2027, None, Some("39165"), &Filters::default()).unwrap();
        assert_eq!((listing.total, listing.plans.len(), listing.hidden_snp), (5, 4, 1));
        assert!(!names(&listing).contains(&"Sample Duals"));
        let shown =
            list(&db, 2027, None, Some("39165"), &Filters { show_snp: true, ..Filters::default() }).unwrap();
        let duals = shown.plans.iter().find(|p| p.name == "Sample Duals").unwrap();
        assert_eq!((shown.hidden_snp, duals.snp_type.as_deref()), (0, Some("D-SNP")));
        assert_eq!(listing.county_name.as_deref(), Some("Warren County, OH"));
    }

    #[test]
    fn a_plan_with_an_unknown_value_stays_under_a_filter_and_sorts_last() {
        let db = loaded();
        let filters = Filters { max_moop: Some(500_000), sort: Sort::Moop, ..Filters::default() };
        let listing = list(&db, 2027, None, Some("39165"), &filters).unwrap();
        // Sample Care's $6,700 is over the limit. Example Silver's is unknown and a drug plan has none.
        assert_eq!(names(&listing), ["Example Gold", "Example Rx", "Example Silver"]);
        assert_eq!(listing.plans[2].moop.text, "Unknown");
        let stars = Filters { min_stars: Some(40), sort: Sort::Stars, ..Filters::default() };
        let listing = list(&db, 2027, None, Some("39165"), &stars).unwrap();
        assert_eq!(names(&listing), ["Example Gold", "Example Silver", "Sample Care"]);
        let premium = Filters { max_premium: Some(2000), ..Filters::default() };
        assert_eq!(
            names(&list(&db, 2027, None, Some("39165"), &premium).unwrap()),
            ["Example Gold", "Example Rx"]
        );
    }

    #[test]
    fn type_carrier_and_drug_filters_narrow_the_list() {
        let db = loaded();
        let mut filters = Filters { plan_type: Some("HMO".into()), ..Filters::default() };
        assert_eq!(
            names(&list(&db, 2027, None, Some("39165"), &filters).unwrap()),
            ["Example Gold", "Sample Care"]
        );
        filters = Filters { carrier: Some("Example Health".into()), ..Filters::default() };
        assert_eq!(list(&db, 2027, None, Some("39165"), &filters).unwrap().plans.len(), 2);
        let listing = list(&db, 2027, None, Some("39165"), &Filters::default()).unwrap();
        assert_eq!(listing.types, ["HMO", "Local PPO", "PDP"]);
        assert_eq!(listing.carriers, ["Example Health", "Sample Insurance"]);
    }

    #[test]
    fn a_customer_without_a_county_gets_the_zip_counties_and_no_plans() {
        let mut db = loaded();
        let none = customer(&mut db, None, Some("45040"));
        let listing = list(&db, 2027, Some(&none), None, &Filters::default()).unwrap();
        assert!(listing.needs_county && listing.plans.is_empty());
        assert_eq!(listing.candidates, ["39165"]);
        let picked = list(&db, 2027, Some(&none), Some("39165"), &Filters::default()).unwrap();
        assert_eq!(picked.plans.len(), 4);
        let warren = customer(&mut db, Some("39165"), None);
        assert_eq!(
            list(&db, 2027, Some(&warren), Some("39061"), &Filters::default()).unwrap().plans.len(),
            4
        );
        let empty = list(&db, 2027, None, Some("39061"), &Filters::default()).unwrap();
        assert!(empty.plans.is_empty() && empty.dataset.is_some());
        let no_year = list(&db, 2030, None, Some("39165"), &Filters::default()).unwrap();
        assert!(no_year.dataset.is_none() && no_year.plans.is_empty() && !no_year.download);
    }

    #[test]
    fn a_zip_in_several_counties_offers_each_and_picks_none() {
        let mut db = loaded();
        let two = customer(&mut db, None, Some("45044"));
        let listing = list(&db, 2027, Some(&two), None, &Filters::default()).unwrap();
        assert!(listing.needs_county && listing.plans.is_empty() && listing.county.is_none());
        assert_eq!(listing.candidates, ["39017", "39165"]);
    }

    fn cell(kind: &str, low: Option<i64>, high: Option<i64>, per: Option<&str>, note: Option<&str>) -> Cell {
        Cell {
            kind: kind.into(),
            low,
            high,
            per: per.map(Into::into),
            note: note.map(Into::into),
            ..Cell::unknown("")
        }
    }

    #[test]
    fn a_plan_with_no_maximum_is_never_under_a_moop_limit() {
        let mut no_limit = cell("none", None, None, None, Some("no_limit"));
        assert!(!at_most(&no_limit, Some(500_000)));
        assert!(at_most(&no_limit, None));
        no_limit.note = Some("not_applicable".into());
        assert!(at_most(&no_limit, Some(500_000)), "a value that does not apply is kept");
        assert!(at_most(&cell("unknown", None, None, None, None), Some(500_000)));
        assert_eq!(text(&cell("none", None, None, None, Some("not_applicable"))), "Not applicable");
        assert_eq!(
            text(&cell("amount", Some(0), None, None, Some("no_cost_share"))),
            "$0.00, no copay or coinsurance"
        );
    }

    fn row_of<'a>(grid: &'a Grid, figure: &str) -> &'a Line {
        grid.groups.iter().flat_map(|g| &g.rows).find(|r| r.figure == figure).unwrap()
    }

    #[test]
    fn the_lowest_is_marked_only_when_every_value_is_known() {
        let db = loaded();
        let three = [id("H0001", "001"), id("H0001", "002"), id("H0002", "001")];
        let grid = grid(&db, 2027, &three).unwrap();
        assert_eq!(row_of(&grid, "premium_total").lowest, [0]);
        let specialist = row_of(&grid, "copay_specialist");
        assert!(specialist.lowest.is_empty(), "one plan's value is unknown");
        assert_eq!(specialist.cells[2].text, "Unknown");
        assert_eq!(specialist.cells[1].file.as_deref(), Some("pbp_b7_health_prof.txt"));
        assert!(row_of(&grid, "moop_in").lowest.is_empty());
        let two = super::grid(&db, 2027, &three[..2]).unwrap();
        assert_eq!(row_of(&two, "copay_specialist").lowest, [1]);
        assert!(row_of(&two, "stars_overall").lowest.is_empty(), "ratings are not costs");
    }

    #[test]
    fn rows_that_are_the_same_for_every_plan_are_counted() {
        let db = loaded();
        let grid = grid(&db, 2027, &[id("H0001", "001"), id("H0002", "001")]).unwrap();
        let fitness = row_of(&grid, "fitness");
        assert!(fitness.same && fitness.lowest.is_empty());
        assert!(row_of(&grid, "copay_pcp").same, "both are $0.00");
        assert!(!row_of(&grid, "premium_total").same);
        let same = grid.groups.iter().flat_map(|g| &g.rows).filter(|r| r.same).count();
        assert_eq!(grid.same, same);
        assert!(same >= 3, "fitness, primary care and the figures neither plan has");
    }

    #[test]
    fn a_drug_plan_has_no_medical_figures_and_the_grid_takes_at_most_four() {
        let db = loaded();
        let grid = grid(&db, 2027, &[id("H0001", "001"), id("S0001", "001")]).unwrap();
        let pcp = row_of(&grid, "copay_pcp");
        assert_eq!(pcp.cells[1].note.as_deref(), Some("drug_plan"));
        assert!(pcp.lowest.is_empty());
        assert_eq!(row_of(&grid, "moop_in").cells[1].text, "None");
        let five: Vec<Id> = ["001", "002", "003", "004", "005"].iter().map(|p| id("H0001", p)).collect();
        assert_eq!(
            super::grid(&db, 2027, &five).unwrap_err(),
            AppError::Invalid { field: "plans", reason: Reason::TooLong }
        );
        assert_eq!(super::grid(&db, 2027, &[id("H0009", "001")]).unwrap_err(), AppError::NotFound);
    }

    #[test]
    fn a_csv_dataset_shows_only_name_carrier_and_premium() {
        let mut db = memory();
        let file = |name: &str, text: &str| super::super::Picked { name: name.into(), text: text.into() };
        let files = super::super::Files {
            plans: file(
                "plans.csv",
                "plan_year,contract_id,plan_id,segment_id,plan_name,carrier,kind,monthly_premium\n\
                 2027,H0001,001,000,Example Gold,Example Health,advantage,$12.00\n",
            ),
            areas: file("areas.csv", "contract_id,plan_id,segment_id,county_fips\nH0001,001,000,39165\n"),
            regions: None,
        };
        super::super::import(&mut db, &files, 2027, None).unwrap();
        let listing = list(&db, 2027, None, Some("39165"), &Filters::default()).unwrap();
        let plan = &listing.plans[0];
        assert_eq!((plan.premium.text.as_str(), plan.premium.file.as_deref()), ("$12.00", Some("plans.csv")));
        assert_eq!(plan.moop.note.as_deref(), Some("csv_only"));
        let grid = grid(&db, 2027, &[id("H0001", "001")]).unwrap();
        assert!(!grid.plans[0].figures);
    }

    #[test]
    fn values_read_as_plain_text() {
        assert_eq!(text(&cell("amount", Some(12_345_678), None, None, None)), "$123,456.78");
        assert_eq!(text(&cell("amount", Some(0), None, Some("month"), None)), "$0.00 a month");
        assert_eq!(text(&cell("amount_range", Some(1000), Some(4500), None, None)), "$10.00 to $45.00");
        assert_eq!(text(&cell("percent", Some(2000), None, None, None)), "20%");
        assert_eq!(text(&cell("percent_range", Some(1250), Some(4000), None, None)), "12.5% to 40%");
        assert_eq!(text(&cell("stars", Some(45), None, None, None)), "4.5 stars");
        assert_eq!(text(&cell("stars", Some(40), None, None, None)), "4 stars");
        assert_eq!(text(&cell("none", None, None, None, Some("no_limit"))), "No limit");
        assert_eq!(
            text(&cell("amount", Some(2000), None, None, Some("and_coinsurance"))),
            "$20.00 plus coinsurance"
        );
        assert_eq!(text(&cell("unknown", None, None, None, Some("medicare_defined"))), "Unknown");
        let stay = Cell { days: Some("1-5".into()), ..cell("amount", Some(35_000), None, Some("day"), None) };
        assert_eq!(text(&stay), "$350.00 a day, days 1-5");
    }

    #[test]
    fn every_figure_is_in_one_group_and_has_a_name() {
        let grouped: Vec<&str> = GROUPS.iter().flat_map(|(_, _, f)| f.iter().copied()).collect();
        let keys: Vec<&str> = FIGURES.iter().map(|f| f.key).collect();
        assert_eq!(grouped, keys, "the comparison shows figures in the order of the table");
        assert!(keys.iter().all(|k| LABELS.iter().any(|(l, _)| l == k)));
        assert!(COSTS.iter().all(|c| keys.contains(c)));
    }

    fn choice(customer: &str, plan: Id, compared: Vec<Id>) -> Choice {
        Choice { year: 2027, customer: customer.into(), county: None, plan, compared }
    }

    fn live_plans(db: &Connection) -> u64 {
        crate::records::count(db, "SELECT count(*) FROM plan WHERE deleted_at IS NULL", []).unwrap()
    }

    #[test]
    fn choosing_a_new_plan_adds_it_and_logs_what_was_compared() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let compared = vec![id("H0001", "001"), id("H0002", "001")];
        let chosen = choose(&mut db, &choice(&ann, id("H0002", "001"), compared)).unwrap();
        assert!(chosen.added);
        let plan = live(&db, "plan", &chosen.id).unwrap();
        assert_eq!(
            (plan["name"].as_str(), plan["cms_contract"].as_str()),
            (Some("Sample Care"), Some("H0002"))
        );
        assert!(plan["default_commission"].is_null() && plan["default_residual"].is_null());
        let activity = live(&db, "activity", &chosen.activity).unwrap();
        assert_eq!(activity["customer_id"].as_str(), Some(ann.as_str()));
        assert_eq!(activity["type_id"].as_str(), Some(ACTIVITY_TYPE));
        let notes = activity["notes"].as_str().unwrap();
        for part in [
            "Compared 2 plans for 2027 in Warren County, OH.",
            "Chosen: Sample Care (H0002-001-000)",
            "Example Gold (H0001-001-000)",
            "release 202611",
            "Total monthly premium: $0.00 | $40.00",
            "Specialist visit: $40.00 | Unknown",
        ] {
            assert!(notes.contains(part), "{part} in {notes}");
        }

        // One undo takes back the activity, the catalog plan and the activity type made for it.
        undo(&mut db, &chosen.batch).unwrap();
        assert!(live(&db, "activity", &chosen.activity).is_err());
        assert!(live(&db, "plan", &chosen.id).is_err());
        assert_eq!(live_plans(&db), 0);
    }

    #[test]
    fn choosing_a_plan_already_in_the_catalog_leaves_it_unchanged() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let own = crate::records::cms::add(&mut db, 2027, &id("H0001", "001")).unwrap().id.unwrap();
        plans::save(&mut db, Some(own.clone()), row! { "name" => "My Gold" }, None, false).unwrap();
        let before = live(&db, "plan", &own).unwrap();
        let compared = vec![id("H0001", "001"), id("H0001", "002")];
        let chosen = choose(&mut db, &choice(&ann, id("H0001", "001"), compared.clone())).unwrap();
        assert_eq!((chosen.id.as_str(), chosen.added), (own.as_str(), false));
        assert_eq!(live(&db, "plan", &own).unwrap(), before);
        assert_eq!(live_plans(&db), 1);
        // The second time, the activity type made the first time is used again.
        let again = choose(&mut db, &choice(&ann, id("H0001", "002"), compared)).unwrap();
        assert!(again.added);
        undo(&mut db, &again.batch).unwrap();
        assert!(live(&db, "activity", &chosen.activity).is_ok());
        assert!(live(&db, "activity_type", ACTIVITY_TYPE).is_ok());
        assert_eq!(live_plans(&db), 1);
    }

    #[test]
    fn choosing_needs_a_county_and_a_plan_that_was_compared() {
        let mut db = loaded();
        let none = customer(&mut db, None, Some("45040"));
        let compared = vec![id("H0001", "001")];
        let refused = choose(&mut db, &choice(&none, id("H0001", "001"), compared.clone())).unwrap_err();
        assert_eq!(refused, AppError::Invalid { field: "county_fips", reason: Reason::Required });
        let with_county =
            Choice { county: Some("39165".into()), ..choice(&none, id("H0001", "001"), compared.clone()) };
        assert!(choose(&mut db, &with_county).is_ok());
        let other = choose(&mut db, &choice(&none, id("H0002", "001"), compared)).unwrap_err();
        assert!(matches!(other, AppError::Invalid { field: "plan", .. }));
        assert_eq!(
            choose(&mut db, &choice("nobody", id("H0001", "001"), vec![id("H0001", "001")])).unwrap_err(),
            AppError::NotFound
        );
    }

    fn offered_names(offer: &Offered) -> Vec<&str> {
        offer.plans.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn the_sale_form_offers_cms_plans_not_in_the_catalog_once() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let all = offered(&db, 2027, Some(&ann), false).unwrap();
        assert_eq!(all.reason, None);
        assert_eq!(all.county_name.as_deref(), Some("Warren County, OH"));
        assert_eq!(offered_names(&all), ["Example Gold", "Example Rx", "Example Silver", "Sample Care"]);
        assert_eq!(all.hidden_snp, 1);
        let gold = &all.plans[0];
        assert_eq!((gold.premium.text.as_str(), gold.moop.text.as_str()), ("$0.00", "$4,500.00"));
        assert_eq!(all.plans[3].stars.kind, "unknown");

        // A plan already in the catalog is listed with the catalog plans only.
        crate::records::cms::add(&mut db, 2027, &id("H0001", "001")).unwrap();
        let after = offered(&db, 2027, Some(&ann), false).unwrap();
        assert_eq!(offered_names(&after), ["Example Rx", "Example Silver", "Sample Care"]);
        let catalog = matching::for_customer(&db, Some(&ann), 2027, today()).unwrap();
        assert_eq!(catalog.len(), 1);
    }

    #[test]
    fn special_needs_plans_are_offered_only_when_shown() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let shown = offered(&db, 2027, Some(&ann), true).unwrap();
        assert!(offered_names(&shown).contains(&"Sample Duals"));
        assert_eq!(shown.hidden_snp, 0);
        // An SNP already in the catalog is not counted as hidden.
        crate::records::cms::add(&mut db, 2027, &id("H0003", "001")).unwrap();
        let hidden = offered(&db, 2027, Some(&ann), false).unwrap();
        assert!(!offered_names(&hidden).contains(&"Sample Duals"));
        assert_eq!(hidden.hidden_snp, 0);
    }

    #[test]
    fn the_sale_form_says_why_no_cms_plan_is_offered() {
        let mut db = loaded();
        assert_eq!(offered(&db, 2027, None, false).unwrap().reason, Some("no_customer"));
        let none = customer(&mut db, None, Some("45040"));
        let no_county = offered(&db, 2027, Some(&none), false).unwrap();
        assert_eq!((no_county.reason, no_county.plans.len()), (Some("no_county"), 0));
        let ann = customer(&mut db, Some("39165"), None);
        let no_data = offered(&db, 2026, Some(&ann), false).unwrap();
        assert_eq!((no_data.reason, no_data.plans.len()), (Some("no_dataset"), 0));
        assert_eq!(no_data.county.as_deref(), Some("39165"));
    }

    #[test]
    fn adding_from_the_sale_form_makes_one_catalog_plan_that_can_be_undone() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let first = for_sale(&mut db, 2027, &id("H0002", "001")).unwrap();
        assert!(first.added);
        let plan = live(&db, "plan", &first.id).unwrap();
        assert!(plan["default_commission"].is_null() && plan["default_residual"].is_null());
        assert_eq!(plan["premium"].as_i64(), Some(4000));
        let matched = matching::for_customer(&db, Some(&ann), 2027, today()).unwrap();
        assert_eq!(matched[0]["match"]["state"], "available");

        // The second time, the same plan comes back and nothing is written.
        let again = for_sale(&mut db, 2027, &id("H0002", "001")).unwrap();
        assert_eq!(
            (again.id.as_str(), again.added, again.batch.as_deref()),
            (first.id.as_str(), false, None)
        );
        assert_eq!(live_plans(&db), 1);
        // "Choose" in the comparison finds the same catalog plan.
        let chosen = choose(&mut db, &choice(&ann, id("H0002", "001"), vec![id("H0002", "001")])).unwrap();
        assert_eq!((chosen.id.as_str(), chosen.added), (first.id.as_str(), false));
        assert_eq!(live_plans(&db), 1);

        undo(&mut db, &chosen.batch).unwrap();
        undo(&mut db, first.batch.as_deref().unwrap()).unwrap();
        assert_eq!(live_plans(&db), 0);
    }

    #[test]
    fn adding_the_same_plan_twice_at_once_makes_one_catalog_plan() {
        use std::sync::{Arc, Mutex};
        // Writes take the vault's lock one at a time, as `app::write` does.
        let db = Arc::new(Mutex::new(loaded()));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let db = Arc::clone(&db);
                std::thread::spawn(move || {
                    for_sale(&mut db.lock().unwrap(), 2027, &id("H0001", "002")).unwrap()
                })
            })
            .collect();
        let results: Vec<ForSale> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(results.iter().filter(|r| r.added).count(), 1);
        assert!(results.iter().all(|r| r.id == results[0].id));
        assert_eq!(live_plans(&db.lock().unwrap()), 1);
    }

    #[test]
    fn the_comparison_and_the_sale_form_share_one_catalog_plan_in_either_order() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let chosen = choose(&mut db, &choice(&ann, id("H0002", "001"), vec![id("H0002", "001")])).unwrap();
        assert!(chosen.added);
        let sale = for_sale(&mut db, 2027, &id("H0002", "001")).unwrap();
        assert_eq!((sale.id.as_str(), sale.added, sale.batch.as_deref()), (chosen.id.as_str(), false, None));
        assert!(matches!(
            crate::records::cms::add(&mut db, 2027, &id("H0002", "001")),
            Err(AppError::Conflict)
        ));
        assert_eq!(live_plans(&db), 1);
    }

    #[test]
    fn a_catalog_plan_with_no_year_counts_as_the_cms_plan() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let first = for_sale(&mut db, 2027, &id("H0001", "001")).unwrap();
        db.execute("UPDATE plan SET plan_year = NULL WHERE id = ?1", [&first.id]).unwrap();
        let offers = offered(&db, 2027, Some(&ann), false).unwrap();
        assert!(!offered_names(&offers).contains(&"Example Gold"));
        let again = for_sale(&mut db, 2027, &id("H0001", "001")).unwrap();
        assert_eq!((again.id.as_str(), again.added), (first.id.as_str(), false));
        assert_eq!(live_plans(&db), 1);
    }

    #[test]
    fn a_plan_retired_in_the_catalog_is_counted_and_refused() {
        let mut db = loaded();
        let ann = customer(&mut db, Some("39165"), None);
        let first = for_sale(&mut db, 2027, &id("H0001", "001")).unwrap();
        db.execute("UPDATE plan SET retired_on = '2000-01-01' WHERE id = ?1", [&first.id]).unwrap();
        let offers = offered(&db, 2027, Some(&ann), false).unwrap();
        assert!(!offered_names(&offers).contains(&"Example Gold"));
        assert_eq!(offers.retired, 1);
        assert!(matches!(
            for_sale(&mut db, 2027, &id("H0001", "001")),
            Err(AppError::Invalid { field: "plan", reason: Reason::NotAllowed })
        ));
        assert!(choose(&mut db, &choice(&ann, id("H0001", "001"), vec![id("H0001", "001")])).is_err());
        assert_eq!(live_plans(&db), 1);
    }
}
