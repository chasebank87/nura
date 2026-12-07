//! The CMS plan data tools (spec §7.2, `tools.md` §8). They read only public CMS tables, the county list and
//! the download's own state, through CMS-only projections. They copy the logic of `compare` without the
//! catalog join, so nothing the agent added to the catalog can reach their output.
//!
//! No customer input reaches them. A ZIP comes only as a `z_` from the user's text, resolves on the device,
//! and is refused once the conversation is about a person.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Local, TimeZone};
use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Code, Ctx, Mcp, Num, Tool, args, refuse, schema as s};
use crate::{
    ai::{
        agg::Unit,
        compare as comparison,
        handles::{HandleError, Target},
        outbound::Sent,
        project::{CMS_AREAS, CMS_DATASETS, CMS_DETAILS, CMS_FIGURES, CMS_PLANS, Where},
        wire::{
            Contract, ContractPlanId, Fips, Outcome, Period, Prefix, Public, RefText, Snp, SourceKind, Tier,
            Usps, Year, YearMonth, sanitize, wire_types,
        },
    },
    error::Result,
    records::{
        cms::{
            compare, download,
            figures::{self, FIGURES, Scope},
        },
        counties, matching,
    },
};

// ---- Reading the public tables ----

/// A plan's contract, plan and segment as stored.
type Key = [String; 3];

fn text(value: &Sql) -> Option<String> {
    match value {
        Sql::Text(t) => Some(t.clone()),
        _ => None,
    }
}

fn int(value: &Sql) -> Option<i64> {
    match value {
        Sql::Integer(n) => Some(*n),
        _ => None,
    }
}

fn year_is(year: u16) -> Where {
    ("plan_year", Sql::Integer(year.into()))
}

fn key_is(key: &Key) -> [Where; 3] {
    [
        ("contract", Sql::Text(key[0].clone())),
        ("plan", Sql::Text(key[1].clone())),
        ("segment", Sql::Text(key[2].clone())),
    ]
}

fn key_of(row: &[Sql]) -> Key {
    [1, 2, 3].map(|i| text(&row[i]).unwrap_or_default())
}

fn plan_id(key: &Key) -> Option<ContractPlanId> {
    ContractPlanId::parse(&key.join("-"))
}

/// One stored figure, as `cms_figure` holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    kind: String,
    low: Option<i64>,
    high: Option<i64>,
    per: Option<String>,
    days: Option<String>,
    note: Option<String>,
}

impl Stored {
    fn unknown(note: &str) -> Self {
        Stored {
            kind: "unknown".into(),
            low: None,
            high: None,
            per: None,
            days: None,
            note: Some(note.into()),
        }
    }

    fn amount(cents: i64) -> Self {
        Stored { kind: "amount".into(), low: Some(cents), note: None, ..Stored::unknown("") }
    }

    fn known(&self) -> bool {
        self.kind != "unknown"
    }
}

/// A plan's detail row. Plans from Nura's own CSV layout have none.
struct Detail {
    plan_type: Option<String>,
    snp: Option<String>,
    drugs: Option<bool>,
    pbp: bool,
}

/// One CMS plan with everything the tools show about it.
struct Plan {
    year: u16,
    key: Key,
    id: ContractPlanId,
    name: String,
    carrier: String,
    kind: String,
    premium: Option<i64>,
    detail: Option<Detail>,
    figures: BTreeMap<String, Stored>,
}

impl Plan {
    /// The figure as the comparison shows it. The logic of `compare::cell`.
    fn figure(&self, key: &str) -> Stored {
        if let Some(found) = self.figures.get(key) {
            return found.clone();
        }
        match &self.detail {
            None if key == "premium_total" => {
                self.premium.map_or_else(|| Stored::unknown("empty"), Stored::amount)
            }
            None => Stored::unknown("csv_only"),
            Some(_) => {
                let medical = FIGURES.iter().any(|f| f.key == key && f.scope == Scope::Medical);
                Stored::unknown(if medical && self.kind == "drug" { "drug_plan" } else { "not_stored" })
            }
        }
    }

    fn drugs(&self) -> Option<bool> {
        match &self.detail {
            Some(d) => d.drugs,
            None => (self.kind == "drug").then_some(true),
        }
    }

    fn snp(&self) -> Option<&str> {
        self.detail.as_ref().and_then(|d| d.snp.as_deref())
    }
}

/// Reads one plan with its detail and figures. `None` when the year doesn't have it.
fn plan(db: &rusqlite::Connection, year: u16, key: &Key) -> Result<Option<Plan>> {
    let tests: Vec<Where> = std::iter::once(year_is(year)).chain(key_is(key)).collect();
    let Some(row) = CMS_PLANS.read_where(db, &tests)?.pop() else { return Ok(None) };
    let Some(id) = plan_id(key) else { return Ok(None) };
    let detail = CMS_DETAILS.read_where(db, &tests)?.pop().map(|d| Detail {
        plan_type: text(&d[4]),
        snp: text(&d[5]),
        drugs: int(&d[6]).map(|n| n != 0),
        pbp: int(&d[7]).is_some_and(|n| n != 0),
    });
    let figures = CMS_FIGURES
        .read_where(db, &tests)?
        .into_iter()
        .filter_map(|f| {
            let stored = Stored {
                kind: text(&f[5])?,
                low: int(&f[6]),
                high: int(&f[7]),
                per: text(&f[8]),
                days: text(&f[9]),
                note: text(&f[10]),
            };
            Some((text(&f[4])?, stored))
        })
        .collect();
    Ok(Some(Plan {
        year,
        key: key.clone(),
        id,
        name: text(&row[4]).unwrap_or_default(),
        carrier: text(&row[5]).unwrap_or_default(),
        kind: text(&row[6]).unwrap_or_default(),
        premium: int(&row[7]),
        detail,
        figures,
    }))
}

/// The plans sold in a county, in id order.
fn county_keys(db: &rusqlite::Connection, year: u16, county: Fips) -> Result<Vec<Key>> {
    let tests = [year_is(year), ("county_fips", Sql::Text(county.to_string()))];
    let mut keys: Vec<Key> = CMS_AREAS.read_where(db, &tests)?.iter().map(|r| key_of(r)).collect();
    keys.sort();
    keys.dedup();
    Ok(keys)
}

/// The plans sold anywhere in a list of counties, each once, in id order.
fn area_keys(db: &rusqlite::Connection, year: u16, area: &[Fips]) -> Result<Vec<Key>> {
    let mut keys = BTreeSet::new();
    for county in area {
        keys.extend(county_keys(db, year, *county)?);
    }
    Ok(keys.into_iter().collect())
}

fn plans_of(db: &rusqlite::Connection, year: u16, keys: &[Key]) -> Result<Vec<Plan>> {
    let mut out = vec![];
    for key in keys {
        out.extend(plan(db, year, key)?);
    }
    Ok(out)
}

/// A loaded plan year, without its file names or import time.
struct Dataset {
    release: Option<String>,
    origin: String,
    pbp: bool,
}

fn dataset(db: &rusqlite::Connection, year: u16) -> Result<Option<Dataset>> {
    Ok(CMS_DATASETS.read_where(db, &[year_is(year)])?.pop().map(|r| Dataset {
        release: text(&r[1]),
        origin: text(&r[2]).unwrap_or_default(),
        pbp: int(&r[3]).is_some_and(|n| n != 0),
    }))
}

fn loaded_years(db: &rusqlite::Connection) -> Result<Vec<u16>> {
    let mut years: Vec<u16> = CMS_DATASETS
        .read(db)?
        .iter()
        .filter_map(|r| int(&r[0]).and_then(|y| u16::try_from(y).ok()))
        .collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    Ok(years)
}

// ---- Wire types ----

/// What a stored figure holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    Amount,
    AmountRange,
    Percent,
    PercentRange,
    Yes,
    No,
    None,
    NotCovered,
    Stars,
    #[serde(other)]
    Unknown,
}

/// How often an amount applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Per {
    #[serde(rename = "day")]
    Day,
    #[serde(rename = "stay")]
    Stay,
    #[serde(rename = "month")]
    Month,
    #[serde(rename = "3_months")]
    ThreeMonths,
    #[serde(rename = "6_months")]
    SixMonths,
    #[serde(rename = "year")]
    Year,
    #[serde(rename = "2_years")]
    TwoYears,
    #[serde(rename = "3_years")]
    ThreeYears,
    #[serde(other, rename = "other")]
    Other,
}

/// Why a value is unknown, or what else to know about it. A note the list doesn't name goes as `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Note {
    TooNew,
    NotEnoughData,
    NoPbp,
    NotInPbp,
    DiffersByCounty,
    Empty,
    Unreadable,
    NotAnswered,
    NotGiven,
    MedicareDefined,
    NoLimit,
    NotApplicable,
    NoOutOfNetwork,
    AndCoinsurance,
    VariesByHospital,
    StandardRetail,
    Comprehensive,
    ComprehensiveSeparate,
    WithEyeExams,
    SeparateLimits,
    PerEar,
    NoCostShare,
    NoDeductible,
    SharedWithOtherBenefits,
    CsvOnly,
    DrugPlan,
    NotStored,
    #[serde(other)]
    Other,
}

/// Reads a stored code as one of a closed enum's values.
fn closed<T: for<'de> Deserialize<'de>>(code: &str) -> Option<T> {
    serde_json::from_value(Value::String(code.to_owned())).ok()
}

macro_rules! figure_keys {
    ($($variant:ident = $key:literal),* $(,)?) => {
        /// A stored CMS figure, by the key `figures::FIGURES` gives it.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum FigureKey {
            $(#[serde(rename = $key)] $variant,)*
        }

        impl FigureKey {
            pub const ALL: &[FigureKey] = &[$(FigureKey::$variant),*];

            pub fn key(self) -> &'static str {
                match self {
                    $(FigureKey::$variant => $key,)*
                }
            }
        }
    };
}

figure_keys!(
    PremiumTotal = "premium_total",
    PremiumC = "premium_c",
    PremiumD = "premium_d",
    PartBReduction = "part_b_reduction",
    Deductible = "deductible",
    MoopIn = "moop_in",
    MoopCombined = "moop_combined",
    MoopOut = "moop_out",
    CopayPcp = "copay_pcp",
    CopaySpecialist = "copay_specialist",
    CopayEmergency = "copay_emergency",
    CopayUrgent = "copay_urgent",
    HospitalStay = "hospital_stay",
    Drugs = "drugs",
    PartDDeductible = "part_d_deductible",
    DrugDeductible = "drug_deductible",
    Tier1 = "tier_1",
    Tier2 = "tier_2",
    Tier3 = "tier_3",
    Tier4 = "tier_4",
    Tier5 = "tier_5",
    DentalMax = "dental_max",
    Eyewear = "eyewear",
    HearingAids = "hearing_aids",
    Otc = "otc",
    Fitness = "fitness",
    StarsOverall = "stars_overall",
    StarsC = "stars_c",
    StarsD = "stars_d",
);

impl FigureKey {
    fn of(key: &str) -> Option<FigureKey> {
        FigureKey::ALL.iter().copied().find(|k| k.key() == key)
    }

    /// Whether a lower value costs the customer less. Allowances and ratings are not costs.
    fn cost(self) -> bool {
        COSTS.contains(&self.key())
    }
}

/// The groups of the comparison, in order, each with its figures. Copied from `compare`.
const GROUPS: &[(GroupKey, &[&str])] = &[
    (
        GroupKey::Costs,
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
    (GroupKey::DoctorVisits, &["copay_pcp", "copay_specialist", "copay_emergency", "copay_urgent"]),
    (GroupKey::Hospital, &["hospital_stay"]),
    (
        GroupKey::Drugs,
        &["drugs", "part_d_deductible", "drug_deductible", "tier_1", "tier_2", "tier_3", "tier_4", "tier_5"],
    ),
    (GroupKey::Extras, &["dental_max", "eyewear", "hearing_aids", "otc", "fitness"]),
    (GroupKey::Ratings, &["stars_overall", "stars_c", "stars_d"]),
];

/// Rows where a lower value costs the customer less. Copied from `compare`.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKey {
    Costs,
    DoctorVisits,
    Hospital,
    Drugs,
    Extras,
    Ratings,
}

/// One figure of one plan: its kind, its numbers with figure handles, and where it came from. A part it
/// doesn't have is left out rather than sent as null, which keeps a plan's 29 figures small in a request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanValue {
    pub figure: FigureKey,
    pub kind: ValueKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low: Option<Num<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high: Option<Num<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per: Option<Per>,
    /// Days of a hospital interval, such as `1-5`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<RefText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<Note>,
    pub source: super::super::wire::Handle,
}

/// What kind of plan CMS lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Advantage,
    Drug,
    Other,
}

/// A county by its code and name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct County {
    pub fips: Fips,
    pub name: RefText,
}

/// One plan in a list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listed {
    pub id: ContractPlanId,
    pub year: Year,
    pub name: RefText,
    pub carrier: RefText,
    pub kind: PlanKind,
    pub plan_type: Option<RefText>,
    pub snp: Option<Snp>,
    pub drugs: Option<bool>,
    pub source: super::super::wire::Handle,
    pub premium: PlanValue,
    pub moop: PlanValue,
    pub stars: PlanValue,
    /// The figures the call asked for in `columns`.
    pub figures: Vec<PlanValue>,
}

/// The plans sold in a county.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Area {
    pub year: Year,
    pub county: Option<County>,
    /// The counties a typed ZIP can be in, when it is more than one. The user picks.
    pub candidates: Vec<County>,
    /// Every plan sold in the county, before filters.
    pub total: Option<Num<u64>>,
    /// Special needs plans that pass the other filters but are hidden.
    pub hidden_snp: Option<Num<u64>>,
    /// Plans that pass the filters, before the limit.
    pub matched: Option<Num<u64>>,
    pub types: Vec<RefText>,
    pub carriers: Vec<RefText>,
    pub plans: Vec<Listed>,
}

/// A plan in `plan_details`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Compared {
    pub id: ContractPlanId,
    pub name: RefText,
    pub carrier: RefText,
    pub kind: PlanKind,
    pub plan_type: Option<RefText>,
    pub snp: Option<Snp>,
    pub pbp: bool,
    /// False for a plan from Nura's own CSV layout, which has only name, carrier and premium.
    pub figures: bool,
    pub source: super::super::wire::Handle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridCell {
    #[serde(flatten)]
    pub value: PlanValue,
    /// The lowest cost in the row. Only when every value in the row is known and comparable.
    pub lowest: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub figure: FigureKey,
    /// Whether lower costs the customer less.
    pub cost: bool,
    /// Every plan has the same value.
    pub same: bool,
    pub cells: Vec<GridCell>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    pub key: GroupKey,
    pub rows: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Details {
    pub year: Year,
    pub plans: Vec<Compared>,
    pub groups: Vec<Group>,
    /// Rows where every plan has the same value.
    pub same: Num<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Rated,
    TooNew,
    NotEnoughData,
    NotRated,
}

/// CMS's low-performing icon: a Part C or Part D summary rating under 3 stars in each of the last three
/// years. `unknown` when a year isn't loaded or has no rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LowPerforming {
    Yes,
    No,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rated {
    pub id: ContractPlanId,
    pub name: RefText,
    pub carrier: RefText,
    pub source: super::super::wire::Handle,
    pub rating: Rating,
    pub overall: PlanValue,
    pub part_c: PlanValue,
    pub part_d: PlanValue,
    pub low_performing: LowPerforming,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stars {
    pub year: Year,
    pub total: Num<u64>,
    /// Best overall rating first, at most 50.
    pub plans: Vec<Rated>,
    /// Measure-level stars from the Star Ratings data tables, for the first few contracts listed. Empty
    /// while the public cache doesn't hold the year.
    pub contracts: Vec<ContractStars>,
}

/// Why a measure has stars or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasureState {
    Rated,
    TooNew,
    NotEnoughData,
    NotRated,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MeasureStars {
    /// CMS's measure id, such as `C01`.
    pub id: RefText,
    pub name: RefText,
    pub state: MeasureState,
    pub stars: Option<Num<u64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContractStars {
    pub contract: Contract,
    /// Whether the contract is on CMS's low-performing list for the year.
    pub cms_low_performing: LowPerforming,
    pub measures: Vec<MeasureStars>,
}

/// What a market summary groups by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    PlanType,
    Carrier,
    SnpType,
}

/// One group's value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupValue {
    PlanType(RefText),
    Carrier(RefText),
    SnpType(Snp),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summed {
    pub key: GroupValue,
    pub plans: Num<u64>,
    /// Over plans with a known premium. None when no plan in the group has one.
    pub min_premium: Option<Num<f64>>,
    pub median_premium: Option<Num<f64>>,
    pub zero_premium: Num<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub year: Year,
    pub county: Option<Fips>,
    pub state: Option<Usps>,
    pub by: By,
    pub plans: Num<u64>,
    pub groups: Vec<Summed>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Changed {
    pub id: ContractPlanId,
    pub name: RefText,
    pub carrier: RefText,
    pub source: super::super::wire::Handle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Delta {
    pub id: ContractPlanId,
    pub name: RefText,
    pub before: PlanValue,
    pub after: PlanValue,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Changes {
    pub from: Year,
    pub to: Year,
    pub county: Option<Fips>,
    pub state: Option<Usps>,
    pub added_count: Num<u64>,
    pub removed_count: Num<u64>,
    /// At most 50 of each list.
    pub added: Vec<Changed>,
    pub removed: Vec<Changed>,
    pub carriers_entering: Vec<RefText>,
    pub carriers_leaving: Vec<RefText>,
    pub premium: Vec<Delta>,
    pub moop: Vec<Delta>,
    pub stars: Vec<Delta>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub id: ContractPlanId,
    pub year: Year,
    pub name: RefText,
    pub carrier: RefText,
    pub kind: PlanKind,
    pub plan_type: Option<RefText>,
    pub snp: Option<Snp>,
    pub source: super::super::wire::Handle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Search {
    pub year: Year,
    pub total: Num<u64>,
    /// At most 50, by carrier and name.
    pub plans: Vec<Found>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServiceArea {
    pub id: ContractPlanId,
    pub year: Year,
    pub count: Num<u64>,
    /// States where the plan is sold in every county. Their counties aren't listed one by one.
    pub whole_states: Vec<Usps>,
    pub counties: Vec<County>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub fips: Fips,
    pub name: RefText,
    pub state: Usps,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Geo {
    pub total: Num<u64>,
    pub counties: Vec<Place>,
}

/// How a plan year was loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Csv,
    File,
    Download,
    #[serde(other)]
    Other,
}

/// Why the last download check stopped. Mirrors `download::Failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CmsFailure {
    Offline,
    Timeout,
    Redirect,
    TooLarge,
    Refused,
    Status,
    Moved,
    Unreadable,
    NoStates,
}

impl From<download::Failure> for CmsFailure {
    fn from(failure: download::Failure) -> Self {
        use download::Failure as F;
        match failure {
            F::Offline => CmsFailure::Offline,
            F::Timeout => CmsFailure::Timeout,
            F::Redirect => CmsFailure::Redirect,
            F::TooLarge => CmsFailure::TooLarge,
            F::Refused => CmsFailure::Refused,
            F::Status => CmsFailure::Status,
            F::Moved => CmsFailure::Moved,
            F::Unreadable => CmsFailure::Unreadable,
            F::NoStates => CmsFailure::NoStates,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadedYear {
    pub year: Year,
    pub release: Option<RefText>,
    pub origin: Origin,
    pub pbp: bool,
    pub plans: Num<u64>,
    pub counties: Num<u64>,
    /// Whole months since the import.
    pub months: Num<u64>,
    /// More than 12 months since the import.
    pub old: bool,
    /// Stored figures whose value is unknown.
    pub missing_figures: Num<u64>,
}

/// A new release the download kept for the user to look at, because it would leave data out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pending {
    pub id: super::super::wire::Handle,
    pub year: Year,
    pub release: RefText,
    pub dismissed: bool,
    pub lost_plans: Num<u64>,
    pub lost_counties: Num<u64>,
    pub lost_figures: Num<u64>,
    pub loses_pbp: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Download {
    pub on: bool,
    pub checked: Option<YearMonth>,
    pub succeeded: Option<YearMonth>,
    pub failure: Option<CmsFailure>,
    pub pending_reviews: Vec<Pending>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Freshness {
    /// Newest year first.
    pub years: Vec<LoadedYear>,
    pub download: Download,
}

/// One contract's enrollment in a county. CMS's blank (10 or fewer) goes as under 11.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContractEnrollment {
    pub contract: Contract,
    pub organization: RefText,
    pub plan_type: RefText,
    pub enrolled: Num<u64>,
}

/// MA enrollment and penetration for a county or a state, from CMS's monthly files.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stats {
    pub month: YearMonth,
    /// Medicare beneficiaries eligible in the area.
    pub eligibles: Num<u64>,
    /// Enrolled in Medicare Advantage.
    pub enrolled: Num<u64>,
    /// Percent of eligibles enrolled in Medicare Advantage.
    pub penetration: Num<f64>,
    /// Counties in the file for the area, and those where CMS left a count blank. A state's totals leave
    /// those blanks out.
    pub counties: Num<u64>,
    pub blank_counties: Num<u64>,
    /// For a county, its contracts by enrollment, at most 30.
    pub contracts: Vec<ContractEnrollment>,
}

wire_types!(
    ValueKind,
    Per,
    Note,
    FigureKey,
    GroupKey,
    PlanValue,
    PlanKind,
    County,
    Listed,
    Area,
    Compared,
    GridCell,
    Line,
    Group,
    Details,
    Rating,
    LowPerforming,
    Rated,
    Stars,
    By,
    GroupValue,
    Summed,
    Summary,
    Changed,
    Delta,
    Changes,
    Found,
    Search,
    ServiceArea,
    Place,
    Geo,
    Origin,
    CmsFailure,
    LoadedYear,
    Pending,
    Download,
    Freshness,
    MeasureState,
    MeasureStars,
    ContractStars,
    ContractEnrollment,
    Stats,
);

// ---- Building wire values ----

fn name(text: &str) -> RefText {
    sanitize(Public::Name, text)
}

fn county(fips: Fips) -> County {
    County { fips, name: name(&compare::county_text(&fips.to_string())) }
}

fn plan_kind(kind: &str) -> PlanKind {
    match kind {
        "advantage" => PlanKind::Advantage,
        "drug" => PlanKind::Drug,
        _ => PlanKind::Other,
    }
}

/// The special needs type from CMS's text, such as `D-SNP`.
fn snp(text: Option<&str>) -> Option<Snp> {
    match text?.trim().chars().next()?.to_ascii_uppercase() {
        'D' => Some(Snp::Dual),
        'C' => Some(Snp::Chronic),
        'I' => Some(Snp::Institutional),
        _ => None,
    }
}

/// A year that was checked already, or the first year a dataset can have.
fn year(year: u16) -> Year {
    Year::new(year).or_else(|| Year::new(2000)).unwrap_or_else(|| unreachable!("2000 is in range"))
}

/// Builds a result's values, minting a figure handle for each number.
struct Values<'c, 'a, 'b> {
    ctx: &'c Ctx<'a, 'b>,
    db_release: BTreeMap<u16, Option<String>>,
}

impl<'c, 'a, 'b> Values<'c, 'a, 'b> {
    fn new(ctx: &'c Ctx<'a, 'b>) -> Self {
        Values { ctx, db_release: BTreeMap::new() }
    }

    fn release(&mut self, year: u16) -> Result<Option<String>> {
        if let Some(found) = self.db_release.get(&year) {
            return Ok(found.clone());
        }
        let release = dataset(self.ctx.db(), year)?.and_then(|d| d.release);
        self.db_release.insert(year, release.clone());
        Ok(release)
    }

    /// The source handle for a year's Landscape data, or its PBP benefits.
    fn source(&mut self, year: u16, pbp: bool) -> Result<super::super::wire::Handle> {
        let release = self.release(year)?.map(|r| format!(", release {r}")).unwrap_or_default();
        let (key, label) = if pbp {
            (format!("cms_pbp:{year}"), format!("CMS plan benefits {year}{release}"))
        } else {
            (format!("cms_landscape:{year}"), format!("CMS plan data {year}{release}"))
        };
        self.ctx.source(&key, SourceKind::CmsLandscape, Tier::Gov, name(&label))
    }

    fn num(&self, value: f64, entity: String, year: u16, unit: Unit) -> Result<Num<f64>> {
        self.ctx.num(value, entity, year.to_string(), unit)
    }

    fn count(&self, value: usize, entity: String, period: String, unit: Unit) -> Result<Num<u64>> {
        self.ctx.num(value as u64, entity, period, unit)
    }

    /// One figure of a plan. `place` names the county when the result is about one.
    fn value(&mut self, plan: &Plan, figure: FigureKey, place: Option<Fips>) -> Result<PlanValue> {
        let stored = plan.figure(figure.key());
        let kind: ValueKind = closed(&stored.kind).unwrap_or(ValueKind::Unknown);
        let (unit, scale) = match kind {
            ValueKind::Amount | ValueKind::AmountRange => (Some(Unit::Dollars), 100.0),
            ValueKind::Percent | ValueKind::PercentRange => (Some(Unit::Percent), 100.0),
            ValueKind::Stars => (Some(Unit::Stars), 10.0),
            _ => (None, 1.0),
        };
        let at = place.map(|f| format!("@{f}")).unwrap_or_default();
        let number = |end: &str, raw: Option<i64>| -> Result<Option<Num<f64>>> {
            match (unit, raw) {
                (Some(unit), Some(raw)) => {
                    let entity = format!("{}{at}:{}:{end}", plan.id, figure.key());
                    Ok(Some(self.num(raw as f64 / scale, entity, plan.year, unit)?))
                }
                _ => Ok(None),
            }
        };
        let low = number("low", stored.low)?;
        let high = number("high", stored.high)?;
        let pbp =
            FIGURES.iter().any(|f| f.key == figure.key() && matches!(f.source, figures::Source::Pbp(_)))
                && plan.detail.is_some();
        Ok(PlanValue {
            figure,
            kind,
            low,
            high,
            per: stored.per.as_deref().and_then(closed),
            days: stored.days.as_deref().map(name),
            note: stored.note.as_deref().filter(|n| !n.is_empty()).and_then(closed),
            source: self.source(plan.year, pbp)?,
        })
    }
}

/// The plan year a CMS tool's result holds.
fn as_of(year: u16) -> Period {
    Period::PlanYear(self::year(year))
}

/// A value filter keeps a plan whose value is unknown or doesn't apply. A plan with no limit is never
/// under one. The logic of `compare::at_most`.
///
/// A limit is in dollars, or in stars for a rating. A figure such as a specialist visit can be a copay or
/// a coinsurance percent, and a percent can't be compared with dollars, so both `max` and `min` keep a
/// plan whose value is a percent, as they keep one whose value is unknown.
fn at_most(stored: &Stored, limit: Option<i64>) -> bool {
    match (limit, stored.kind.as_str()) {
        (Some(limit), "amount" | "amount_range" | "stars") => stored.low.is_some_and(|low| low <= limit),
        (Some(_), "none") => stored.note.as_deref() != Some("no_limit"),
        _ => true,
    }
}

fn at_least(stored: &Stored, floor: Option<i64>) -> bool {
    match (floor, stored.kind.as_str()) {
        (Some(floor), "amount" | "amount_range" | "stars") => stored.low.is_some_and(|low| low >= floor),
        _ => true,
    }
}

/// Known values first, in order. Values that don't apply come next, and unknown ones last.
fn sort_key(stored: &Stored, high_first: bool) -> (u8, i64) {
    match stored.kind.as_str() {
        "amount" | "amount_range" | "percent" | "percent_range" | "stars" => {
            let low = stored.low.unwrap_or_default();
            (0, if high_first { -low } else { low })
        }
        "unknown" => (2, 0),
        _ => (1, 0),
    }
}

/// Dollars, percents or stars as the stored whole number: cents, hundredths or tenths.
fn stored_units(figure: FigureKey, value: f64) -> i64 {
    let scale = if figure.key().starts_with("stars_") { 10.0 } else { 100.0 };
    (value * scale).round() as i64
}

/// The figures that `lowest` may compare. The logic of `compare::lowest`.
fn lowest(cells: &[Stored]) -> Vec<usize> {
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

fn ok(ctx: &Ctx, year: u16, data: impl super::super::wire::Wire) -> Result<Sent> {
    Ok(ctx.envelope(Outcome::Ok, as_of(year), Some(data)))
}

/// A year with no CMS data, or a plan the year doesn't have.
fn unavailable<T: super::super::wire::Wire>(ctx: &Ctx, period: Period) -> Result<Sent> {
    Ok(ctx.envelope::<Option<T>>(Outcome::Unavailable, period, None))
}

// ---- Places ----

/// Where a call asks about: a county, or the counties a typed ZIP can be in.
enum Asked {
    County(Fips),
    /// A ZIP that can be in several counties, or none the list knows.
    Choose(Vec<Fips>),
    Refused(Code),
}

/// Reads `county_fips` or a `z_`. A `z_` is refused once the conversation is about a person, and its
/// digits stay on the device.
fn place(ctx: &Ctx, fips: Option<&str>, zip: Option<&str>) -> Result<Asked> {
    match (fips, zip) {
        (Some(fips), None) => Ok(Fips::parse(fips).map_or(Asked::Refused(Code::InvalidInput), Asked::County)),
        (None, Some(_)) if ctx.flags.has_person => Ok(Asked::Refused(Code::HasPersonBlocksFilter)),
        (None, Some(zip)) => {
            let entry = match ctx.map.resolve(ctx.db(), zip, Prefix::Zip) {
                Ok(entry) => entry,
                Err(HandleError::Vault(error)) => return Err(error),
                Err(_) => return Ok(Asked::Refused(Code::UnknownHandle)),
            };
            let Target::Value(digits) = entry.target else { return Ok(Asked::Refused(Code::UnknownHandle)) };
            let found: Vec<Fips> =
                counties::candidates(&digits).iter().filter_map(|c| Fips::parse(c)).collect();
            if let [only] = found[..] {
                return Ok(Asked::County(only));
            }
            Ok(Asked::Choose(found))
        }
        _ => Ok(Asked::Refused(Code::InvalidInput)),
    }
}

/// A county, or every county of a state.
fn region(fips: Option<&str>, state: Option<&str>) -> Option<(Option<Fips>, Option<Usps>, Vec<Fips>)> {
    match (fips, state) {
        (Some(fips), None) => Fips::parse(fips).map(|f| (Some(f), None, vec![f])),
        (None, Some(state)) => {
            let usps = Usps::parse(state)?;
            let all = counties::of_state(state)?.iter().filter_map(|(f, _)| Fips::parse(f)).collect();
            Some((None, Some(usps), all))
        }
        _ => None,
    }
}

// ---- plans_in_area ----

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct AreaFilters {
    plan_type: Option<String>,
    drugs: Option<bool>,
    carrier: Option<String>,
    /// Dollars a month.
    max_premium: Option<f64>,
    /// Dollars a year.
    max_moop: Option<f64>,
    min_stars: Option<f64>,
    show_snp: bool,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Op {
    Max,
    Min,
    Is,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Wanted {
    Number(f64),
    Kind(ValueKind),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FigureFilter {
    figure: FigureKey,
    op: Op,
    value: Wanted,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AreaArgs {
    county_fips: Option<String>,
    zip: Option<String>,
    year: u16,
    #[serde(default)]
    filters: AreaFilters,
    #[serde(default)]
    figure_filters: Vec<FigureFilter>,
    #[serde(default)]
    columns: Vec<FigureKey>,
    sort: Option<FigureKey>,
    limit: Option<usize>,
}

/// The most plans one list returns.
const MOST: usize = 50;

fn keeps(plan: &Plan, filters: &AreaFilters, figure_filters: &[FigureFilter]) -> bool {
    let detail_type = plan.detail.as_ref().and_then(|d| d.plan_type.as_deref());
    let cents = |dollars: Option<f64>| dollars.map(|d| (d * 100.0).round() as i64);
    let tenths = |stars: Option<f64>| stars.map(|s| (s * 10.0).round() as i64);
    let stars = plan.figure("stars_overall");
    let basic = filters.plan_type.as_ref().is_none_or(|t| detail_type.is_none_or(|p| p == t))
        && filters.drugs.is_none_or(|d| plan.drugs().is_none_or(|has| has == d))
        && filters.carrier.as_ref().is_none_or(|c| *c == plan.carrier)
        && at_most(&plan.figure("premium_total"), cents(filters.max_premium))
        && at_most(&plan.figure("moop_in"), cents(filters.max_moop))
        && match (tenths(filters.min_stars), stars.kind.as_str()) {
            (Some(least), "stars") => stars.low.is_some_and(|s| s >= least),
            _ => true,
        };
    basic
        && figure_filters.iter().all(|f| {
            let stored = plan.figure(f.figure.key());
            match (f.op, &f.value) {
                (Op::Max, Wanted::Number(n)) => at_most(&stored, Some(stored_units(f.figure, *n))),
                (Op::Min, Wanted::Number(n)) => at_least(&stored, Some(stored_units(f.figure, *n))),
                // An unknown value is never removed by a filter.
                (Op::Is, Wanted::Kind(kind)) => {
                    !stored.known() || closed::<ValueKind>(&stored.kind) == Some(*kind)
                }
                _ => true,
            }
        })
}

fn plans_in_area(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<AreaArgs>(input) else { return refuse(Code::InvalidInput) };
    let limit = a.limit.unwrap_or(20);
    // `is` takes only the four kinds the schema lists. `ValueKind` reads any other string as `Unknown`.
    let mismatched = a.figure_filters.iter().any(|f| match (f.op, &f.value) {
        (Op::Is, Wanted::Kind(kind)) => {
            !matches!(kind, ValueKind::Yes | ValueKind::No | ValueKind::None | ValueKind::NotCovered)
        }
        (Op::Max | Op::Min, Wanted::Number(_)) => false,
        _ => true,
    });
    let long = |t: &Option<String>, most: usize| t.as_ref().is_some_and(|t| t.chars().count() > most);
    // The schema asks for at least one character.
    let empty = |t: &Option<String>| t.as_ref().is_some_and(String::is_empty);
    if Year::new(a.year).is_none()
        || !(1..=MOST).contains(&limit)
        || a.figure_filters.len() > 3
        || a.columns.len() > 6
        || mismatched
        || long(&a.filters.plan_type, 40)
        || long(&a.filters.carrier, 120)
        || empty(&a.filters.plan_type)
        || empty(&a.filters.carrier)
    {
        return refuse(Code::InvalidInput);
    }
    let fips = match place(ctx, a.county_fips.as_deref(), a.zip.as_deref())? {
        Asked::Refused(code) => return refuse(code),
        Asked::Choose(found) => {
            let area = Area {
                year: year(a.year),
                county: None,
                candidates: found.into_iter().map(county).collect(),
                total: None,
                hidden_snp: None,
                matched: None,
                types: vec![],
                carriers: vec![],
                plans: vec![],
            };
            let status = if area.candidates.is_empty() { Outcome::Unavailable } else { Outcome::Ok };
            return Ok(ctx.envelope(status, as_of(a.year), Some(area)));
        }
        Asked::County(fips) => fips,
    };
    if dataset(ctx.db(), a.year)?.is_none() {
        return unavailable::<Area>(ctx, as_of(a.year));
    }
    let plans = plans_of(ctx.db(), a.year, &county_keys(ctx.db(), a.year, fips)?)?;
    let mut types = BTreeSet::new();
    let mut carriers = BTreeSet::new();
    let mut hidden_snp = 0;
    let mut shown = vec![];
    for plan in &plans {
        types.extend(plan.detail.as_ref().and_then(|d| d.plan_type.clone()));
        carriers.insert(plan.carrier.clone());
        if !keeps(plan, &a.filters, &a.figure_filters) {
            continue;
        }
        if plan.snp().is_some() && !a.filters.show_snp {
            hidden_snp += 1;
            continue;
        }
        shown.push(plan);
    }
    let sort = a.sort.unwrap_or(FigureKey::PremiumTotal);
    let high_first = !sort.cost();
    shown.sort_by(|x, y| {
        let key = |p: &Plan| sort_key(&p.figure(sort.key()), high_first);
        key(x).cmp(&key(y)).then_with(|| (&x.carrier, &x.name, &x.key).cmp(&(&y.carrier, &y.name, &y.key)))
    });
    let mut values = Values::new(ctx);
    let entity = |part: &str| format!("plans_in_area@{fips}:{part}");
    let period = a.year.to_string();
    let mut area = Area {
        year: year(a.year),
        county: Some(county(fips)),
        candidates: vec![],
        total: Some(values.count(plans.len(), entity("total"), period.clone(), Unit::Plans)?),
        hidden_snp: Some(values.count(hidden_snp, entity("hidden_snp"), period.clone(), Unit::Plans)?),
        matched: Some(values.count(shown.len(), entity("matched"), period, Unit::Plans)?),
        types: types.iter().map(|t| name(t)).collect(),
        carriers: carriers.iter().map(|c| name(c)).collect(),
        plans: vec![],
    };
    for plan in shown.into_iter().take(limit) {
        let mut figures = vec![];
        for column in &a.columns {
            figures.push(values.value(plan, *column, Some(fips))?);
        }
        area.plans.push(Listed {
            id: plan.id,
            year: year(plan.year),
            name: name(&plan.name),
            carrier: name(&plan.carrier),
            kind: plan_kind(&plan.kind),
            plan_type: plan.detail.as_ref().and_then(|d| d.plan_type.as_deref()).map(name),
            snp: snp(plan.snp()),
            drugs: plan.drugs(),
            source: values.source(plan.year, false)?,
            premium: values.value(plan, FigureKey::PremiumTotal, Some(fips))?,
            moop: values.value(plan, FigureKey::MoopIn, Some(fips))?,
            stars: values.value(plan, FigureKey::StarsOverall, Some(fips))?,
            figures,
        });
    }
    ok(ctx, a.year, area)
}

fn figure_key_schema() -> Value {
    s::one_of(&FigureKey::ALL.iter().map(|k| k.key()).collect::<Vec<_>>())
}

fn value_kinds() -> Value {
    s::one_of(&[
        "amount",
        "amount_range",
        "percent",
        "percent_range",
        "yes",
        "no",
        "none",
        "not_covered",
        "stars",
        "unknown",
    ])
}

fn notes() -> Value {
    s::one_of(&[
        "too_new",
        "not_enough_data",
        "no_pbp",
        "not_in_pbp",
        "differs_by_county",
        "empty",
        "unreadable",
        "not_answered",
        "not_given",
        "medicare_defined",
        "no_limit",
        "not_applicable",
        "no_out_of_network",
        "and_coinsurance",
        "varies_by_hospital",
        "standard_retail",
        "comprehensive",
        "comprehensive_separate",
        "with_eye_exams",
        "separate_limits",
        "per_ear",
        "no_cost_share",
        "no_deductible",
        "shared_with_other_benefits",
        "csv_only",
        "drug_plan",
        "not_stored",
        "other",
    ])
}

fn value_fields() -> Vec<(&'static str, Value)> {
    vec![
        ("figure", figure_key_schema()),
        ("kind", value_kinds()),
        ("low", s::nullable(s::num())),
        ("high", s::nullable(s::num())),
        (
            "per",
            s::nullable(s::one_of(&[
                "day", "stay", "month", "3_months", "6_months", "year", "2_years", "3_years", "other",
            ])),
        ),
        ("days", s::nullable(s::ref_text())),
        ("note", s::nullable(notes())),
        ("source", s::handle("src")),
    ]
}

/// The parts every value has. The others are left out when the value lacks them.
const VALUE_REQUIRED: &[&str] = &["figure", "kind", "source"];

fn value_schema() -> Value {
    s::object(&value_fields(), VALUE_REQUIRED)
}

fn plan_kinds() -> Value {
    s::one_of(&["advantage", "drug", "other"])
}

fn snp_schema() -> Value {
    s::nullable(s::one_of(&["d_snp", "c_snp", "i_snp", "none"]))
}

fn county_schema() -> Value {
    s::record(&[("fips", s::fips()), ("name", s::ref_text())])
}

fn area_input() -> Value {
    let filters = s::object(
        &[
            ("plan_type", s::text(40)),
            ("drugs", s::boolean()),
            ("carrier", s::text(120)),
            ("max_premium", s::number()),
            ("max_moop", s::number()),
            ("min_stars", s::number()),
            ("show_snp", s::boolean()),
        ],
        &[],
    );
    // The figure keys are listed once, under `columns`. A filter's figure and the sort take the same keys,
    // checked when the arguments are read, which keeps every request about 800 bytes smaller.
    let key = || s::pattern("^[a-z0-9_]{2,20}$");
    let figure_filter = s::record(&[
        ("figure", key()),
        ("op", s::one_of(&["max", "min", "is"])),
        ("value", json!({ "anyOf": [s::number(), s::one_of(&["yes", "no", "none", "not_covered"])] })),
    ]);
    // One object, not a `oneOf` of two: the figure keys appear once, which keeps every request about 2 KB
    // smaller. Exactly one of `county_fips` and `zip` is checked in `place`.
    s::object(
        &[
            ("county_fips", s::fips()),
            ("zip", s::handle("z")),
            ("year", s::year()),
            ("filters", filters),
            ("figure_filters", s::array(figure_filter, 3)),
            ("columns", s::array(figure_key_schema(), 6)),
            ("sort", key()),
            ("limit", s::integer(1, MOST as i64)),
        ],
        &["year"],
    )
}

fn area_output() -> Value {
    let listed = s::record(&[
        ("id", s::plan_id()),
        ("year", s::year()),
        ("name", s::ref_text()),
        ("carrier", s::ref_text()),
        ("kind", plan_kinds()),
        ("plan_type", s::nullable(s::ref_text())),
        ("snp", snp_schema()),
        ("drugs", s::nullable(s::boolean())),
        ("source", s::handle("src")),
        ("premium", value_schema()),
        ("moop", value_schema()),
        ("stars", value_schema()),
        ("figures", s::array(value_schema(), 6)),
    ]);
    s::envelope(s::record(&[
        ("year", s::year()),
        ("county", s::nullable(county_schema())),
        ("candidates", s::array(county_schema(), 64)),
        ("total", s::nullable(s::num())),
        ("hidden_snp", s::nullable(s::num())),
        ("matched", s::nullable(s::num())),
        ("types", s::array(s::ref_text(), 64)),
        ("carriers", s::array(s::ref_text(), 500)),
        ("plans", s::array(listed, MOST)),
    ]))
}

pub const PLANS_IN_AREA: Tool = Tool {
    name: "plans_in_area",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["geo_lookup"],
    input: area_input,
    output: area_output,
    run: plans_in_area,
};

// ---- plan_details ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DetailArgs {
    plan_ids: Vec<String>,
    year: u16,
}

/// Parses public plan ids and reads them back as stored keys. `None` when one doesn't parse.
fn keys_of(ids: &[String]) -> Option<Vec<Key>> {
    ids.iter()
        .map(|id| {
            let parsed = ContractPlanId::parse(id)?.to_string();
            let mut parts = parsed.split('-').map(str::to_owned);
            Some([parts.next()?, parts.next()?, parts.next()?])
        })
        .collect()
}

fn plan_details(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<DetailArgs>(input) else { return refuse(Code::InvalidInput) };
    let unique = a.plan_ids.iter().collect::<BTreeSet<_>>().len() == a.plan_ids.len();
    let Some(keys) = keys_of(&a.plan_ids).filter(|k| (1..=compare::MOST).contains(&k.len()) && unique) else {
        return refuse(Code::InvalidInput);
    };
    if Year::new(a.year).is_none() {
        return refuse(Code::InvalidInput);
    }
    let plans = plans_of(ctx.db(), a.year, &keys)?;
    if plans.len() != keys.len() {
        return unavailable::<Details>(ctx, as_of(a.year));
    }
    let mut values = Values::new(ctx);
    let mut compared = vec![];
    for p in &plans {
        compared.push(Compared {
            id: p.id,
            name: name(&p.name),
            carrier: name(&p.carrier),
            kind: plan_kind(&p.kind),
            plan_type: p.detail.as_ref().and_then(|d| d.plan_type.as_deref()).map(name),
            snp: snp(p.snp()),
            pbp: p.detail.as_ref().is_some_and(|d| d.pbp),
            figures: p.detail.is_some(),
            source: values.source(p.year, false)?,
        });
    }
    let mut groups = vec![];
    let mut same = 0;
    for (key, figures) in GROUPS {
        let mut rows = vec![];
        for figure in figures.iter().filter_map(|f| FigureKey::of(f)) {
            let stored: Vec<Stored> = plans.iter().map(|p| p.figure(figure.key())).collect();
            let alike = stored.len() > 1 && stored.iter().all(|c| *c == stored[0]);
            same += usize::from(alike);
            let low = if figure.cost() { lowest(&stored) } else { vec![] };
            let mut cells = vec![];
            for (i, p) in plans.iter().enumerate() {
                cells.push(GridCell { value: values.value(p, figure, None)?, lowest: low.contains(&i) });
            }
            rows.push(Line { figure, cost: figure.cost(), same: alike, cells });
        }
        groups.push(Group { key: *key, rows });
    }
    let ids: Vec<String> = plans.iter().map(|p| p.id.to_string()).collect();
    let same = values.count(
        same,
        format!("plan_details:{}:same", ids.join("+")),
        a.year.to_string(),
        Unit::Plans,
    )?;
    ok(ctx, a.year, Details { year: year(a.year), plans: compared, groups, same })
}

fn detail_input() -> Value {
    s::record(&[
        (
            "plan_ids",
            json!({ "type": "array", "items": s::plan_id(), "minItems": 1, "maxItems": compare::MOST, "uniqueItems": true }),
        ),
        ("year", s::year()),
    ])
}

fn detail_output() -> Value {
    let plan = s::record(&[
        ("id", s::plan_id()),
        ("name", s::ref_text()),
        ("carrier", s::ref_text()),
        ("kind", plan_kinds()),
        ("plan_type", s::nullable(s::ref_text())),
        ("snp", snp_schema()),
        ("pbp", s::boolean()),
        ("figures", s::boolean()),
        ("source", s::handle("src")),
    ]);
    let mut cell = value_fields();
    cell.push(("lowest", s::boolean()));
    let line = s::record(&[
        ("figure", figure_key_schema()),
        ("cost", s::boolean()),
        ("same", s::boolean()),
        ("cells", s::array(s::object(&cell, &[VALUE_REQUIRED, &["lowest"]].concat()), compare::MOST)),
    ]);
    let group = s::record(&[
        ("key", s::one_of(&["costs", "doctor_visits", "hospital", "drugs", "extras", "ratings"])),
        ("rows", s::array(line, 16)),
    ]);
    s::envelope(s::record(&[
        ("year", s::year()),
        ("plans", s::array(plan, compare::MOST)),
        ("groups", s::array(group, 8)),
        ("same", s::num()),
    ]))
}

pub const PLAN_DETAILS: Tool = Tool {
    name: "plan_details",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["plans_in_area", "plan_search"],
    input: detail_input,
    output: detail_output,
    run: plan_details,
};

// ---- star_ratings ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StarArgs {
    contract_ids: Option<Vec<String>>,
    county_fips: Option<String>,
    year: u16,
}

fn contract(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 5 && b[0].is_ascii_uppercase() && b[1..].iter().all(u8::is_ascii_digit)
}

/// Whether a Part C or Part D summary rating is under 3 stars. `None` when it isn't rated.
fn under_three(stored: &Stored) -> Option<bool> {
    match stored.kind.as_str() {
        "stars" => stored.low.map(|tenths| tenths < 30),
        "none" => Some(false),
        _ => None,
    }
}

/// Whether CMS flags a plan low-performing, by its contract-plan-segment id, for the draft lint. A plan the
/// local CMS data doesn't hold is `Unknown`.
pub fn low_performing_id(db: &rusqlite::Connection, year: u16, id: &str) -> Result<LowPerforming> {
    let mut parts = id.trim().split('-').map(str::to_owned);
    let (Some(contract), Some(plan_no)) = (parts.next(), parts.next()) else {
        return Ok(LowPerforming::Unknown);
    };
    let key: Key = [contract, plan_no, parts.next().unwrap_or_else(|| "000".into())];
    match plan(db, year, &key)? {
        Some(found) => low_performing(db, &found),
        None => Ok(LowPerforming::Unknown),
    }
}

fn low_performing(db: &rusqlite::Connection, now: &Plan) -> Result<LowPerforming> {
    let mut years = vec![(now.figure("stars_c"), now.figure("stars_d"))];
    for back in 1..=2 {
        match now.year.checked_sub(back).map(|y| plan(db, y, &now.key)).transpose()?.flatten() {
            Some(then) => years.push((then.figure("stars_c"), then.figure("stars_d"))),
            None => years.push((Stored::unknown("not_stored"), Stored::unknown("not_stored"))),
        }
    }
    let part = |pick: fn(&(Stored, Stored)) -> &Stored| -> Option<bool> {
        let marks: Vec<Option<bool>> = years.iter().map(|y| under_three(pick(y))).collect();
        if marks.contains(&Some(false)) {
            Some(false)
        } else if marks.iter().all(|m| *m == Some(true)) {
            Some(true)
        } else {
            None
        }
    };
    Ok(match (part(|y| &y.0), part(|y| &y.1)) {
        (Some(true), _) | (_, Some(true)) => LowPerforming::Yes,
        (Some(false), Some(false)) => LowPerforming::No,
        _ => LowPerforming::Unknown,
    })
}

fn star_ratings(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<StarArgs>(input) else { return refuse(Code::InvalidInput) };
    if Year::new(a.year).is_none() {
        return refuse(Code::InvalidInput);
    }
    let keys = match (&a.contract_ids, &a.county_fips) {
        (Some(ids), None) if (1..=20).contains(&ids.len()) && ids.iter().all(|c| contract(c)) => {
            let mut keys = BTreeSet::new();
            for id in ids {
                let tests = [year_is(a.year), ("contract", Sql::Text(id.clone()))];
                keys.extend(CMS_PLANS.read_where(ctx.db(), &tests)?.iter().map(|r| key_of(r)));
            }
            keys.into_iter().collect::<Vec<_>>()
        }
        (None, Some(fips)) => match Fips::parse(fips) {
            Some(fips) => county_keys(ctx.db(), a.year, fips)?,
            None => return refuse(Code::InvalidInput),
        },
        _ => return refuse(Code::InvalidInput),
    };
    if dataset(ctx.db(), a.year)?.is_none() {
        return unavailable::<Stars>(ctx, as_of(a.year));
    }
    let mut plans = plans_of(ctx.db(), a.year, &keys)?;
    plans.sort_by(|x, y| {
        let key = |p: &Plan| sort_key(&p.figure("stars_overall"), true);
        key(x).cmp(&key(y)).then_with(|| (&x.carrier, &x.name, &x.key).cmp(&(&y.carrier, &y.name, &y.key)))
    });
    let mut values = Values::new(ctx);
    let scope = match &a.county_fips {
        Some(fips) => format!("@{fips}"),
        None => format!(":{}", a.contract_ids.unwrap_or_default().join("+")),
    };
    let total =
        values.count(plans.len(), format!("star_ratings{scope}:total"), a.year.to_string(), Unit::Plans)?;
    let mut rated = vec![];
    for p in plans.iter().take(MOST) {
        let overall = p.figure("stars_overall");
        let rating = match (overall.kind.as_str(), overall.note.as_deref()) {
            ("stars", _) => Rating::Rated,
            (_, Some("too_new")) => Rating::TooNew,
            (_, Some("not_enough_data")) => Rating::NotEnoughData,
            _ => Rating::NotRated,
        };
        rated.push(Rated {
            id: p.id,
            name: name(&p.name),
            carrier: name(&p.carrier),
            source: values.source(p.year, false)?,
            rating,
            overall: values.value(p, FigureKey::StarsOverall, None)?,
            part_c: values.value(p, FigureKey::StarsC, None)?,
            part_d: values.value(p, FigureKey::StarsD, None)?,
            low_performing: low_performing(ctx.db(), p)?,
        });
    }
    let contracts = measures(ctx, &values, a.year, &plans)?;
    ok(ctx, a.year, Stars { year: year(a.year), total, plans: rated, contracts })
}

/// How many contracts get their measures in one result.
const MEASURED: usize = 5;

/// The measure-level stars of the first contracts listed, from the public cache.
fn measures(ctx: &Ctx, values: &Values, year: u16, plans: &[Plan]) -> Result<Vec<ContractStars>> {
    let Some(cache) = super::news::cache(ctx)? else { return Ok(vec![]) };
    if !cache.has_stars(year.into())? {
        return Ok(vec![]);
    }
    let mut seen: Vec<&str> = vec![];
    for p in plans {
        if !seen.contains(&p.key[0].as_str()) {
            seen.push(&p.key[0]);
        }
    }
    let mut out = vec![];
    for id in seen.into_iter().take(MEASURED) {
        let Some(contract) = Contract::parse(id) else { continue };
        let mut measures = vec![];
        for m in cache.measures(year.into(), id)? {
            let state = match m.note.as_deref() {
                _ if m.stars.is_some() => MeasureState::Rated,
                Some("too_new") => MeasureState::TooNew,
                Some("not_enough_data") => MeasureState::NotEnoughData,
                _ => MeasureState::NotRated,
            };
            let stars = match m.stars.and_then(|n| u64::try_from(n).ok()) {
                Some(n) => {
                    Some(values.ctx.num(n, format!("{id}:{}", m.measure), year.to_string(), Unit::Stars)?)
                }
                None => None,
            };
            measures.push(MeasureStars { id: name(&m.measure), name: name(&m.name), state, stars });
        }
        let cms_low_performing = match cache.low_performing(year.into(), id)? {
            Some(true) => LowPerforming::Yes,
            Some(false) => LowPerforming::No,
            None => LowPerforming::Unknown,
        };
        out.push(ContractStars { contract, cms_low_performing, measures });
    }
    if !out.is_empty() {
        let label = name(&format!("CMS Star Ratings data tables {year}"));
        ctx.source(
            &format!("https://www.cms.gov{}", crate::ai::news::fetch::STARS),
            SourceKind::CmsLandscape,
            Tier::Gov,
            label,
        )?;
    }
    Ok(out)
}

fn star_input() -> Value {
    let contracts = json!({
        "type": "array", "items": s::pattern("^[A-Z][0-9]{4}$"), "minItems": 1, "maxItems": 20
    });
    json!({ "oneOf": [
        s::record(&[("contract_ids", contracts), ("year", s::year())]),
        s::record(&[("county_fips", s::fips()), ("year", s::year())]),
    ] })
}

fn star_output() -> Value {
    let rated = s::record(&[
        ("id", s::plan_id()),
        ("name", s::ref_text()),
        ("carrier", s::ref_text()),
        ("source", s::handle("src")),
        ("rating", s::one_of(&["rated", "too_new", "not_enough_data", "not_rated"])),
        ("overall", value_schema()),
        ("part_c", value_schema()),
        ("part_d", value_schema()),
        ("low_performing", s::one_of(&["yes", "no", "unknown"])),
    ]);
    let measure = s::record(&[
        ("id", s::ref_text()),
        ("name", s::ref_text()),
        ("state", s::one_of(&["rated", "too_new", "not_enough_data", "not_rated"])),
        ("stars", s::nullable(s::num())),
    ]);
    let contract = s::record(&[
        ("contract", s::pattern("^[EHRS][0-9]{4}$")),
        ("cms_low_performing", s::one_of(&["yes", "no", "unknown"])),
        ("measures", s::array(measure, 80)),
    ]);
    s::envelope(s::record(&[
        ("year", s::year()),
        ("total", s::num()),
        ("plans", s::array(rated, MOST)),
        ("contracts", s::array(contract, MEASURED)),
    ]))
}

pub const STAR_RATINGS: Tool = Tool {
    name: "star_ratings",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: star_input,
    output: star_output,
    run: star_ratings,
};

// ---- market_summary ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryArgs {
    county_fips: Option<String>,
    state: Option<String>,
    year: u16,
    by: By,
}

fn median(sorted: &[i64]) -> Option<f64> {
    let n = sorted.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(sorted[n / 2] as f64),
        _ => Some((sorted[n / 2 - 1] + sorted[n / 2]) as f64 / 2.0),
    }
}

fn market_summary(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<SummaryArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some((fips, state, area)) = region(a.county_fips.as_deref(), a.state.as_deref()) else {
        return refuse(Code::InvalidInput);
    };
    if Year::new(a.year).is_none() {
        return refuse(Code::InvalidInput);
    }
    if dataset(ctx.db(), a.year)?.is_none() {
        return unavailable::<Summary>(ctx, as_of(a.year));
    }
    let plans = plans_of(ctx.db(), a.year, &area_keys(ctx.db(), a.year, &area)?)?;
    let mut groups: BTreeMap<String, (GroupValue, Vec<&Plan>)> = BTreeMap::new();
    for p in &plans {
        let (sort, key) = match a.by {
            By::PlanType => match p.detail.as_ref().and_then(|d| d.plan_type.as_deref()) {
                Some(t) => (format!("0{t}"), GroupValue::PlanType(name(t))),
                None => ("1".to_owned(), GroupValue::Unknown),
            },
            By::Carrier => (format!("0{}", p.carrier), GroupValue::Carrier(name(&p.carrier))),
            By::SnpType => match (p.snp(), snp(p.snp())) {
                (None, _) => ("0none".to_owned(), GroupValue::SnpType(Snp::Standard)),
                (Some(_), Some(kind)) => (format!("0{kind:?}"), GroupValue::SnpType(kind)),
                (Some(_), None) => ("1".to_owned(), GroupValue::Unknown),
            },
        };
        groups.entry(sort).or_insert((key, vec![])).1.push(p);
    }
    let mut values = Values::new(ctx);
    let scope = fips.map_or_else(|| state.map(|s| s.to_string()).unwrap_or_default(), |f| f.to_string());
    let by = serde_json::to_value(a.by).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let period = a.year.to_string();
    let mut summed = vec![];
    for (sort, (key, members)) in groups {
        let entity = |part: &str| format!("market_summary@{scope}:{by}={sort}:{part}");
        let mut premiums: Vec<i64> = members
            .iter()
            .map(|p| p.figure("premium_total"))
            .filter(|f| f.kind == "amount")
            .filter_map(|f| f.low)
            .collect();
        premiums.sort_unstable();
        let zero = premiums.iter().filter(|c| **c == 0).count();
        let min_premium = match premiums.first() {
            Some(c) => Some(values.num(*c as f64 / 100.0, entity("min_premium"), a.year, Unit::Dollars)?),
            None => None,
        };
        let median_premium = match median(&premiums) {
            Some(c) => Some(values.num(c / 100.0, entity("median_premium"), a.year, Unit::Dollars)?),
            None => None,
        };
        summed.push(Summed {
            key,
            plans: values.count(members.len(), entity("plans"), period.clone(), Unit::Plans)?,
            min_premium,
            median_premium,
            zero_premium: values.count(zero, entity("zero_premium"), period.clone(), Unit::Plans)?,
        });
    }
    let total = values.count(plans.len(), format!("market_summary@{scope}:plans"), period, Unit::Plans)?;
    values.source(a.year, false)?;
    ok(
        ctx,
        a.year,
        Summary { year: year(a.year), county: fips, state, by: a.by, plans: total, groups: summed },
    )
}

fn region_input(rest: &[(&'static str, Value)], required: &[&'static str]) -> Value {
    let one = |place: (&'static str, Value)| {
        let mut props = vec![place.clone()];
        props.extend(rest.iter().cloned());
        let mut need = vec![place.0];
        need.extend(required);
        s::object(&props, &need)
    };
    json!({ "oneOf": [one(("county_fips", s::fips())), one(("state", s::usps()))] })
}

fn summary_input() -> Value {
    region_input(
        &[("year", s::year()), ("by", s::one_of(&["plan_type", "carrier", "snp_type"]))],
        &["year", "by"],
    )
}

fn summary_output() -> Value {
    let key = json!({ "oneOf": [
        s::record(&[("plan_type", s::ref_text())]),
        s::record(&[("carrier", s::ref_text())]),
        s::record(&[("snp_type", s::one_of(&["d_snp", "c_snp", "i_snp", "none"]))]),
        { "const": "unknown" },
    ] });
    let group = s::record(&[
        ("key", key),
        ("plans", s::num()),
        ("min_premium", s::nullable(s::num())),
        ("median_premium", s::nullable(s::num())),
        ("zero_premium", s::num()),
    ]);
    s::envelope(s::record(&[
        ("year", s::year()),
        ("county", s::nullable(s::fips())),
        ("state", s::nullable(s::usps())),
        ("by", s::one_of(&["plan_type", "carrier", "snp_type"])),
        ("plans", s::num()),
        ("groups", s::array(group, 1000)),
    ]))
}

pub const MARKET_SUMMARY: Tool = Tool {
    name: "market_summary",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["plans_in_area"],
    input: summary_input,
    output: summary_output,
    run: market_summary,
};

// ---- landscape_changes ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeArgs {
    county_fips: Option<String>,
    state: Option<String>,
    from_year: u16,
    to_year: u16,
}

fn listed(plans: Vec<&Plan>, values: &mut Values) -> Result<Vec<Changed>> {
    let mut out = vec![];
    for p in plans.into_iter().take(MOST) {
        out.push(Changed {
            id: p.id,
            name: name(&p.name),
            carrier: name(&p.carrier),
            source: values.source(p.year, false)?,
        });
    }
    Ok(out)
}

/// The plans of two years in one area, for comparing the plans sold in both.
struct Pair<'p> {
    before: &'p [Plan],
    after: &'p [Plan],
    /// Where each plan sits in `before`.
    was: &'p BTreeMap<Key, usize>,
    place: Option<Fips>,
}

impl Pair<'_> {
    /// Plans sold in both years whose known value of the figure changed, at most 50.
    fn deltas(&self, figure: FigureKey, values: &mut Values) -> Result<Vec<Delta>> {
        let mut out = vec![];
        for p in self.after {
            let Some(&i) = self.was.get(&p.key) else { continue };
            let old = &self.before[i];
            let (x, y) = (old.figure(figure.key()), p.figure(figure.key()));
            if x.known() && y.known() && x != y && out.len() < MOST {
                out.push(Delta {
                    id: p.id,
                    name: name(&p.name),
                    before: values.value(old, figure, self.place)?,
                    after: values.value(p, figure, self.place)?,
                });
            }
        }
        Ok(out)
    }
}

/// A year-over-year diff of the plans sold in an area. The pattern of `download::losses`: the two years'
/// plan ids are compared as sets, then the plans in both are compared figure by figure.
fn landscape_changes(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<ChangeArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some((fips, state, area)) = region(a.county_fips.as_deref(), a.state.as_deref()) else {
        return refuse(Code::InvalidInput);
    };
    if Year::new(a.from_year).is_none() || Year::new(a.to_year).is_none() || a.from_year == a.to_year {
        return refuse(Code::InvalidInput);
    }
    if dataset(ctx.db(), a.from_year)?.is_none() || dataset(ctx.db(), a.to_year)?.is_none() {
        return unavailable::<Changes>(ctx, as_of(a.to_year));
    }
    let before = plans_of(ctx.db(), a.from_year, &area_keys(ctx.db(), a.from_year, &area)?)?;
    let after = plans_of(ctx.db(), a.to_year, &area_keys(ctx.db(), a.to_year, &area)?)?;
    let index = |plans: &[Plan]| -> BTreeMap<Key, usize> {
        plans.iter().enumerate().map(|(i, p)| (p.key.clone(), i)).collect()
    };
    let (was, now) = (index(&before), index(&after));
    let carriers = |plans: &[Plan]| -> BTreeSet<String> { plans.iter().map(|p| p.carrier.clone()).collect() };
    let (had, has) = (carriers(&before), carriers(&after));
    let mut values = Values::new(ctx);
    let added: Vec<&Plan> = after.iter().filter(|p| !was.contains_key(&p.key)).collect();
    let removed: Vec<&Plan> = before.iter().filter(|p| !now.contains_key(&p.key)).collect();
    let scope = fips.map_or_else(|| state.map(|s| s.to_string()).unwrap_or_default(), |f| f.to_string());
    let period = format!("{}-{}", a.from_year, a.to_year);
    let added_count =
        values.count(added.len(), format!("landscape_changes@{scope}:added"), period.clone(), Unit::Plans)?;
    let removed_count =
        values.count(removed.len(), format!("landscape_changes@{scope}:removed"), period, Unit::Plans)?;
    let added = listed(added, &mut values)?;
    let removed = listed(removed, &mut values)?;
    let pair = Pair { before: &before, after: &after, was: &was, place: fips };
    let premium = pair.deltas(FigureKey::PremiumTotal, &mut values)?;
    let moop = pair.deltas(FigureKey::MoopIn, &mut values)?;
    let stars = pair.deltas(FigureKey::StarsOverall, &mut values)?;
    let changes = Changes {
        from: year(a.from_year),
        to: year(a.to_year),
        county: fips,
        state,
        added_count,
        removed_count,
        added,
        removed,
        carriers_entering: has.difference(&had).map(|c| name(c)).collect(),
        carriers_leaving: had.difference(&has).map(|c| name(c)).collect(),
        premium,
        moop,
        stars,
    };
    ok(ctx, a.to_year, changes)
}

fn change_input() -> Value {
    region_input(&[("from_year", s::year()), ("to_year", s::year())], &["from_year", "to_year"])
}

fn change_output() -> Value {
    let changed = s::record(&[
        ("id", s::plan_id()),
        ("name", s::ref_text()),
        ("carrier", s::ref_text()),
        ("source", s::handle("src")),
    ]);
    let delta = s::record(&[
        ("id", s::plan_id()),
        ("name", s::ref_text()),
        ("before", value_schema()),
        ("after", value_schema()),
    ]);
    s::envelope(s::record(&[
        ("from", s::year()),
        ("to", s::year()),
        ("county", s::nullable(s::fips())),
        ("state", s::nullable(s::usps())),
        ("added_count", s::num()),
        ("removed_count", s::num()),
        ("added", s::array(changed.clone(), MOST)),
        ("removed", s::array(changed, MOST)),
        ("carriers_entering", s::array(s::ref_text(), 500)),
        ("carriers_leaving", s::array(s::ref_text(), 500)),
        ("premium", s::array(delta.clone(), MOST)),
        ("moop", s::array(delta.clone(), MOST)),
        ("stars", s::array(delta, MOST)),
    ]))
}

pub const LANDSCAPE_CHANGES: Tool = Tool {
    name: "landscape_changes",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["data_freshness"],
    input: change_input,
    output: change_output,
    run: landscape_changes,
};

// ---- market_stats ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatsArgs {
    county_fips: Option<String>,
    state: Option<String>,
    month: Option<YearMonth>,
}

/// Most contracts listed for a county.
const CONTRACTS: usize = 30;

fn cms_count(value: Option<i64>) -> crate::ai::wire::Cell<u64> {
    match value.and_then(|n| u64::try_from(n).ok()) {
        Some(n) => crate::ai::agg::public(n),
        None => crate::ai::agg::cms_blank(),
    }
}

/// MA enrollment and penetration from CMS's monthly files in the public cache, with CMS's own blanks kept.
/// `unavailable` while Market news is off, or the month isn't stored.
fn market_stats(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<StatsArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some((fips, _, all)) = region(a.county_fips.as_deref(), a.state.as_deref()) else {
        return refuse(Code::InvalidInput);
    };
    let month = a.month.or_else(|| YearMonth::new(ctx.today.year() as u16, ctx.today.month() as u8));
    let Some(month) = month else { return refuse(Code::InvalidInput) };
    let Some(cache) = super::news::cache(ctx)? else {
        return unavailable::<Stats>(ctx, Period::Month(month));
    };
    let stored = cache.penetration_months()?;
    let wanted = match a.month {
        Some(m) => stored.iter().find(|s| **s == m.to_string()).cloned(),
        None => stored.first().cloned(),
    };
    let Some(found) = wanted.as_deref().and_then(YearMonth::parse) else {
        return unavailable::<Stats>(ctx, Period::Month(month));
    };
    let key = found.to_string();
    let codes: Vec<String> = all.iter().map(ToString::to_string).collect();
    let rows = cache.penetration(&key, &codes)?;
    if rows.is_empty() {
        return unavailable::<Stats>(ctx, Period::Month(found));
    }
    let place = fips.map_or_else(|| a.state.clone().unwrap_or_default(), |f| f.to_string());
    let count =
        |cell, what: &str, unit| ctx.figure::<u64>(cell, format!("{place}:{what}"), key.clone(), unit);
    let blank = rows.iter().filter(|r| r.enrolled.is_none() || r.eligibles.is_none()).count() as u64;
    let (eligibles, enrolled, penetration) = match (fips, rows.as_slice()) {
        (Some(_), [row]) => (
            cms_count(row.eligibles),
            cms_count(row.enrolled),
            row.penetration.map_or_else(crate::ai::agg::cms_blank, crate::ai::agg::public),
        ),
        _ => {
            let sum = |pick: fn(&crate::records::market::Penetration) -> Option<i64>| -> u64 {
                rows.iter()
                    .filter(|r| r.enrolled.is_some() && r.eligibles.is_some())
                    .filter_map(pick)
                    .map(|n| n.max(0) as u64)
                    .sum()
            };
            let (el, en) = (sum(|r| r.eligibles), sum(|r| r.enrolled));
            let share = if el == 0 {
                crate::ai::agg::cms_blank()
            } else {
                crate::ai::agg::public(((en as f64 / el as f64) * 10_000.0).round() / 100.0)
            };
            (crate::ai::agg::public(el), crate::ai::agg::public(en), share)
        }
    };
    let mut contracts = vec![];
    if let Some(f) = fips {
        let mut found_rows = cache.enrollment(&key, &[f.to_string()])?;
        found_rows.sort_by_key(|r| (std::cmp::Reverse(r.enrolled.unwrap_or(0)), r.contract.clone()));
        for r in found_rows.into_iter().take(CONTRACTS) {
            let Some(contract) = Contract::parse(&r.contract) else { continue };
            let enrolled = count(cms_count(r.enrolled), &format!("{}:enrolled", r.contract), Unit::People)?;
            contracts.push(ContractEnrollment {
                contract,
                organization: name(&r.organization),
                plan_type: name(&r.plan_type),
                enrolled,
            });
        }
    }
    let label = name(&format!("CMS MA State/County Penetration {key}"));
    ctx.source(
        &format!("https://www.cms.gov{}", crate::ai::news::fetch::PENETRATION),
        SourceKind::CmsLandscape,
        Tier::Gov,
        label,
    )?;
    let data = Stats {
        month: found,
        eligibles: count(eligibles, "eligibles", Unit::People)?,
        enrolled: count(enrolled, "enrolled", Unit::People)?,
        penetration: ctx.figure(penetration, format!("{place}:penetration"), key.clone(), Unit::Percent)?,
        counties: count(crate::ai::agg::public(rows.len() as u64), "counties", Unit::Counties)?,
        blank_counties: count(crate::ai::agg::public(blank), "blank_counties", Unit::Counties)?,
        contracts,
    };
    let stale = crate::ai::news::stale(&cache, crate::ai::news::Feed::Penetration)?;
    Ok(ctx.envelope(if stale { Outcome::Stale } else { Outcome::Ok }, Period::Month(found), Some(data)))
}

fn stats_input() -> Value {
    region_input(&[("month", s::month())], &[])
}

fn stats_output() -> Value {
    let contract = s::record(&[
        ("contract", s::pattern("^[EHRS][0-9]{4}$")),
        ("organization", s::ref_text()),
        ("plan_type", s::ref_text()),
        ("enrolled", s::num()),
    ]);
    s::envelope(s::record(&[
        ("month", s::month()),
        ("eligibles", s::num()),
        ("enrolled", s::num()),
        ("penetration", s::num()),
        ("counties", s::num()),
        ("blank_counties", s::num()),
        ("contracts", s::array(contract, CONTRACTS)),
    ]))
}

pub const MARKET_STATS: Tool = Tool {
    name: "market_stats",
    phase: 3,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: stats_input,
    output: stats_output,
    run: market_stats,
};

// ---- plan_search ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    text: String,
    year: u16,
    county_fips: Option<String>,
}

/// CMS plans whose name, carrier or id holds the text, without case. The logic of `cms::find` without
/// the catalog join.
fn plan_search(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<SearchArgs>(input) else { return refuse(Code::InvalidInput) };
    let wanted = a.text.trim().to_lowercase();
    if wanted.is_empty() || a.text.chars().count() > 60 || Year::new(a.year).is_none() {
        return refuse(Code::InvalidInput);
    }
    let within = match &a.county_fips {
        Some(fips) => match Fips::parse(fips) {
            Some(f) => Some(county_keys(ctx.db(), a.year, f)?.into_iter().collect::<BTreeSet<_>>()),
            None => return refuse(Code::InvalidInput),
        },
        None => None,
    };
    if dataset(ctx.db(), a.year)?.is_none() {
        return unavailable::<Search>(ctx, as_of(a.year));
    }
    let mut hits: Vec<(String, String, Key)> = CMS_PLANS
        .read_where(ctx.db(), &[year_is(a.year)])?
        .iter()
        .filter_map(|r| {
            let key = key_of(r);
            let (plan_name, carrier) = (text(&r[4]).unwrap_or_default(), text(&r[5]).unwrap_or_default());
            let found =
                [&plan_name, &carrier, &key.join("-")].iter().any(|t| t.to_lowercase().contains(&wanted));
            (found && within.as_ref().is_none_or(|w| w.contains(&key))).then_some((carrier, plan_name, key))
        })
        .collect();
    hits.sort();
    let mut values = Values::new(ctx);
    let total = values.count(
        hits.len(),
        format!("plan_search:{}:total", ctx.call),
        a.year.to_string(),
        Unit::Plans,
    )?;
    let mut plans = vec![];
    for (_, _, key) in hits.iter().take(MOST) {
        let Some(p) = plan(ctx.db(), a.year, key)? else { continue };
        plans.push(Found {
            id: p.id,
            year: year(p.year),
            name: name(&p.name),
            carrier: name(&p.carrier),
            kind: plan_kind(&p.kind),
            plan_type: p.detail.as_ref().and_then(|d| d.plan_type.as_deref()).map(name),
            snp: snp(p.snp()),
            source: values.source(p.year, false)?,
        });
    }
    ok(ctx, a.year, Search { year: year(a.year), total, plans })
}

fn search_input() -> Value {
    s::object(&[("text", s::text(60)), ("year", s::year()), ("county_fips", s::fips())], &["text", "year"])
}

fn search_output() -> Value {
    let found = s::record(&[
        ("id", s::plan_id()),
        ("year", s::year()),
        ("name", s::ref_text()),
        ("carrier", s::ref_text()),
        ("kind", plan_kinds()),
        ("plan_type", s::nullable(s::ref_text())),
        ("snp", snp_schema()),
        ("source", s::handle("src")),
    ]);
    s::envelope(s::record(&[("year", s::year()), ("total", s::num()), ("plans", s::array(found, MOST))]))
}

pub const PLAN_SEARCH: Tool = Tool {
    name: "plan_search",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: search_input,
    output: search_output,
    run: plan_search,
};

// ---- plan_service_area ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceArgs {
    plan_id: String,
    year: u16,
}

fn plan_service_area(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<ServiceArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some(key) = keys_of(std::slice::from_ref(&a.plan_id)).and_then(|mut k| k.pop()) else {
        return refuse(Code::InvalidInput);
    };
    if Year::new(a.year).is_none() {
        return refuse(Code::InvalidInput);
    }
    let Some(p) = plan(ctx.db(), a.year, &key)? else {
        return unavailable::<ServiceArea>(ctx, as_of(a.year));
    };
    let tests: Vec<Where> = std::iter::once(year_is(a.year)).chain(key_is(&key)).collect();
    let served: BTreeSet<String> =
        CMS_AREAS.read_where(ctx.db(), &tests)?.iter().filter_map(|r| text(&r[4])).collect();
    let mut by_state: BTreeMap<&'static str, Vec<Fips>> = BTreeMap::new();
    let mut known = 0;
    for fips in served.iter().filter_map(|f| Fips::parse(f)) {
        if let Some((_, state)) = counties::find(&fips.to_string()) {
            by_state.entry(state).or_default().push(fips);
            known += 1;
        }
    }
    let mut whole_states = vec![];
    let mut listed = vec![];
    for (state, served_here) in by_state {
        let all = counties::of_state(state).map_or(0, <[_]>::len);
        match Usps::parse(state) {
            Some(usps) if served_here.len() == all => whole_states.push(usps),
            _ => listed.extend(served_here.into_iter().map(county)),
        }
    }
    let mut values = Values::new(ctx);
    // Only counties the list knows, so the count matches the states and counties it names.
    let count =
        values.count(known, format!("{}:service_area:counties", p.id), a.year.to_string(), Unit::Counties)?;
    values.source(a.year, false)?;
    ok(ctx, a.year, ServiceArea { id: p.id, year: year(a.year), count, whole_states, counties: listed })
}

fn service_input() -> Value {
    s::record(&[("plan_id", s::plan_id()), ("year", s::year())])
}

fn service_output() -> Value {
    s::envelope(s::record(&[
        ("id", s::plan_id()),
        ("year", s::year()),
        ("count", s::num()),
        ("whole_states", s::array(s::usps(), 60)),
        ("counties", s::array(county_schema(), 3300)),
    ]))
}

pub const PLAN_SERVICE_AREA: Tool = Tool {
    name: "plan_service_area",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: service_input,
    output: service_output,
    run: plan_service_area,
};

// ---- geo_lookup ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GeoArgs {
    zip: Option<String>,
    county_name: Option<String>,
    state: Option<String>,
}

fn geo_lookup(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<GeoArgs>(input) else { return refuse(Code::InvalidInput) };
    let state = match a.state.as_deref() {
        Some(abbr) if Usps::parse(abbr).is_none() => return refuse(Code::InvalidInput),
        other => other,
    };
    let found: Vec<Fips> = match (&a.zip, &a.county_name, state) {
        (Some(zip), None, None) => match place(ctx, None, Some(zip))? {
            Asked::County(fips) => vec![fips],
            Asked::Choose(found) => found,
            Asked::Refused(code) => return refuse(code),
        },
        (None, Some(county), _) if (1..=60).contains(&county.trim().chars().count()) => {
            counties::named(county, state).iter().filter_map(|f| Fips::parse(f)).collect()
        }
        (None, None, Some(state)) => {
            counties::of_state(state).unwrap_or_default().iter().filter_map(|(f, _)| Fips::parse(f)).collect()
        }
        _ => return refuse(Code::InvalidInput),
    };
    let places: Vec<Place> = found
        .into_iter()
        .filter_map(|fips| {
            let (_, abbr) = counties::find(&fips.to_string())?;
            Some(Place { fips, name: county(fips).name, state: Usps::parse(abbr)? })
        })
        .collect();
    let month = YearMonth::new(ctx.today.year() as u16, ctx.today.month() as u8);
    let Some(month) = month else { return refuse(Code::InvalidInput) };
    let total = ctx.num(
        places.len() as u64,
        format!("geo_lookup:{}:total", ctx.call),
        month.to_string(),
        Unit::Counties,
    )?;
    let status = if places.is_empty() { Outcome::Unavailable } else { Outcome::Ok };
    Ok(ctx.envelope(status, Period::Month(month), Some(Geo { total, counties: places })))
}

fn geo_input() -> Value {
    json!({ "oneOf": [
        s::record(&[("zip", s::handle("z"))]),
        s::object(&[("county_name", s::text(60)), ("state", s::usps())], &["county_name"]),
        s::record(&[("state", s::usps())]),
    ] })
}

fn geo_output() -> Value {
    let place = s::record(&[("fips", s::fips()), ("name", s::ref_text()), ("state", s::usps())]);
    s::envelope(s::record(&[("total", s::num()), ("counties", s::array(place, 300))]))
}

pub const GEO_LOOKUP: Tool = Tool {
    name: "geo_lookup",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: geo_input,
    output: geo_output,
    run: geo_lookup,
};

// ---- data_freshness ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

fn month_of(seconds: Option<u64>) -> Option<YearMonth> {
    let at = Local.timestamp_opt(i64::try_from(seconds?).ok()?, 0).single()?.date_naive();
    YearMonth::new(u16::try_from(at.year()).ok()?, at.month() as u8)
}

/// The loaded plan years and the download's state. The states this device keeps are never sent; they
/// render as `⟦app.cms.states⟧`.
fn data_freshness(ctx: &Ctx, input: Value) -> Result<Sent> {
    if args::<NoArgs>(input).is_none() {
        return refuse(Code::InvalidInput);
    }
    let Some(month) = YearMonth::new(ctx.today.year() as u16, ctx.today.month() as u8) else {
        return refuse(Code::InvalidInput);
    };
    let db = ctx.db();
    let mut values = Values::new(ctx);
    let mut years = vec![];
    for y in loaded_years(db)? {
        let (Some(set), Some(when)) = (dataset(db, y)?, matching::dataset(db, y.into(), ctx.today)?) else {
            continue;
        };
        let plans = CMS_PLANS.read_where(db, &[year_is(y)])?.len();
        let counties = CMS_AREAS.distinct(db, "county_fips", &[year_is(y)])?.len();
        let missing = CMS_FIGURES.read_where(db, &[year_is(y), ("kind", Sql::Text("unknown".into()))])?.len();
        let entity = |part: &str| format!("data_freshness:{y}:{part}");
        let period = month.to_string();
        years.push(LoadedYear {
            year: year(y),
            release: set.release.as_deref().map(name),
            origin: closed(&set.origin).unwrap_or(Origin::Other),
            pbp: set.pbp,
            plans: values.count(plans, entity("plans"), period.clone(), Unit::Plans)?,
            counties: values.count(counties, entity("counties"), period.clone(), Unit::Counties)?,
            months: values.count(
                usize::try_from(when.months).unwrap_or(0),
                entity("months"),
                period.clone(),
                Unit::Months,
            )?,
            old: when.old,
            missing_figures: values.count(missing, entity("missing_figures"), period, Unit::Plans)?,
        });
        values.source(y, false)?;
    }
    let checks = download::checks(db)?;
    let mut pending = vec![];
    for review in &checks.reviews {
        let Some(y) = u16::try_from(review.year).ok().filter(|y| Year::new(*y).is_some()) else { continue };
        let id = ctx.mint(Prefix::ReleaseReview, Target::Record(review.year.to_string()))?;
        let entity = |part: &str| format!("data_freshness:review:{y}:{part}");
        let lost = &review.losses;
        let count = |n: u64, part: &str, unit: Unit| ctx.num(n, entity(part), y.to_string(), unit);
        pending.push(Pending {
            id,
            year: year(y),
            release: name(&review.release),
            dismissed: review.dismissed,
            lost_plans: count(lost.plans, "lost_plans", Unit::Plans)?,
            lost_counties: count(lost.counties, "lost_counties", Unit::Counties)?,
            lost_figures: count(lost.figures, "lost_figures", Unit::Figures)?,
            loses_pbp: lost.pbp,
        });
    }
    let download = Download {
        on: checks.on,
        checked: month_of(checks.checked_at),
        succeeded: month_of(checks.succeeded_at),
        failure: checks.failure.map(CmsFailure::from),
        pending_reviews: pending,
    };
    Ok(ctx.envelope(Outcome::Ok, Period::Month(month), Some(Freshness { years, download })))
}

fn freshness_input() -> Value {
    s::object(&[], &[])
}

fn freshness_output() -> Value {
    let loaded = s::record(&[
        ("year", s::year()),
        ("release", s::nullable(s::ref_text())),
        ("origin", s::one_of(&["csv", "file", "download", "other"])),
        ("pbp", s::boolean()),
        ("plans", s::num()),
        ("counties", s::num()),
        ("months", s::num()),
        ("old", s::boolean()),
        ("missing_figures", s::num()),
    ]);
    let pending = s::record(&[
        ("id", s::handle("cr")),
        ("year", s::year()),
        ("release", s::ref_text()),
        ("dismissed", s::boolean()),
        ("lost_plans", s::num()),
        ("lost_counties", s::num()),
        ("lost_figures", s::num()),
        ("loses_pbp", s::boolean()),
    ]);
    let failures = [
        "offline",
        "timeout",
        "redirect",
        "too_large",
        "refused",
        "status",
        "moved",
        "unreadable",
        "no_states",
    ];
    let download = s::record(&[
        ("on", s::boolean()),
        ("checked", s::nullable(s::month())),
        ("succeeded", s::nullable(s::month())),
        ("failure", s::nullable(s::one_of(&failures))),
        ("pending_reviews", s::array(pending, 100)),
    ]);
    s::envelope(s::record(&[("years", s::array(loaded, 100)), ("download", download)]))
}

pub const DATA_FRESHNESS: Tool = Tool {
    name: "data_freshness",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: freshness_input,
    output: freshness_output,
    run: data_freshness,
};

// ---- Plan comparison: candidates and rank_plans ----

/// A plan as `ai::compare` scores it: the figures it reads, each marked when it came from the PBP files.
fn candidate_of(db: &rusqlite::Connection, plan: &Plan) -> Result<comparison::Candidate> {
    let figures = comparison::FIGURE_KEYS
        .iter()
        .map(|key| {
            let stored = plan.figure(key);
            let pbp = plan.detail.is_some()
                && FIGURES.iter().any(|f| f.key == *key && matches!(f.source, figures::Source::Pbp(_)));
            let figure = comparison::Figure {
                kind: stored.kind,
                low: stored.low,
                high: stored.high,
                per: stored.per,
                days: stored.days,
                note: stored.note.filter(|n| !n.is_empty()),
                pbp,
            };
            (*key, figure)
        })
        .collect();
    Ok(comparison::Candidate {
        id: plan.id.to_string(),
        year: plan.year,
        name: plan.name.clone(),
        carrier: plan.carrier.clone(),
        kind: plan.kind.clone(),
        plan_type: plan.detail.as_ref().and_then(|d| d.plan_type.clone()),
        snp: plan.snp().map(str::to_owned),
        drugs: plan.drugs(),
        low_performing: low_performing(db, plan)? == LowPerforming::Yes,
        figures,
    })
}

/// The plans sold in a county in a year, each with its candidate, in id order. `None` when the year isn't
/// loaded.
fn scored_plans(
    db: &rusqlite::Connection,
    year: u16,
    county: Fips,
) -> Result<Option<Vec<(Plan, comparison::Candidate)>>> {
    if dataset(db, year)?.is_none() {
        return Ok(None);
    }
    let mut out = vec![];
    for plan in plans_of(db, year, &county_keys(db, year, county)?)? {
        let candidate = candidate_of(db, &plan)?;
        out.push((plan, candidate));
    }
    Ok(Some(out))
}

/// The candidates of a comparison: the plans sold in a county in a year. `None` when the year isn't loaded.
pub(in crate::ai) fn candidates(
    db: &rusqlite::Connection,
    year: u16,
    county: &str,
) -> Result<Option<Vec<comparison::Candidate>>> {
    let Some(fips) = Fips::parse(county) else { return Ok(Some(vec![])) };
    Ok(scored_plans(db, year, fips)?.map(|all| all.into_iter().map(|(_, c)| c).collect()))
}

/// One plan by its contract, plan and segment, such as a client's current plan. `None` when the year
/// doesn't have it.
pub(in crate::ai) fn candidate(
    db: &rusqlite::Connection,
    year: u16,
    id: &str,
) -> Result<Option<comparison::Candidate>> {
    let mut parts = id.trim().split('-').map(str::to_owned);
    let (Some(contract), Some(plan_no)) = (parts.next(), parts.next()) else { return Ok(None) };
    let key: Key = [contract, plan_no, parts.next().unwrap_or_else(|| "000".into())];
    match plan(db, year, &key)? {
        Some(found) => candidate_of(db, &found).map(Some),
        None => Ok(None),
    }
}

/// The counties a plan year has plans in, for the card's county picker when the client's record names none.
pub(in crate::ai) fn area_counties(db: &rusqlite::Connection, year: u16) -> Result<Vec<String>> {
    let found = CMS_AREAS.distinct(db, "county_fips", &[year_is(year)])?;
    let mut out: Vec<String> = found.iter().filter_map(text).collect();
    out.sort();
    Ok(out)
}

/// One plan `rank_plans` returns, with the criteria it does best on among the ranked plans.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RankedPlan {
    pub id: ContractPlanId,
    pub year: Year,
    pub name: RefText,
    pub carrier: RefText,
    pub kind: PlanKind,
    pub plan_type: Option<RefText>,
    pub source: super::super::wire::Handle,
    pub premium: PlanValue,
    pub moop: PlanValue,
    pub stars: PlanValue,
    /// The figures the criteria score, apart from premium, MOOP and stars.
    pub figures: Vec<PlanValue>,
    pub best_for: Vec<comparison::Criterion>,
}

/// The ranked plans of a county.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RankedArea {
    pub year: Year,
    pub county: Option<County>,
    /// The counties a typed ZIP can be in, when it is more than one. The user picks.
    pub candidates: Vec<County>,
    /// Plans that passed the filters, before the top 8.
    pub considered: Option<Num<u64>>,
    /// Special needs plans left out.
    pub hidden_snp: Option<Num<u64>>,
    pub plans: Vec<RankedPlan>,
}

wire_types!(RankedPlan, RankedArea);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RankArgs {
    county_fips: Option<String>,
    zip: Option<String>,
    year: u16,
    wants: Vec<comparison::Criterion>,
    plan_type: Option<super::super::wire::Cat>,
    max_premium: Option<f64>,
}

fn rank_plans(ctx: &Ctx, input: Value) -> Result<Sent> {
    // A county and criteria never sit beside a person, whatever the arguments.
    if ctx.flags.has_person {
        return refuse(Code::HasPersonBlocksFilter);
    }
    let Some(a) = args::<RankArgs>(input) else { return refuse(Code::InvalidInput) };
    if Year::new(a.year).is_none()
        || a.wants.len() > comparison::Criterion::ALL.len()
        || a.wants.contains(&comparison::Criterion::KeepCurrentCarrier)
        || a.max_premium.is_some_and(|m| !m.is_finite() || m < 0.0)
    {
        return refuse(Code::InvalidInput);
    }
    let fips = match place(ctx, a.county_fips.as_deref(), a.zip.as_deref())? {
        Asked::Refused(code) => return refuse(code),
        Asked::Choose(found) => {
            let area = RankedArea {
                year: year(a.year),
                county: None,
                candidates: found.into_iter().map(county).collect(),
                considered: None,
                hidden_snp: None,
                plans: vec![],
            };
            let status = if area.candidates.is_empty() { Outcome::Unavailable } else { Outcome::Ok };
            return Ok(ctx.envelope(status, as_of(a.year), Some(area)));
        }
        Asked::County(fips) => fips,
    };
    let Some(all) = scored_plans(ctx.db(), a.year, fips)? else {
        return unavailable::<RankedArea>(ctx, as_of(a.year));
    };
    let criteria = comparison::Criteria {
        wants: a.wants,
        plan_type: a.plan_type,
        max_premium: a.max_premium,
        include_snp: false,
    };
    let (plans, candidates): (Vec<Plan>, Vec<comparison::Candidate>) = all.into_iter().unzip();
    let ranked = comparison::rank(candidates, &criteria, None);
    let mut values = Values::new(ctx);
    let entity = |part: &str| format!("rank_plans@{fips}:{part}");
    let period = a.year.to_string();
    let mut area = RankedArea {
        year: year(a.year),
        county: Some(county(fips)),
        candidates: vec![],
        considered: Some(values.count(
            ranked.considered,
            entity("considered"),
            period.clone(),
            Unit::Plans,
        )?),
        hidden_snp: Some(values.count(ranked.hidden_snp, entity("hidden_snp"), period, Unit::Plans)?),
        plans: vec![],
    };
    let shown = [FigureKey::PremiumTotal, FigureKey::MoopIn, FigureKey::StarsOverall];
    for scored in &ranked.plans {
        let Some(plan) = plans.iter().find(|p| p.id.to_string() == scored.plan.id) else { continue };
        let mut figures = vec![];
        for c in criteria.wanted() {
            let Some(key) = c.figure().and_then(FigureKey::of) else { continue };
            if !shown.contains(&key) && !figures.iter().any(|f: &PlanValue| f.figure == key) {
                figures.push(values.value(plan, key, Some(fips))?);
            }
        }
        area.plans.push(RankedPlan {
            id: plan.id,
            year: year(plan.year),
            name: name(&plan.name),
            carrier: name(&plan.carrier),
            kind: plan_kind(&plan.kind),
            plan_type: plan.detail.as_ref().and_then(|d| d.plan_type.as_deref()).map(name),
            source: values.source(plan.year, false)?,
            premium: values.value(plan, FigureKey::PremiumTotal, Some(fips))?,
            moop: values.value(plan, FigureKey::MoopIn, Some(fips))?,
            stars: values.value(plan, FigureKey::StarsOverall, Some(fips))?,
            figures,
            best_for: scored.best_for.clone(),
        });
    }
    ok(ctx, a.year, area)
}

/// The criteria `rank_plans` scores. `keep_current_carrier` needs a client, so only `compare_plans_for` takes it.
fn criteria_schema() -> Value {
    let names: Vec<&str> = comparison::Criterion::ALL
        .iter()
        .filter(|c| **c != comparison::Criterion::KeepCurrentCarrier)
        .map(|c| c.name())
        .collect();
    s::array(s::one_of(&names), 14)
}

fn rank_input() -> Value {
    s::object(
        &[
            ("county_fips", s::fips()),
            ("zip", s::handle("z")),
            ("year", s::year()),
            ("wants", criteria_schema()),
            ("plan_type", s::one_of(&["ma", "mapd", "pdp"])),
            ("max_premium", s::number()),
        ],
        &["year", "wants"],
    )
}

fn rank_output() -> Value {
    let criteria: Vec<&str> = comparison::Criterion::ALL.iter().map(|c| c.name()).collect();
    let ranked = s::record(&[
        ("id", s::plan_id()),
        ("year", s::year()),
        ("name", s::ref_text()),
        ("carrier", s::ref_text()),
        ("kind", plan_kinds()),
        ("plan_type", s::nullable(s::ref_text())),
        ("source", s::handle("src")),
        ("premium", value_schema()),
        ("moop", value_schema()),
        ("stars", value_schema()),
        ("figures", s::array(value_schema(), 14)),
        ("best_for", s::array(s::one_of(&criteria), 15)),
    ]);
    s::envelope(s::record(&[
        ("year", s::year()),
        ("county", s::nullable(county_schema())),
        ("candidates", s::array(county_schema(), 64)),
        ("considered", s::nullable(s::num())),
        ("hidden_snp", s::nullable(s::num())),
        ("plans", s::array(ranked, comparison::MOST)),
    ]))
}

pub const RANK_PLANS: Tool = Tool {
    name: "rank_plans",
    phase: 2,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["geo_lookup"],
    input: rank_input,
    output: rank_output,
    run: rank_plans,
};

#[cfg(test)]
mod tests;
