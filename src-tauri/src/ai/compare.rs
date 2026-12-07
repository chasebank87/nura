//! Plan comparison for a client (spec §7.6). Everything here runs on the device and sends nothing.
//!
//! - `compare_plans_for` is a read-only proposal tool. It checks that the user introduced the `p_`, stores an
//!   `ai_comparison` row with the model's criteria, and returns `{status: "shown", comparison: cmp_}` at once,
//!   before any county is resolved or any plan is scored, like `show()`. The model never sees the county, the
//!   current plan, the candidates or the result.
//! - The card is built when it is first shown: the client's county from the record or a ZIP in one county,
//!   or a county the user picks; the candidates from the CMS-only reads of `tools::cms`; a deterministic score
//!   on the chosen criteria, ties broken by contract and plan ID, top 8 kept; and reasons from local
//!   templates built from CMS figures, each with its CMS source and contract year. The ranking and reasons are
//!   stored in the row, which syncs and goes to Trash with its conversation.
//! - `rank_plans` (in `tools::cms`) uses the same scoring for a county when no person is involved.
//! - The card's buttons: a new `public_only` conversation, Quick Log with a template note and the Plan
//!   comparison activity type, and a `plan_information` draft around `{compared_plans}`, which `table` fills
//!   from the stored row as a fixed table of CMS figures.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Months, NaiveDate};
use rusqlite::{Connection, types::Value as Sql};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    handles::{HandleError, HandleMap, Minter, Origin, Target},
    lint,
    outbound::Sent,
    project::{CUSTOMERS, PLAN_TYPES, POLICIES, PROOFS, Projection},
    tools::{Code, Ctx, Mcp, Tool, args, book, cms, refuse, schema as s, show::Status},
    wire::{Cat, Handle, Prefix, Year, wire_types},
};
use crate::{
    app::{App, write},
    error::{AppError, Result},
    records::{Batch, assistant, cms::compare, counties, parse_date},
    row,
};

// MARK: criteria

/// What the user wants from a plan (spec §7.6). Each is scored from a CMS figure Nura already stores, apart
/// from `keep_current_carrier`, which reads the client's current plan on the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Criterion {
    LowPremium,
    LowMoop,
    HighStars,
    DrugCoverage,
    LowDrugDeductible,
    Dental,
    Vision,
    Hearing,
    Otc,
    Fitness,
    LowPcpCopay,
    LowSpecialistCopay,
    LowHospitalCost,
    PartBReduction,
    KeepCurrentCarrier,
}

wire_types!(Criterion);

impl Criterion {
    pub const ALL: [Criterion; 15] = [
        Criterion::LowPremium,
        Criterion::LowMoop,
        Criterion::HighStars,
        Criterion::DrugCoverage,
        Criterion::LowDrugDeductible,
        Criterion::Dental,
        Criterion::Vision,
        Criterion::Hearing,
        Criterion::Otc,
        Criterion::Fitness,
        Criterion::LowPcpCopay,
        Criterion::LowSpecialistCopay,
        Criterion::LowHospitalCost,
        Criterion::PartBReduction,
        Criterion::KeepCurrentCarrier,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Criterion::LowPremium => "low_premium",
            Criterion::LowMoop => "low_moop",
            Criterion::HighStars => "high_stars",
            Criterion::DrugCoverage => "drug_coverage",
            Criterion::LowDrugDeductible => "low_drug_deductible",
            Criterion::Dental => "dental",
            Criterion::Vision => "vision",
            Criterion::Hearing => "hearing",
            Criterion::Otc => "otc",
            Criterion::Fitness => "fitness",
            Criterion::LowPcpCopay => "low_pcp_copay",
            Criterion::LowSpecialistCopay => "low_specialist_copay",
            Criterion::LowHospitalCost => "low_hospital_cost",
            Criterion::PartBReduction => "part_b_reduction",
            Criterion::KeepCurrentCarrier => "keep_current_carrier",
        }
    }

    pub fn of(name: &str) -> Option<Criterion> {
        Criterion::ALL.into_iter().find(|c| c.name() == name)
    }

    /// How the card names it.
    pub fn label(self) -> &'static str {
        match self {
            Criterion::LowPremium => "Low premium",
            Criterion::LowMoop => "Low MOOP",
            Criterion::HighStars => "High Star Rating",
            Criterion::DrugCoverage => "Drug coverage",
            Criterion::LowDrugDeductible => "Low drug deductible",
            Criterion::Dental => "Dental",
            Criterion::Vision => "Vision",
            Criterion::Hearing => "Hearing",
            Criterion::Otc => "OTC allowance",
            Criterion::Fitness => "Fitness",
            Criterion::LowPcpCopay => "Low primary care copay",
            Criterion::LowSpecialistCopay => "Low specialist copay",
            Criterion::LowHospitalCost => "Low hospital cost",
            Criterion::PartBReduction => "Part B premium reduction",
            Criterion::KeepCurrentCarrier => "Keep the current carrier",
        }
    }

    /// The CMS figure it scores, when it has one.
    pub fn figure(self) -> Option<&'static str> {
        Some(match self {
            Criterion::LowPremium => "premium_total",
            Criterion::LowMoop => "moop_in",
            Criterion::HighStars => "stars_overall",
            Criterion::DrugCoverage => "drugs",
            Criterion::LowDrugDeductible => "drug_deductible",
            Criterion::Dental => "dental_max",
            Criterion::Vision => "eyewear",
            Criterion::Hearing => "hearing_aids",
            Criterion::Otc => "otc",
            Criterion::Fitness => "fitness",
            Criterion::LowPcpCopay => "copay_pcp",
            Criterion::LowSpecialistCopay => "copay_specialist",
            Criterion::LowHospitalCost => "hospital_stay",
            Criterion::PartBReduction => "part_b_reduction",
            Criterion::KeepCurrentCarrier => return None,
        })
    }
}

/// The criteria when the user named none.
pub const DEFAULT_WANTS: &[Criterion] = &[Criterion::LowPremium, Criterion::LowMoop, Criterion::HighStars];

/// The most plans a comparison keeps.
pub const MOST: usize = 8;

/// The CMS figures a comparison reads for each plan: the ones it scores, and the key benefits the card shows.
pub const FIGURE_KEYS: &[&str] = &[
    "premium_total",
    "moop_in",
    "stars_overall",
    "drugs",
    "drug_deductible",
    "part_d_deductible",
    "dental_max",
    "eyewear",
    "hearing_aids",
    "otc",
    "fitness",
    "copay_pcp",
    "copay_specialist",
    "hospital_stay",
    "part_b_reduction",
];

/// The key benefits every card row shows after premium, MOOP and stars.
const KEY_BENEFITS: &[&str] = &["dental_max", "eyewear", "hearing_aids", "otc", "fitness"];

fn figure_label(key: &str) -> &'static str {
    match key {
        "premium_total" => "Premium",
        "moop_in" => "MOOP",
        "stars_overall" => "Stars",
        "drugs" => "Drug coverage",
        "drug_deductible" | "part_d_deductible" => "Drug deductible",
        "dental_max" => "Dental",
        "eyewear" => "Eyewear",
        "hearing_aids" => "Hearing aids",
        "otc" => "OTC",
        "fitness" => "Fitness",
        "copay_pcp" => "Primary care",
        "copay_specialist" => "Specialist",
        "hospital_stay" => "Hospital stay",
        "part_b_reduction" => "Part B reduction",
        _ => "Figure",
    }
}

// MARK: candidates and scoring

/// One stored CMS figure of a plan, as `cms_figure` holds it, and whether it came from the PBP files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    pub kind: String,
    pub low: Option<i64>,
    pub high: Option<i64>,
    pub per: Option<String>,
    pub days: Option<String>,
    pub note: Option<String>,
    pub pbp: bool,
}

impl Figure {
    pub fn unknown() -> Self {
        Figure {
            kind: "unknown".into(),
            low: None,
            high: None,
            per: None,
            days: None,
            note: None,
            pbp: false,
        }
    }

    /// The cents of a single amount, or the low end of a range.
    fn amount(&self) -> Option<i64> {
        matches!(self.kind.as_str(), "amount" | "amount_range").then_some(self.low).flatten()
    }

    fn stars(&self) -> Option<i64> {
        (self.kind == "stars").then_some(self.low).flatten()
    }

    /// What the comparison page shows for it, such as "$3,400.00 a year" or "4.5 stars".
    pub fn text(&self) -> String {
        let cell = compare::Cell {
            kind: self.kind.clone(),
            low: self.low,
            high: self.high,
            per: self.per.clone(),
            days: self.days.clone(),
            note: self.note.clone(),
            file: None,
            columns: None,
            text: String::new(),
        };
        compare::text(&cell)
    }

    /// A cost, as higher-is-better: no cost is 0, an amount is its negative, and no limit is the worst.
    fn cost(&self) -> Option<i64> {
        match self.kind.as_str() {
            "amount" | "amount_range" => self.low.map(|c| -c),
            "none" if self.note.as_deref() == Some("no_limit") => Some(i64::MIN / 4),
            "none" => Some(0),
            _ => None,
        }
    }

    /// An allowance, higher is better: an amount, "yes" with no amount or no limit, or nothing.
    fn allowance(&self) -> Option<i64> {
        match self.kind.as_str() {
            "amount" | "amount_range" => self.low,
            "yes" if self.note.as_deref() == Some("no_limit") => Some(i64::MAX / 4),
            "yes" => Some(1),
            "none" | "no" | "not_covered" => Some(0),
            _ => None,
        }
    }

    fn yes(&self) -> Option<i64> {
        match self.kind.as_str() {
            "yes" => Some(1),
            "no" | "none" | "not_covered" => Some(0),
            _ => None,
        }
    }
}

/// A CMS plan as the comparison reads it, from the CMS-only projections of `tools::cms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Contract, plan and segment, such as `H0001-002-000`.
    pub id: String,
    pub year: u16,
    pub name: String,
    pub carrier: String,
    /// `advantage` or `drug`.
    pub kind: String,
    pub plan_type: Option<String>,
    pub snp: Option<String>,
    pub drugs: Option<bool>,
    pub low_performing: bool,
    pub figures: BTreeMap<&'static str, Figure>,
}

static UNKNOWN: std::sync::LazyLock<Figure> = std::sync::LazyLock::new(Figure::unknown);

impl Candidate {
    pub fn figure(&self, key: &str) -> &Figure {
        self.figures.get(key).unwrap_or(&UNKNOWN)
    }

    /// The plan's category: a drug plan, or Medicare Advantage with or without drugs.
    pub fn cat(&self) -> Cat {
        match self.kind.as_str() {
            "drug" => Cat::Pdp,
            "advantage" if self.drugs == Some(true) => Cat::Mapd,
            "advantage" => Cat::Ma,
            _ => Cat::Other,
        }
    }

    /// The plan type as CMS writes it, or one from its kind for a plan from Nura's own CSV layout.
    pub fn type_text(&self) -> String {
        match (&self.plan_type, self.kind.as_str()) {
            (Some(t), _) if t.trim().eq_ignore_ascii_case("cost") => "Cost plan".to_owned(),
            (Some(t), _) if !t.trim().is_empty() => t.trim().to_owned(),
            (_, "drug") => "Prescription drug plan".to_owned(),
            _ => "Medicare Advantage".to_owned(),
        }
    }

    /// The drug deductible: the plan's own, or the Part D one.
    fn drug_deductible(&self) -> &Figure {
        let own = self.figure("drug_deductible");
        if own.kind == "unknown" { self.figure("part_d_deductible") } else { own }
    }

    /// The criterion's value for this plan, higher is better. `None` when CMS doesn't say.
    fn value(&self, c: Criterion, carrier: Option<&str>) -> Option<i64> {
        match c {
            Criterion::LowPremium | Criterion::LowMoop => {
                self.figure(c.figure().unwrap_or_default()).amount().map(|a| -a)
            }
            Criterion::HighStars => self.figure("stars_overall").stars(),
            Criterion::DrugCoverage => self.drugs.map(i64::from),
            Criterion::LowDrugDeductible => self.drug_deductible().cost(),
            Criterion::Dental | Criterion::Vision | Criterion::Hearing | Criterion::Otc => {
                self.figure(c.figure().unwrap_or_default()).allowance()
            }
            Criterion::Fitness => self.figure("fitness").yes(),
            Criterion::LowPcpCopay | Criterion::LowSpecialistCopay | Criterion::LowHospitalCost => {
                self.figure(c.figure().unwrap_or_default()).cost()
            }
            Criterion::PartBReduction => self.figure("part_b_reduction").allowance(),
            Criterion::KeepCurrentCarrier => carrier.map(|mine| i64::from(same_carrier(mine, &self.carrier))),
        }
    }
}

fn same_carrier(a: &str, b: &str) -> bool {
    let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    !a.trim().is_empty() && norm(a) == norm(b)
}

/// What the comparison is asked for: the model's criteria, and the card's own switch.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Criteria {
    #[serde(default)]
    pub wants: Vec<Criterion>,
    #[serde(default)]
    pub plan_type: Option<Cat>,
    /// Dollars a month.
    #[serde(default)]
    pub max_premium: Option<f64>,
    /// "Include special needs plans" on the card. The model can't set it.
    #[serde(default)]
    pub include_snp: bool,
}

impl Criteria {
    /// The criteria scored, each once, in the order asked: the defaults when none were named.
    pub fn wanted(&self) -> Vec<Criterion> {
        if self.wants.is_empty() {
            return DEFAULT_WANTS.to_vec();
        }
        let mut seen = BTreeSet::new();
        self.wants.iter().copied().filter(|c| seen.insert(*c)).collect()
    }
}

/// One ranked plan: its points and the criteria it does best on among the ranked plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scored {
    pub plan: Candidate,
    pub points: u64,
    pub best_for: Vec<Criterion>,
}

/// A ranking: the top plans, how many passed the filters, and the special needs plans left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranked {
    pub plans: Vec<Scored>,
    pub considered: usize,
    pub hidden_snp: usize,
}

#[cfg(test)]
thread_local! {
    /// A pause inside scoring, so a test can show the tool answers before scoring and whatever it costs.
    pub static SCORING_DELAY: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

/// Points per criterion: the best known value gets 100 and the worst 0, in a straight line between.
const POINTS: i128 = 100;

/// Ranks the candidates on the criteria: filters first (plan type, the premium limit, special needs plans
/// unless the card asks for them), then points per criterion, highest total first, ties by plan ID. Only
/// integers, so every device gets the same order.
pub fn rank(all: Vec<Candidate>, c: &Criteria, carrier: Option<&str>) -> Ranked {
    #[cfg(test)]
    if let Some(pause) = SCORING_DELAY.with(std::cell::Cell::get) {
        std::thread::sleep(pause);
    }
    let wanted = c.wanted();
    let limit = c.max_premium.filter(|d| d.is_finite()).map(|d| (d * 100.0).round() as i64);
    let mut hidden_snp = 0;
    let mut kept = vec![];
    for plan in all {
        if c.plan_type.is_some_and(|t| plan.cat() != t) {
            continue;
        }
        if let (Some(limit), Some(cents)) = (limit, plan.figure("premium_total").amount())
            && cents > limit
        {
            continue;
        }
        if plan.snp.is_some() && !c.include_snp {
            hidden_snp += 1;
            continue;
        }
        kept.push(plan);
    }
    let considered = kept.len();
    let mut totals = vec![0u64; kept.len()];
    for criterion in &wanted {
        let values: Vec<Option<i64>> = kept.iter().map(|p| p.value(*criterion, carrier)).collect();
        for (total, points) in totals.iter_mut().zip(points(&values)) {
            *total += points;
        }
    }
    let mut order: Vec<(u64, Candidate)> = totals.into_iter().zip(kept).collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    order.truncate(MOST);
    let mut plans: Vec<Scored> =
        order.into_iter().map(|(points, plan)| Scored { plan, points, best_for: vec![] }).collect();
    for criterion in &wanted {
        let values: Vec<Option<i64>> = plans.iter().map(|p| p.plan.value(*criterion, carrier)).collect();
        for at in best(&values) {
            plans[at].best_for.push(*criterion);
        }
    }
    Ranked { plans, considered, hidden_snp }
}

fn points(values: &[Option<i64>]) -> Vec<u64> {
    let known: Vec<i64> = values.iter().flatten().copied().collect();
    let (Some(least), Some(most)) = (known.iter().min(), known.iter().max()) else {
        return vec![0; values.len()];
    };
    values
        .iter()
        .map(|v| match v {
            None => 0,
            Some(_) if most == least => POINTS as u64,
            Some(v) => (POINTS * i128::from(v - least) / i128::from(most - least)) as u64,
        })
        .collect()
}

/// The plans with the best value, when at least two plans have a value and they aren't all the same.
fn best(values: &[Option<i64>]) -> Vec<usize> {
    let known: Vec<i64> = values.iter().flatten().copied().collect();
    let (Some(least), Some(most)) = (known.iter().min(), known.iter().max()) else { return vec![] };
    if known.len() < 2 || least == most {
        return vec![];
    }
    values.iter().enumerate().filter(|(_, v)| **v == Some(*most)).map(|(i, _)| i).collect()
}

// MARK: reasons

/// Cents as dollars: "$3,400", or "$12.50" when there are cents.
pub fn money(cents: i64) -> String {
    let whole = (cents.abs() / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if cents < 0 { "-" } else { "" };
    match cents.abs() % 100 {
        0 => format!("{sign}${grouped}"),
        part => format!("{sign}${grouped}.{part:02}"),
    }
}

fn stars_text(tenths: i64) -> String {
    if tenths % 10 == 0 { format!("{}", tenths / 10) } else { format!("{}.{}", tenths / 10, tenths % 10) }
}

/// One reason a plan is on the card, from a local template, and the CMS figures it is built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub text: String,
    pub figures: Vec<String>,
}

fn reason(text: String, figure: &str) -> Reason {
    Reason { text, figures: vec![figure.to_owned()] }
}

/// The reasons of each ranked plan, by plan ID, in the order of the criteria.
pub fn reasons(ranked: &Ranked, c: &Criteria) -> BTreeMap<String, Vec<Reason>> {
    let n = ranked.plans.len();
    let mut out = BTreeMap::new();
    for (at, scored) in ranked.plans.iter().enumerate() {
        let p = &scored.plan;
        let best = |c: Criterion| scored.best_for.contains(&c);
        let mut list = vec![];
        for criterion in c.wanted() {
            let key = criterion.figure().unwrap_or_default();
            let fig = p.figure(key);
            let made = match criterion {
                Criterion::LowPremium => fig.amount().map(|cents| {
                    if cents == 0 {
                        let others = ranked
                            .plans
                            .iter()
                            .enumerate()
                            .filter(|(i, o)| *i != at && o.plan.figure(key).amount() == Some(0))
                            .count();
                        match others {
                            0 => "$0 premium".to_owned(),
                            1 => "$0 premium; 1 other also has $0".to_owned(),
                            k => format!("$0 premium; {k} others also have $0"),
                        }
                    } else if best(criterion) {
                        format!("Lowest premium of the {n}: {} a month", money(cents))
                    } else {
                        format!("{} a month premium", money(cents))
                    }
                }),
                Criterion::LowMoop => fig.amount().map(|cents| {
                    if best(criterion) {
                        format!("Lowest MOOP of the {n}: {}", money(cents))
                    } else {
                        format!("MOOP {}", money(cents))
                    }
                }),
                Criterion::HighStars => fig.stars().map(|tenths| {
                    if best(criterion) {
                        format!("{} stars, the highest here", stars_text(tenths))
                    } else {
                        format!("{} stars", stars_text(tenths))
                    }
                }),
                Criterion::DrugCoverage => p
                    .drugs
                    .map(|has| if has { "Covers drugs".to_owned() } else { "No drug coverage".to_owned() }),
                Criterion::LowDrugDeductible => {
                    let d = p.drug_deductible();
                    let key = if p.figure("drug_deductible").kind == "unknown" {
                        "part_d_deductible"
                    } else {
                        "drug_deductible"
                    };
                    let text = match (d.amount(), d.kind.as_str()) {
                        (Some(cents), _) if best(criterion) => {
                            Some(format!("Lowest drug deductible of the {n}: {}", money(cents)))
                        }
                        (Some(cents), _) => Some(format!("Drug deductible {}", money(cents))),
                        (None, "none") => Some("No drug deductible".to_owned()),
                        _ => None,
                    };
                    list.extend(text.map(|t| reason(t, key)));
                    None
                }
                Criterion::Dental | Criterion::Vision | Criterion::Hearing | Criterion::Otc => {
                    let what = match criterion {
                        Criterion::Dental => "dental maximum",
                        Criterion::Vision => "eyewear allowance",
                        Criterion::Hearing => "hearing aid allowance",
                        _ => "OTC allowance",
                    };
                    match (fig.amount(), fig.kind.as_str()) {
                        (Some(cents), _) if best(criterion) => {
                            Some(format!("Highest {what} of the {n}: {}", money(cents)))
                        }
                        (Some(_), _) => Some(capital(&format!("{what} {}", fig.text()))),
                        (None, "yes") => Some(capital(&format!("{} covered", criterion.label()))),
                        (None, "none" | "no" | "not_covered") => Some(format!("No {}", criterion.label())),
                        _ => None,
                    }
                }
                Criterion::Fitness => fig.yes().map(|y| {
                    if y == 1 { "Fitness benefit".to_owned() } else { "No fitness benefit".to_owned() }
                }),
                Criterion::LowPcpCopay | Criterion::LowSpecialistCopay | Criterion::LowHospitalCost => {
                    let what = match criterion {
                        Criterion::LowPcpCopay => "primary care copay",
                        Criterion::LowSpecialistCopay => "specialist copay",
                        _ => "hospital cost",
                    };
                    match fig.kind.as_str() {
                        "unknown" => None,
                        _ if best(criterion) => Some(format!("Lowest {what} of the {n}: {}", fig.text())),
                        _ => Some(capital(&format!("{what}: {}", fig.text()))),
                    }
                }
                Criterion::PartBReduction => match fig.amount() {
                    Some(cents) if best(criterion) => {
                        Some(format!("Largest Part B reduction of the {n}: {} a month", money(cents)))
                    }
                    Some(cents) => Some(format!("Part B reduction {} a month", money(cents))),
                    None => None,
                },
                Criterion::KeepCurrentCarrier => {
                    if best(criterion) {
                        list.push(Reason {
                            text: "Same carrier as the current plan".into(),
                            figures: vec![],
                        });
                    }
                    None
                }
            };
            list.extend(made.map(|t| reason(t, key)));
        }
        out.insert(p.id.clone(), list);
    }
    out
}

fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// MARK: compare_plans_for

/// The fixed answer: the card is queued, whatever it will show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Queued {
    pub status: Status,
    pub comparison: Handle,
}

wire_types!(Queued);

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareArgs {
    person: String,
    year: Option<u16>,
    #[serde(default)]
    wants: Vec<String>,
    plan_type: Option<Cat>,
    max_premium: Option<f64>,
}

/// The plan year a comparison is for when the model names none: next year's from October 1, when
/// marketing for it starts (42 CFR 422.2263(a)).
pub fn default_year(today: NaiveDate) -> u16 {
    u16::try_from(lint::contract_year(today)).unwrap_or(2000)
}

fn compare_plans_for(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<CompareArgs>(input) else { return refuse(Code::InvalidInput) };
    let wants: Option<Vec<Criterion>> = a.wants.iter().map(|w| Criterion::of(w)).collect();
    let year = a.year.unwrap_or_else(|| default_year(ctx.today));
    let (Some(wants), true, true, true) = (
        wants,
        a.wants.len() <= Criterion::ALL.len(),
        Year::new(year).is_some(),
        a.max_premium.is_none_or(|m| m.is_finite() && m >= 0.0),
    ) else {
        return refuse(Code::InvalidInput);
    };
    let entry = match ctx.map.resolve(ctx.db(), &a.person, Prefix::Person) {
        Ok(entry) => entry,
        Err(HandleError::Vault(error)) => return Err(error),
        Err(_) => return refuse(Code::UnknownHandle),
    };
    // Only the user introduces a person.
    if entry.origin != Origin::User {
        return refuse(Code::UserOnly);
    }
    let Target::Record(customer) = entry.target else { return refuse(Code::UnknownHandle) };
    let criteria = Criteria { wants, plan_type: a.plan_type, max_premium: a.max_premium, include_snp: false };
    let id = assistant::new_comparison_id();
    let handle = ctx.mint(Prefix::Comparison, Target::Comparison(id.clone()))?;
    let criteria = serde_json::to_value(&criteria).map_err(|_| AppError::Storage)?;
    assistant::add_comparison(
        ctx.batch,
        &assistant::NewComparison {
            id: &id,
            conversation: &ctx.conversation,
            handle: &handle.to_string(),
            customer: &customer,
            year,
            criteria: &criteria,
        },
    )?;
    // Nothing is resolved or scored here: the card does that when it is shown.
    Ok(Sent::of(&Queued { status: Status::Shown, comparison: handle }))
}

pub const COMPARE_PLANS_FOR: Tool = Tool {
    name: "compare_plans_for",
    phase: 2,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &["rank_plans"],
    input: || {
        s::object(
            &[
                ("person", s::handle("p")),
                ("year", s::year()),
                // Criterion names are checked in Rust; `rank_plans` lists them, so every request carries them once.
                (
                    "wants",
                    json!({ "type": "array", "items": s::pattern("^[a-z0-9_]{3,24}$"), "maxItems": 15 }),
                ),
                ("plan_type", s::one_of(&["ma", "mapd", "pdp"])),
                ("max_premium", s::number()),
            ],
            &["person"],
        )
    },
    output: || {
        json!({ "oneOf": [
            s::record(&[("status", json!({ "const": "shown" })), ("comparison", s::handle("cmp"))]),
            s::record(&[("status", json!({ "const": "error" })), ("error", s::one_of(super::tools::CODES))]),
        ] })
    },
    run: compare_plans_for,
};

// MARK: the client, on the device

fn text_of(row: &[Sql], read: &Projection, column: &str) -> Option<String> {
    match read.at(column).and_then(|i| row.get(i)) {
        Some(Sql::Text(t)) if !t.trim().is_empty() => Some(t.clone()),
        _ => None,
    }
}

/// Where a client lives, as far as the record says: one county, or the counties to pick from.
enum Place {
    One(String),
    Choose(Vec<String>),
}

fn place_of(db: &Connection, customer: &str) -> Result<Place> {
    let found = CUSTOMERS.read_where(db, &[("id", Sql::Text(customer.to_owned()))])?;
    let Some(row) = found.first() else { return Ok(Place::Choose(vec![])) };
    if let Some(fips) = text_of(row, &CUSTOMERS, "county_fips").filter(|f| counties::known(f)) {
        return Ok(Place::One(fips));
    }
    let zip = text_of(row, &CUSTOMERS, "zip").unwrap_or_default();
    Ok(match counties::candidates(&zip) {
        [one] => Place::One((*one).to_owned()),
        many => Place::Choose(many.iter().map(|c| (*c).to_owned()).collect()),
    })
}

/// The client's current plan: the newest policy in force with a CMS plan ID, as CMS has it.
fn current_plan(db: &Connection, customer: &str, year: u16) -> Result<Option<Candidate>> {
    let p = POLICIES;
    let mut held: Vec<(String, String, Option<u16>)> = p
        .read_where(db, &[("customer_id", Sql::Text(customer.to_owned()))])?
        .iter()
        .filter(|r| text_of(r, &p, "status").as_deref() == Some("active"))
        .filter_map(|r| {
            let id = text_of(r, &p, "cms_id")?;
            let effective = text_of(r, &p, "effective_date").unwrap_or_default();
            let year = match p.at("plan_year").and_then(|i| r.get(i)) {
                Some(Sql::Integer(y)) => u16::try_from(*y).ok(),
                _ => None,
            };
            Some((effective, id, year))
        })
        .collect();
    held.sort();
    let Some((_, id, own_year)) = held.pop() else { return Ok(None) };
    if let Some(found) = cms::candidate(db, year, &id)? {
        return Ok(Some(found));
    }
    match own_year {
        Some(y) if y != year => cms::candidate(db, y, &id),
        _ => Ok(None),
    }
}

/// The plan categories a Scope of Appointment must cover. Medicare Advantage with or without drugs is one
/// product line on an SOA.
fn line(c: Cat) -> Cat {
    if c == Cat::Mapd { Cat::Ma } else { c }
}

/// Whether a Scope of Appointment covers these categories on a day, as the sales plan defines it (spec §7.5):
/// a known date still within 12 months, and every category among its plan types. With no category, any
/// current SOA counts.
pub fn soa_on_file(db: &Connection, customer: &str, needed: &[Cat], on: NaiveDate) -> Result<bool> {
    let types: BTreeMap<String, Cat> = PLAN_TYPES
        .read(db)?
        .iter()
        .filter_map(|r| {
            let id = text_of(r, &PLAN_TYPES, "id")?;
            Some((id, book::category(&text_of(r, &PLAN_TYPES, "name")?, None)))
        })
        .collect();
    let proofs = PROOFS.read_where(db, &[("customer_id", Sql::Text(customer.to_owned()))])?;
    let needed: BTreeSet<Cat> = needed.iter().map(|c| line(*c)).collect();
    Ok(proofs.iter().any(|r| {
        let Some(signed) = text_of(r, &PROOFS, "date").as_deref().and_then(parse_date) else { return false };
        let until = signed.checked_add_months(Months::new(12)).unwrap_or(signed);
        let ids: Vec<String> = text_of(r, &PROOFS, "plan_type_ids")
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let has: BTreeSet<Cat> = ids.iter().filter_map(|id| types.get(id)).map(|c| line(*c)).collect();
        signed <= on && on <= until && needed.iter().all(|c| has.contains(c))
    }))
}

// MARK: the stored comparison

/// The stored ranking: plan IDs in order, their reasons, the source handles, and how many plans passed the
/// filters and how many special needs plans were left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    pub plans: BTreeMap<String, Vec<Reason>>,
    /// `src_` handles in the comparison's conversation, for the Landscape file and the PBP files.
    pub landscape: String,
    pub pbp: String,
    pub considered: usize,
    pub hidden_snp: usize,
}

/// Scores a comparison for a county and stores the result. When the year has no CMS data here, only the
/// county is kept, so the card ranks once the data arrives.
fn score(db: &mut Connection, row: &assistant::Comparison, fips: &str) -> Result<()> {
    let criteria: Criteria = serde_json::from_value(row.criteria.clone()).unwrap_or_default();
    let Some(all) = cms::candidates(db, row.year, fips)? else {
        if row.county.as_deref() != Some(fips) {
            let batch = Batch::begin(db, "Nura")?;
            assistant::set_comparison(&batch, &row.id, &row! { "county_fips" => fips })?;
            batch.commit(None)?;
        }
        return Ok(());
    };
    let current = current_plan(db, &row.customer, row.year)?;
    let ranked = rank(all, &criteria, current.as_ref().map(|c| c.carrier.as_str()));
    let order: Vec<&str> = ranked.plans.iter().map(|p| p.plan.id.as_str()).collect();
    let batch = Batch::begin(db, "Nura")?;
    let map = HandleMap::new(&row.conversation);
    // A comparison ranked again, with a county picked or special needs plans switched, keeps its source
    // handles rather than minting two more each time.
    let before: Stored = row.reasons.clone().and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    let mint = |kept: &str, key: String| -> Result<String> {
        if !kept.is_empty() {
            return Ok(kept.to_owned());
        }
        map.mint(&batch, Minter::Tool, Prefix::Source, Target::Source(key)).map(|h| h.to_string()).map_err(
            |e| match e {
                HandleError::Vault(error) => error,
                _ => AppError::Storage,
            },
        )
    };
    let stored = Stored {
        plans: reasons(&ranked, &criteria),
        landscape: mint(&before.landscape, format!("cms_landscape:{}", row.year))?,
        pbp: mint(&before.pbp, format!("cms_pbp:{}", row.year))?,
        considered: ranked.considered,
        hidden_snp: ranked.hidden_snp,
    };
    let patch = row! {
        "county_fips" => fips,
        "ranked" => json!(order).to_string(),
        "reasons" => serde_json::to_string(&stored).map_err(|_| AppError::Storage)?,
    };
    assistant::set_comparison(&batch, &row.id, &patch)?;
    batch.commit(None)?;
    Ok(())
}

/// The plans of a stored ranking as CMS has them now, in order. A plan the data no longer holds is left out.
fn ranked_plans(db: &Connection, row: &assistant::Comparison) -> Result<Vec<Candidate>> {
    let order: Vec<String> =
        row.ranked.clone().and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    let mut out = vec![];
    for id in order {
        out.extend(cms::candidate(db, row.year, &id)?);
    }
    Ok(out)
}

// MARK: the card

/// A county the user can pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct County {
    pub fips: String,
    pub name: String,
}

/// One figure on the card, with its CMS source and contract year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardFigure {
    pub key: String,
    pub label: &'static str,
    pub text: String,
    /// The `src_` handle of its CMS file, rendered as a chip.
    pub source: String,
    pub year: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardReason {
    pub text: String,
    pub sources: Vec<String>,
    pub year: u16,
}

/// One ranked plan on the card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardPlan {
    pub id: String,
    pub name: String,
    pub carrier: String,
    pub plan_type: String,
    pub snp: bool,
    pub low_performing: bool,
    pub figures: Vec<CardFigure>,
    pub reasons: Vec<CardReason>,
    /// The change from the client's current plan: "Current plan", or premium and MOOP differences.
    pub change: Vec<String>,
}

/// What the card's compliance strip says (spec §7.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Strip {
    pub preparation: String,
    pub soa_on_file: bool,
    pub soa: &'static str,
    pub checklist: &'static [&'static str],
    pub checklist_note: &'static str,
    pub not_advice: String,
}

/// Quick Log as "Save to John's record" opens it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogPrefill {
    pub customer: String,
    pub type_id: String,
    pub type_name: &'static str,
    pub date: String,
    pub notes: String,
}

/// The draft "Draft a follow-up" opens, as `ai_draft_render` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FollowUp {
    pub ids: Vec<String>,
    pub channel: lint::Channel,
    pub purpose: lint::Purpose,
    pub template: &'static str,
    pub comparison: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    Ranked,
    /// The ZIP spans counties, or the record has no county: the user picks one.
    PickCounty,
    NoPlans,
    /// The plan year isn't loaded on this device.
    NoData,
    /// The client is in Trash or was merged.
    Unavailable,
}

/// The comparison card, read on the device with the client's real name. Nothing here goes to the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Card {
    pub id: String,
    pub conversation: String,
    pub state: CardState,
    pub customer: String,
    /// The client's first name, or their name.
    pub person: String,
    pub year: u16,
    pub county: Option<String>,
    pub counties: Vec<County>,
    pub header: String,
    pub criteria: Vec<&'static str>,
    pub include_snp: bool,
    pub hidden_snp: usize,
    pub plans: Vec<CardPlan>,
    pub current: Option<String>,
    pub health: &'static str,
    pub health_link: &'static str,
    pub strip: Strip,
    pub message: Option<String>,
    pub log: Option<LogPrefill>,
    pub follow_up: Option<FollowUp>,
}

pub const HEALTH: &str =
    "Nura can't check drugs or doctors. Use Medicare Plan Finder or the carrier's tools for that part.";
pub const PLAN_FINDER: &str = "https://www.medicare.gov/plan-compare";
pub const PREPARATION_LINE: &str =
    "Preparation only, not discussed with the client. Drugs, doctors and pharmacies not checked.";
pub const SOA_ON_FILE: &str = "A Scope of Appointment covering these plan types is on file.";
pub const SOA_MISSING: &str = "A Scope of Appointment covering these plan types is missing.";
/// The needs assessment of 42 CFR 422.2274(c)(12).
pub const CHECKLIST: &[&str] =
    &["Eligibility", "Providers", "Pharmacy", "Drugs", "Costs", "Premiums", "Benefits", "Health needs"];
pub const CHECKLIST_NOTE: &str =
    "The needs assessment counts as incomplete until eligibility, providers, drugs and pharmacy are checked.";
pub const UNAVAILABLE: &str = "This comparison's client is in Trash or was merged.";
/// The template "Draft a follow-up" fills in. Rust fills `{compared_plans}` from the stored comparison.
pub const FOLLOW_UP: &str = "Hi {first_name},\n\nHere are the plans we looked at, with figures from CMS:\n\n\
                             {compared_plans}\n\n{agent_name}\n{agent_phone}";

fn county_name(fips: &str) -> String {
    compare::county_text(fips)
}

/// The header: "Ranked on CMS figures for Hamilton County, OH, without drugs, doctors or pharmacies."
pub fn header(county: &str) -> String {
    format!("Ranked on CMS figures for {county}, without drugs, doctors or pharmacies.")
}

fn strip(person: &str, on_file: bool) -> Strip {
    Strip {
        preparation: format!(
            "For your preparation. Before you discuss plans with {person}, a Scope of Appointment covering \
             these plan types must be on file."
        ),
        soa_on_file: on_file,
        soa: if on_file { SOA_ON_FILE } else { SOA_MISSING },
        checklist: CHECKLIST,
        checklist_note: CHECKLIST_NOTE,
        not_advice: format!(
            "This isn't a recommendation to send. Anything you share with {person} is marketing and goes \
             through the draft lint."
        ),
    }
}

fn first_name(db: &Connection, customer: &str) -> Result<String> {
    Ok(assistant::labels(db, "customer_first", &[customer.to_owned()])?
        .into_iter()
        .next()
        .map(|(_, name)| name)
        .unwrap_or_default())
}

/// The card of a stored comparison. A comparison not yet ranked is ranked now, once its county is known.
pub fn card(db: &mut Connection, id: &str, today: NaiveDate) -> Result<Card> {
    let row = assistant::comparison(db, id)?.ok_or(AppError::NotFound)?;
    if row.ranked.is_none() && assistant::is_live(db, "customer", &row.customer)? {
        let fips = match (row.county.clone(), place_of(db, &row.customer)?) {
            (Some(f), _) | (None, Place::One(f)) => Some(f),
            (None, Place::Choose(_)) => None,
        };
        if let Some(fips) = fips {
            score(db, &row, &fips)?;
        }
    }
    let row = assistant::comparison(db, id)?.ok_or(AppError::NotFound)?;
    view(db, &row, today)
}

/// Picks the county for a comparison whose client's ZIP spans counties or has none, and ranks it.
pub fn pick_county(db: &mut Connection, id: &str, fips: &str, today: NaiveDate) -> Result<Card> {
    let row = assistant::comparison(db, id)?.ok_or(AppError::NotFound)?;
    if !counties::known(fips) {
        return crate::error::invalid("county_fips", crate::error::Reason::NotAllowed);
    }
    score(db, &row, fips)?;
    let row = assistant::comparison(db, id)?.ok_or(AppError::NotFound)?;
    view(db, &row, today)
}

/// "Include special needs plans" on the card: ranks again with or without them. The model never sees it.
pub fn include_snp(db: &mut Connection, id: &str, on: bool, today: NaiveDate) -> Result<Card> {
    let row = assistant::comparison(db, id)?.ok_or(AppError::NotFound)?;
    let mut criteria: Criteria = serde_json::from_value(row.criteria.clone()).unwrap_or_default();
    criteria.include_snp = on;
    let batch = Batch::begin(db, "Nura")?;
    let patch = row! {
        "criteria" => serde_json::to_string(&criteria).map_err(|_| AppError::Storage)?,
        "ranked" => Value::Null,
    };
    assistant::set_comparison(&batch, id, &patch)?;
    batch.commit(None)?;
    card(db, id, today)
}

fn empty_card(row: &assistant::Comparison, person: &str, state: CardState) -> Card {
    let criteria: Criteria = serde_json::from_value(row.criteria.clone()).unwrap_or_default();
    Card {
        id: row.id.clone(),
        conversation: row.conversation.clone(),
        state,
        customer: row.customer.clone(),
        person: person.to_owned(),
        year: row.year,
        county: row.county.as_deref().map(county_name),
        counties: vec![],
        header: String::new(),
        criteria: criteria.wanted().iter().map(|c| c.label()).collect(),
        include_snp: criteria.include_snp,
        hidden_snp: 0,
        plans: vec![],
        current: None,
        health: HEALTH,
        health_link: PLAN_FINDER,
        strip: strip(person, false),
        message: None,
        log: None,
        follow_up: None,
    }
}

fn change(plan: &Candidate, current: Option<&Candidate>) -> Vec<String> {
    let Some(current) = current else { return vec![] };
    if plan.id == current.id {
        return vec!["Current plan".to_owned()];
    }
    let mut out = vec![];
    let diff = |key: &str, what: &str, per: &str, more: &str, less: &str| -> Option<String> {
        let (Some(new), Some(old)) = (plan.figure(key).amount(), current.figure(key).amount()) else {
            return None;
        };
        Some(match new.cmp(&old) {
            std::cmp::Ordering::Equal => format!("Same {what} as the current plan"),
            std::cmp::Ordering::Greater => format!("{} {more}{per} than the current plan", money(new - old)),
            std::cmp::Ordering::Less => format!("{} {less}{per} than the current plan", money(old - new)),
        })
    };
    out.extend(diff("premium_total", "premium", " a month", "more", "less"));
    out.extend(diff("moop_in", "MOOP", "", "higher MOOP", "lower MOOP"));
    out
}

fn view(db: &Connection, row: &assistant::Comparison, today: NaiveDate) -> Result<Card> {
    let person = first_name(db, &row.customer)?;
    if !assistant::is_live(db, "customer", &row.customer)? {
        let mut out = empty_card(row, &person, CardState::Unavailable);
        out.person = String::new();
        out.strip = strip("the client", false);
        out.message = Some(UNAVAILABLE.to_owned());
        return Ok(out);
    }
    let criteria: Criteria = serde_json::from_value(row.criteria.clone()).unwrap_or_default();
    let current = current_plan(db, &row.customer, row.year)?;
    let Some(fips) = row.county.clone().filter(|_| row.ranked.is_some()) else {
        // Not ranked: a county to pick, or no data for the year.
        let picked = match (row.county.clone(), place_of(db, &row.customer)?) {
            (Some(f), _) | (None, Place::One(f)) => Some(f),
            (None, Place::Choose(c)) => {
                let mut out = empty_card(row, &person, CardState::PickCounty);
                let listed = if c.is_empty() { cms::area_counties(db, row.year)? } else { c };
                let mut counties: Vec<County> =
                    listed.into_iter().map(|fips| County { name: county_name(&fips), fips }).collect();
                counties.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.fips.cmp(&b.fips)));
                out.counties = counties;
                out.message = Some("Pick the client's county to rank the plans.".to_owned());
                return Ok(out);
            }
        };
        let mut out = empty_card(row, &person, CardState::NoData);
        out.county = picked.as_deref().map(county_name);
        out.message = Some(format!("No CMS plan data for {} on this device.", row.year));
        return Ok(out);
    };
    let stored: Stored = row.reasons.clone().and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    let plans = ranked_plans(db, row)?;
    let county = county_name(&fips);
    let mut out = empty_card(row, &person, CardState::Ranked);
    out.county = Some(county.clone());
    out.header = header(&county);
    out.hidden_snp = stored.hidden_snp;
    out.current = current.as_ref().map(|c| format!("{} ({}), {}", c.name, c.type_text(), c.carrier));
    let needed: Vec<Cat> = match criteria.plan_type {
        Some(t) => vec![t],
        None => plans.iter().map(Candidate::cat).collect::<BTreeSet<_>>().into_iter().collect(),
    };
    out.strip = strip(&person, soa_on_file(db, &row.customer, &needed, today)?);
    if plans.is_empty() {
        out.state = CardState::NoPlans;
        out.message = Some(format!("No plans found for {county} in {}.", row.year));
        return Ok(out);
    }
    for plan in &plans {
        // A reason cites this plan's own figure, so its chip names the file that figure came from.
        let source = |key: &str| -> String {
            if plan.figure(key).pbp { stored.pbp.clone() } else { stored.landscape.clone() }
        };
        let mut keys: Vec<&str> = vec!["premium_total", "moop_in", "stars_overall"];
        for c in criteria.wanted() {
            if let Some(k) = c.figure().filter(|k| !keys.contains(k)) {
                keys.push(k);
            }
        }
        for k in KEY_BENEFITS {
            if !keys.contains(k) {
                keys.push(k);
            }
        }
        let figures = keys
            .iter()
            .map(|k| {
                let fig = plan.figure(k);
                let src = if fig.pbp { stored.pbp.clone() } else { stored.landscape.clone() };
                CardFigure {
                    key: (*k).to_owned(),
                    label: figure_label(k),
                    text: fig.text(),
                    source: src,
                    year: row.year,
                }
            })
            .collect();
        let reasons = stored
            .plans
            .get(&plan.id)
            .into_iter()
            .flatten()
            .map(|r| CardReason {
                text: r.text.clone(),
                sources: r.figures.iter().map(|k| source(k)).collect::<BTreeSet<_>>().into_iter().collect(),
                year: row.year,
            })
            .collect();
        out.plans.push(CardPlan {
            id: plan.id.clone(),
            name: plan.name.clone(),
            carrier: plan.carrier.clone(),
            plan_type: plan.type_text(),
            snp: plan.snp.is_some(),
            low_performing: plan.low_performing,
            figures,
            reasons,
            change: change(plan, current.as_ref()),
        });
    }
    out.log = Some(LogPrefill {
        customer: row.customer.clone(),
        type_id: compare::activity_type_id(db)?.unwrap_or_else(|| compare::ACTIVITY_TYPE.to_owned()),
        type_name: compare::ACTIVITY_NAME,
        date: today.to_string(),
        notes: log_notes(today, &county, row.year, &criteria, &plans),
    });
    out.follow_up = Some(FollowUp {
        ids: vec![row.customer.clone()],
        channel: lint::Channel::Email,
        purpose: lint::Purpose::PlanInformation,
        template: FOLLOW_UP,
        comparison: row.id.clone(),
    });
    Ok(out)
}

fn figure_line(plan: &Candidate) -> String {
    let premium = plan.figure("premium_total").amount().map(|c| format!("premium {} a month", money(c)));
    let moop = plan.figure("moop_in").amount().map(|c| format!("MOOP {}", money(c)));
    let stars = plan.figure("stars_overall").stars().map(|t| format!("{} stars", stars_text(t)));
    [premium, moop, stars].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// The note "Save to John's record" puts in Quick Log: the date, county, criteria and the ranked plans
/// with their figures, then the preparation line. The user edits it before saving.
pub fn log_notes(today: NaiveDate, county: &str, year: u16, c: &Criteria, plans: &[Candidate]) -> String {
    let mut out = vec![
        format!("Plan comparison on {}", today.format("%B %-d, %Y")),
        format!("County: {county}"),
        format!("Plan year: {year}"),
        format!("Criteria: {}", c.wanted().iter().map(|w| w.label()).collect::<Vec<_>>().join(", ")),
        "Ranked plans, with CMS figures:".to_owned(),
    ];
    for (i, p) in plans.iter().enumerate() {
        let figures = figure_line(p);
        let tail = if figures.is_empty() { String::new() } else { format!(": {figures}") };
        out.push(format!("{}. {} ({}), {}, {}{tail}", i + 1, p.name, p.type_text(), p.carrier, p.id));
    }
    out.push(PREPARATION_LINE.to_owned());
    out.join("\n")
}

// MARK: {compared_plans}

/// The fixed table `{compared_plans}` becomes, and what the lint needs to know about its plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub customer: String,
    pub county: String,
    pub text: String,
    pub plans: Vec<String>,
    pub carriers: Vec<String>,
    pub low_performing: Vec<String>,
}

/// One figure's line: the label, the value, and its CMS source and contract year.
fn table_line(label: &str, fig: &Figure, year: u16) -> Option<String> {
    let source = if fig.pbp { "CMS plan benefits" } else { "CMS plan data" };
    match fig.kind.as_str() {
        "unknown" => None,
        _ => Some(format!("{label}: {} ({source}, contract year {year})", fig.text())),
    }
}

/// The `{compared_plans}` table of a stored comparison (spec §7.4): for each ranked plan its CMS name and
/// plan type, the carrier, the contract and plan ID, the premium, MOOP and the overall Star Rating as
/// "X out of 5 stars" with its contract year, the low-performing notice when CMS flags the plan, and the
/// source and contract year of each figure. It holds no model text. `None` until the comparison is ranked.
pub fn table(db: &Connection, id: &str) -> Result<Option<Table>> {
    let Some(row) = assistant::comparison(db, id)? else { return Ok(None) };
    let (Some(fips), Some(_)) = (&row.county, &row.ranked) else { return Ok(None) };
    let plans = ranked_plans(db, &row)?;
    if plans.is_empty() {
        return Ok(None);
    }
    let year = row.year;
    let mut lines = vec![];
    for (i, p) in plans.iter().enumerate() {
        if i > 0 {
            lines.push(String::new());
        }
        lines.push(format!(
            "{}. {} ({}), offered by {}, contract and plan ID {}",
            i + 1,
            p.name,
            p.type_text(),
            p.carrier,
            p.id
        ));
        lines.extend(table_line("Monthly premium", p.figure("premium_total"), year));
        lines.extend(table_line("In-network out-of-pocket maximum (MOOP)", p.figure("moop_in"), year));
        match p.figure("stars_overall").stars() {
            Some(t) => lines.push(format!(
                "Overall Star Rating: {} out of 5 stars for contract year {year} (CMS Star Ratings {year})",
                stars_text(t)
            )),
            None => lines.push(format!("Overall rating: not rated by CMS for contract year {year}")),
        }
        if p.low_performing {
            lines.push(
                "Low-performing notice: CMS marks this plan's contract as low-performing because its Part C or \
                 Part D summary rating was below 3 out of 5 in each of the last three years"
                    .to_owned(),
            );
        }
    }
    Ok(Some(Table {
        customer: row.customer.clone(),
        county: fips.clone(),
        text: lines.join("\n"),
        plans: plans.iter().map(|p| p.name.clone()).collect(),
        carriers: plans.iter().map(|p| p.carrier.clone()).collect::<BTreeSet<_>>().into_iter().collect(),
        low_performing: plans.iter().filter(|p| p.low_performing).map(|p| p.name.clone()).collect(),
    }))
}

/// The newest comparison of a conversation for a client, for a `{compared_plans}` draft the model asked for.
pub fn of_person(db: &Connection, conversation: &str, customer: &str) -> Result<Option<String>> {
    assistant::comparison_in(db, conversation, customer)
}

// MARK: commands

/// The card of a comparison, ranked now if it wasn't. It writes the ranking, so it runs as a write.
#[tauri::command]
pub async fn ai_comparison_card(shared: App<'_>, id: String) -> Result<Card> {
    write(&shared, move |db| card(db, &id, crate::records::today())).await
}

#[tauri::command]
pub async fn ai_comparison_county(shared: App<'_>, id: String, county_fips: String) -> Result<Card> {
    write(&shared, move |db| pick_county(db, &id, &county_fips, crate::records::today())).await
}

#[tauri::command]
pub async fn ai_comparison_snp(shared: App<'_>, id: String, on: bool) -> Result<Card> {
    write(&shared, move |db| include_snp(db, &id, on, crate::records::today())).await
}

/// "Ask about plans in a new conversation": an empty `public_only` conversation. Nothing is seeded.
pub fn public_conversation(db: &mut Connection) -> Result<String> {
    let batch = Batch::begin(db, "Nura")?;
    let id = assistant::start(&batch, true)?;
    batch.commit(None)?;
    Ok(id)
}

#[tauri::command]
pub async fn ai_comparison_public(shared: App<'_>) -> Result<String> {
    write(&shared, public_conversation).await
}

#[cfg(test)]
pub(crate) mod tests;
