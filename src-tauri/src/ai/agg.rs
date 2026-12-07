//! The release policy for aggregates (spec §4.3, `tools.md` §5.3 and §7.4). It decides which book figures
//! the model may see, and it is the only maker of a `Cell`. Tools, the digest and MCP all release through it.
//!
//! - k = 11 on distinct people. A figure with 1 to 10 people behind it goes as `{"lt": 11}`; zero stays zero.
//! - The complement rule, secondary suppression, the rate rule, the small-base rule and the release ledger
//!   stop a hidden group from coming back by subtraction.
//! - A conversation reads one pinned snapshot, from a copy each device keeps at the cut.
//! - Each release also keeps the exact figures for the local chart.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize, Serializer, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{
    project::{self, Projection},
    wire::{
        Band, Cat, Cell, Dim, Outcome, Period, Quarter, UNDER, Warning, Wire, YearMonth, Zip3, sealed,
        wire_types,
    },
};
use crate::{
    error::{AppError, Result},
    records::{
        Batch,
        assistant::{self, Pinned},
    },
    sync,
};

/// The smallest group a released figure may describe.
pub const K: u64 = UNDER;

/// The caption under every chart a release draws.
pub const CAPTION: &str = "Nura saw these numbers with groups under 11 hidden.";

/// A group of 1 to 10 people, the size k hides.
fn small(people: u64) -> bool {
    (1..K).contains(&people)
}

/// Why a call is refused. The tool gets the fixed code and the model can explain it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Rejected {
    /// More than two dimensions in one breakdown.
    TooManyDims,
    /// More than two filters in one call, or more than four predicates with the set's lineage.
    TooManyFilters,
    SnpWithAgeBand,
    /// Long-term care interest with an age band or a county.
    LtcWithAgeOrCounty,
    /// The conversation is about one person, and this filter or dimension could point at them.
    HasPersonBlocksFilter,
    /// A period more than 36 months back or more than 12 months ahead.
    PeriodOutOfRange,
}

/// The name of a dimension, without its value. A breakdown groups by these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    State,
    County,
    Zip3,
    AgeBand,
    PlanCategory,
    SnpType,
    CmsPlan,
    Carrier,
    PlanYear,
    Month,
    Quarter,
    Status,
    Standing,
    Channel,
    EventKind,
    TaskPurpose,
    Interest,
    DocCategory,
    Event,
    Venue,
    Weekday,
    CatalogPlan,
    Playbook,
}

impl Axis {
    pub fn of(dim: &Dim) -> Axis {
        match dim {
            Dim::State(_) => Axis::State,
            Dim::County(_) => Axis::County,
            Dim::Zip3(_) => Axis::Zip3,
            Dim::AgeBand(_) => Axis::AgeBand,
            Dim::PlanCategory(_) => Axis::PlanCategory,
            Dim::SnpType(_) => Axis::SnpType,
            Dim::CmsPlan(_) => Axis::CmsPlan,
            Dim::Carrier(_) => Axis::Carrier,
            Dim::PlanYear(_) => Axis::PlanYear,
            Dim::Month(_) => Axis::Month,
            Dim::Quarter(_) => Axis::Quarter,
            Dim::Status(_) => Axis::Status,
            Dim::Standing(_) => Axis::Standing,
            Dim::Channel(_) => Axis::Channel,
            Dim::EventKind(_) => Axis::EventKind,
            Dim::TaskPurpose(_) => Axis::TaskPurpose,
            Dim::Interest(_) => Axis::Interest,
            Dim::DocCategory(_) => Axis::DocCategory,
            Dim::Event(_) => Axis::Event,
            Dim::Venue(_) => Axis::Venue,
            Dim::Weekday(_) => Axis::Weekday,
            Dim::CatalogPlan(_) => Axis::CatalogPlan,
            Dim::Playbook(_) => Axis::Playbook,
        }
    }

    pub fn name(self) -> String {
        serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
    }
}

wire_types!(Rejected, Axis, Bucket);

/// A dimension's value as a canonical predicate, such as `county=39049`.
pub fn predicate(dim: &Dim) -> String {
    let Ok(Value::Object(map)) = serde_json::to_value(dim) else { return String::new() };
    map.into_iter()
        .next()
        .map(|(name, value)| match value {
            Value::String(text) => format!("{name}={text}"),
            other => format!("{name}={other}"),
        })
        .unwrap_or_default()
}

/// Sorts and dedups a predicate list, so the same query always has the same list.
fn canonical(mut predicates: Vec<String>) -> Vec<String> {
    predicates.sort();
    predicates.dedup();
    predicates
}

/// Checks the dimensions and filters of one call against the combination rules (`tools.md` §7.4).
/// `has_person` is the conversation's flag.
pub fn check_shape(by: &[Axis], filters: &[Dim], has_person: bool) -> std::result::Result<(), Rejected> {
    check(by, filters, &[], has_person)
}

/// Predicates outside `Dim` that can point at one person too (`tools.md` §7.4).
const PERSON_TERMS: &[&str] = &["zip", "t65_in", "birthday_within"];

/// The combination rules over the flattened list: the call's dimensions and filters, and the `terms` that
/// come with it, such as an `in:` set's lineage. A term is `name=value`, named like a `Dim`.
fn check(
    by: &[Axis],
    filters: &[Dim],
    terms: &[String],
    has_person: bool,
) -> std::result::Result<(), Rejected> {
    if by.len() > 2 {
        return Err(Rejected::TooManyDims);
    }
    if filters.len() > 2 {
        return Err(Rejected::TooManyFilters);
    }
    let terms: Vec<(&str, &str)> = terms.iter().map(|t| t.split_once('=').unwrap_or((t, ""))).collect();
    let axes: Vec<Axis> = by.iter().copied().chain(filters.iter().map(Axis::of)).collect();
    let has = |axis: Axis| axes.contains(&axis) || terms.iter().any(|(name, _)| *name == axis.name());
    // A breakdown by interest has an LTC group, and one by document category has the sensitive ones.
    let ltc = by.contains(&Axis::Interest)
        || filters.contains(&Dim::Interest(Cat::Ltc))
        || terms.iter().any(|(name, value)| (*name, *value) == (Axis::Interest.name().as_str(), "ltc"));
    let sensitive = by.contains(&Axis::DocCategory)
        || filters.iter().any(|d| matches!(d, Dim::DocCategory(c) if c.sensitive()))
        || terms.iter().any(|(name, value)| *name == Axis::DocCategory.name() && *value != "other");
    let points_at_one = has(Axis::County)
        || has(Axis::Zip3)
        || has(Axis::AgeBand)
        || has(Axis::SnpType)
        || ltc
        || sensitive
        || terms.iter().any(|(name, _)| PERSON_TERMS.contains(name));
    if has_person && points_at_one {
        return Err(Rejected::HasPersonBlocksFilter);
    }
    if has(Axis::SnpType) && has(Axis::AgeBand) {
        return Err(Rejected::SnpWithAgeBand);
    }
    if ltc && (has(Axis::AgeBand) || has(Axis::County)) {
        return Err(Rejected::LtcWithAgeOrCounty);
    }
    Ok(())
}

/// What a full predicate list allows: up to 2 release, 3 or 4 are withheld, more is refused.
fn predicates_release(count: usize) -> std::result::Result<bool, Rejected> {
    match count {
        0..=2 => Ok(true),
        3..=4 => Ok(false),
        _ => Err(Rejected::TooManyFilters),
    }
}

/// A day window. On a person-linked kind its count is withheld.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Window {
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "yesterday")]
    Yesterday,
    #[serde(rename = "last_7_days")]
    Last7Days,
    #[serde(rename = "last_30_days")]
    Last30Days,
}

/// The time a release covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Period(Period),
    Window(Window),
}

/// How many months back a period may reach, and how many ahead.
const MONTHS_BACK: i32 = 36;
const MONTHS_AHEAD: i32 = 12;

fn month_index(year: u16, month: u8) -> i32 {
    i32::from(year) * 12 + i32::from(month) - 1
}

/// Checks that a period lies within the last 36 months or at most 12 months ahead of `today`.
pub fn check_period(period: Period, today: NaiveDate) -> std::result::Result<(), Rejected> {
    let now = today.year() * 12 + today.month0() as i32;
    let (first, last) = match period {
        Period::Month(m) => (month_index(m.year(), m.month()), month_index(m.year(), m.month())),
        Period::Quarter(q) => {
            let first = month_index(q.year(), (q.q() - 1) * 3 + 1);
            (first, first + 2)
        }
        Period::PlanYear(y) => (month_index(y.get(), 1), month_index(y.get(), 12)),
        Period::Ytd => return Ok(()),
    };
    if last < now - MONTHS_BACK || first > now + MONTHS_AHEAD {
        return Err(Rejected::PeriodOutOfRange);
    }
    Ok(())
}

/// The age band of a person born on `birth`, on the day `on`. Someone aged exactly 90 is in `90+`.
pub fn age_band(birth: NaiveDate, on: NaiveDate) -> Band {
    match on.years_since(birth).unwrap_or(0) {
        0..=64 => Band::Under65,
        65..=69 => Band::From65To69,
        70..=74 => Band::From70To74,
        75..=79 => Band::From75To79,
        80..=84 => Band::From80To84,
        85..=89 => Band::From85To89,
        _ => Band::From90,
    }
}

pub fn month_of(day: NaiveDate) -> Option<YearMonth> {
    YearMonth::new(u16::try_from(day.year()).ok()?, u8::try_from(day.month()).ok()?)
}

pub fn quarter_of(day: NaiveDate) -> Option<Quarter> {
    Quarter::new(u16::try_from(day.year()).ok()?, u8::try_from(day.month0() / 3 + 1).ok()?)
}

/// The largest ZIP3 area that goes as `000`.
const ZIP3_SMALL: u64 = 20_000;

/// People in each ZIP3 area, from the bundled 2020 Census table. `zip3.txt` names its source.
static ZIP3_PEOPLE: LazyLock<BTreeMap<&'static str, u64>> = LazyLock::new(|| {
    include_str!("zip3.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (zip3, people) = l.split_once(' ')?;
            Some((zip3, people.parse().ok()?))
        })
        .collect()
});

/// The ZIP3 of a ZIP, or `000` when its area has 20,000 people or fewer or isn't in the table.
pub fn zip3(zip: &str) -> Option<Zip3> {
    zip3_in(&ZIP3_PEOPLE, zip)
}

fn zip3_in(people: &BTreeMap<&str, u64>, zip: &str) -> Option<Zip3> {
    let head = zip.get(..5).filter(|h| h.bytes().all(|b| b.is_ascii_digit()))?;
    let area = &head[..3];
    let kept = people.get(area).is_some_and(|n| *n > ZIP3_SMALL);
    Zip3::parse(if kept { area } else { "000" })
}

/// What a figure counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    People,
    Policies,
    Tasks,
    Activities,
    Events,
    Documents,
    Dollars,
    Rate,
    Days,
    Bytes,
    /// Public CMS plans.
    Plans,
    /// Stored figures of public CMS plans.
    Figures,
    Counties,
    Stars,
    Percent,
    Months,
}

impl Unit {
    /// Whether the figure is a count of things, so a difference of 1 to 10 is a small group.
    fn counts(self) -> bool {
        matches!(
            self,
            Unit::People | Unit::Policies | Unit::Tasks | Unit::Activities | Unit::Events | Unit::Documents
        )
    }
}

/// The numbers a release can hold.
pub trait Figure: sealed::Number + Serialize + DeserializeOwned + Copy {
    const ZERO: Self;
    fn amount(self) -> f64;
}

impl Figure for u64 {
    const ZERO: Self = 0;
    fn amount(self) -> f64 {
        self as f64
    }
}

impl Figure for i64 {
    const ZERO: Self = 0;
    fn amount(self) -> f64 {
        self as f64
    }
}

impl Figure for f64 {
    const ZERO: Self = 0.0;
    fn amount(self) -> f64 {
        self
    }
}

/// One exact figure and the distinct people behind it. For a policy, task or activity measure `people`
/// counts the customers, not the rows. A rate's `people` is its numerator and `of` its denominator.
#[derive(Debug, Clone, PartialEq)]
pub struct Exact<T> {
    /// The group's value on each dimension of the breakdown.
    pub at: Vec<Dim>,
    pub value: T,
    pub people: u64,
    pub of: Option<u64>,
}

impl<T> Exact<T> {
    pub fn new(at: Vec<Dim>, value: T, people: u64) -> Self {
        Exact { at, value, people, of: None }
    }

    pub fn rate(at: Vec<Dim>, value: T, numerator: u64, denominator: u64) -> Self {
        Exact { at, value, people: numerator, of: Some(denominator) }
    }
}

/// The exact figures of one release, as the projection computed them.
#[derive(Debug, Clone, PartialEq)]
pub struct Data<T> {
    pub cells: Vec<Exact<T>>,
    /// People whose value on a dimension is missing or ambiguous, such as no county or no birth date.
    pub unknown: Option<Exact<T>>,
    pub total: Exact<T>,
}

/// Which snapshot a kind reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Kinds linked to a customer read the Monday copy.
    Person,
    /// Kinds with no customer link, and app state, read the start-of-day copy.
    Unlinked,
}

/// One release call: its ledger key parts, its shape and what is known about its base.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub tool: String,
    pub measure: String,
    /// The `of:` relation path, empty for none.
    pub path: String,
    /// `book`, or the set the call is `in:`.
    pub scope: String,
    /// The figure part, such as `value`, `counted` or `base`.
    pub part: String,
    pub unit: Unit,
    /// The conversation's `snapshot_id`.
    pub snapshot: String,
    pub by: Vec<Axis>,
    /// The call's own filters.
    pub filters: Vec<Dim>,
    /// Other predicates: the `in:` set's lineage and filters outside `Dim`, such as `linked=none`.
    pub terms: Vec<String>,
    pub when: When,
    pub link: Link,
    /// Distinct people in the base population: the `in:` set plus its filters.
    pub base: u64,
    /// The `in:` set's count was withheld.
    pub withheld: bool,
    /// The `in:` set has a scope about one person in its ancestry.
    pub person_scoped: bool,
    /// The conversation is about one person.
    pub has_person: bool,
}

impl Ask {
    fn key(&self, predicates: Vec<String>) -> Key {
        Key {
            tool: self.tool.clone(),
            measure: self.measure.clone(),
            path: self.path.clone(),
            scope: self.scope.clone(),
            part: self.part.clone(),
            unit: self.unit,
            snapshot: self.snapshot.clone(),
            predicates,
        }
    }
}

/// One released group: its value on each dimension and its cell.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group<T> {
    pub at: Vec<Dim>,
    pub value: Cell<T>,
}

/// What the model gets from a breakdown. A hidden group still appears, as `{"lt": 11}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Breakdown<T> {
    pub cells: Vec<Group<T>>,
    pub total: Cell<T>,
    /// Present when the breakdown has a dimension.
    pub unknown: Option<Cell<T>>,
}

impl<T: sealed::Number> sealed::Sealed for Group<T> {}
impl<T: sealed::Number + Serialize> Wire for Group<T> {}
impl<T: sealed::Number> sealed::Sealed for Breakdown<T> {}
impl<T: sealed::Number + Serialize> Wire for Breakdown<T> {}

/// The exact figures behind a release, for the local chart only. They never go out.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub caption: &'static str,
    pub figures: Value,
}

/// A release: how it went, what the model sees, and the exact chart for the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Release<T> {
    pub status: Outcome,
    pub data: Breakdown<T>,
    /// `None` when there was nothing to read.
    pub chart: Option<Chart>,
}

/// A set's count as the model sees it. The shape is the same for an empty, a small and a large set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Count {
    Released(Cell<u64>),
    Withheld,
}

impl Serialize for Count {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Count::Released(cell) => cell.serialize(s),
            Count::Withheld => s.serialize_str("withheld"),
        }
    }
}

impl sealed::Sealed for Count {}
impl Wire for Count {}

/// A count about one record the user introduced, as a bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Bucket {
    #[serde(rename = "none")]
    Zero,
    #[serde(rename = "1")]
    One,
    #[serde(rename = "2_5")]
    From2To5,
    #[serde(rename = "over_5")]
    Over5,
}

pub fn bucket(count: u64) -> Bucket {
    match count {
        0 => Bucket::Zero,
        1 => Bucket::One,
        2..=5 => Bucket::From2To5,
        _ => Bucket::Over5,
    }
}

/// A warning's count under k and the small-base rule only, for a count that no released cell holds. A
/// warning about a breakdown's own gaps goes through [`warning`] and the ledger.
pub fn warn(make: fn(Cell<u64>) -> Warning, people: u64, base: u64) -> Warning {
    let hidden = small(people) || base < K;
    make(Cell::released((!hidden).then_some(people)))
}

/// A figure `figure_math` works out from figures the model already received (`tools.md` §7.5). It is
/// released when every operand was, and hidden when any was hidden, so it adds nothing the model couldn't
/// work out itself.
pub fn derived(value: Option<f64>) -> Cell<f64> {
    Cell::released(value)
}

/// A count of customer-linked app state that no ledger key shares, such as damaged documents in a backup
/// or sync issues of one kind: zero and 11 and up go as they are, 1 to 10 are hidden.
pub fn under_k(count: u64) -> Cell<u64> {
    Cell::released((!small(count)).then_some(count))
}

/// A figure from public data, such as a CMS premium or a count of public plans. No customer is behind it,
/// so k and the ledger don't apply.
pub fn public<T: Figure>(value: T) -> Cell<T> {
    Cell::released(Some(value))
}

/// A cell this policy released and the digest stored, read back for the narration call: a whole number as
/// it was, `{"lt": 11}` as hidden. Anything else is no cell. The digest row holds only what `release` and
/// `public` wrote, so nothing new is let out here.
pub fn stored_cell(value: &Value) -> Option<Cell<u64>> {
    match value {
        Value::Number(n) => n.as_u64().map(|n| Cell::released(Some(n))),
        Value::Object(map) if map.len() == 1 && map.get("lt") == Some(&json!(UNDER)) => {
            Some(Cell::released(None))
        }
        _ => None,
    }
}

/// A stored group's dims, read back: the county and carrier dims the digest groups by. A group on any other
/// dim, or a carrier the agent labelled, isn't read back.
fn stored_dim(value: &Value) -> Option<Dim> {
    use super::wire::{CarrierId, Fips, Public, sanitize};
    let map = value.as_object().filter(|m| m.len() == 1)?;
    let (key, inner) = map.iter().next()?;
    match key.as_str() {
        "county" => Fips::parse(inner.as_str()?).map(Dim::County),
        "carrier" if inner == "other" => Some(Dim::Carrier(CarrierId::Other)),
        "carrier" => {
            let name = inner["cms"]["text"].as_str()?;
            Some(Dim::Carrier(CarrierId::Cms(sanitize(Public::Name, name))))
        }
        _ => None,
    }
}

/// A stored release's data, read back: its groups, its total and its unknown cell. A public count stored
/// under its own name, such as `counties`, is its total. `None` when there is no total to read.
pub fn stored(data: &Value) -> Option<Breakdown<u64>> {
    let map = data.as_object()?;
    let total = ["total", "counties", "items"].iter().find_map(|k| map.get(*k).and_then(stored_cell))?;
    let groups = map
        .get("cells")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let at: Option<Vec<Dim>> = g["at"].as_array()?.iter().map(stored_dim).collect();
            Some(Group { at: at?, value: stored_cell(&g["value"])? })
        })
        .collect();
    let unknown = map.get("unknown").and_then(stored_cell);
    Some(Breakdown { cells: groups, total, unknown })
}

/// A public CMS count that CMS itself left blank, because 10 or fewer people are behind it (spec §8.1). It
/// goes as under 11, the way CMS publishes it, and never as a guess.
pub fn cms_blank<T: Figure>() -> Cell<T> {
    Cell::released(None)
}

/// A ledger key (`tools.md` §5.3 item 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub tool: String,
    pub measure: String,
    pub path: String,
    pub scope: String,
    pub part: String,
    pub unit: Unit,
    pub snapshot: String,
    /// Canonical: sorted, each once.
    pub predicates: Vec<String>,
}

/// Whether `a` is `b` with one more predicate, or the other way round. Both are canonical.
fn one_more(a: &[String], b: &[String]) -> bool {
    let (long, short) = if a.len() > b.len() { (a, b) } else { (b, a) };
    long.len() == short.len() + 1 && short.iter().all(|p| long.binary_search(p).is_ok())
}

impl Key {
    /// Whether a released figure under `other` and one under this key could be subtracted to give a group.
    /// They must read the same snapshot and share every other part but one. The tool doesn't count as a
    /// part here: counts from `find`, breakdowns and presets difference against each other. Predicate lists
    /// differ by one when one list is the other with one more predicate.
    pub fn neighbours(&self, other: &Key) -> bool {
        if self.snapshot != other.snapshot {
            return false;
        }
        let differ = [
            self.measure != other.measure,
            self.path != other.path,
            self.scope != other.scope,
            self.part != other.part,
            self.unit != other.unit,
        ]
        .into_iter()
        .filter(|d| *d)
        .count();
        let same = self.predicates == other.predicates;
        match differ {
            0 => one_more(&self.predicates, &other.predicates) || (same && self.tool != other.tool),
            1 => same,
            _ => false,
        }
    }
}

/// A ledger row's value: the cell as the model got it, whether the ledger hid it, and for a released cell
/// its exact figure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    cell: Value,
    #[serde(default)]
    by_ledger: bool,
    value: Option<f64>,
    people: Option<u64>,
    /// A row or column total of a grid that was never released but must stay hidden: the grid hid one cell
    /// in that line and had nothing else in it to hide, so the total would give the cell away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    held: bool,
}

/// The release ledger of one conversation, or of one week's digest. Load it before a release and save it
/// in the same batch as the result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ledger {
    entries: Vec<(Key, Entry)>,
    /// Entries from here on aren't stored yet.
    saved: usize,
}

impl Ledger {
    /// A row that doesn't parse, from a corrupt vault or a newer build, fails the load: skipping it would
    /// forget a released cell, and a later release could then be subtracted from it.
    pub fn load(db: &Connection, which: assistant::Ledger) -> Result<Self> {
        let entries: Vec<(Key, Entry)> = assistant::released(db, which)?
            .into_iter()
            .map(|(key, value)| {
                let key = serde_json::from_str(&key).map_err(|_| AppError::Storage)?;
                Ok((key, serde_json::from_str(&value).map_err(|_| AppError::Storage)?))
            })
            .collect::<Result<_>>()?;
        let saved = entries.len();
        Ok(Ledger { entries, saved })
    }

    /// Stores the cells released since the last load or save.
    pub fn save(&mut self, batch: &Batch, which: assistant::Ledger) -> Result<()> {
        for (key, entry) in &self.entries[self.saved..] {
            let key = serde_json::to_string(key).map_err(|_| AppError::Storage)?;
            let value = serde_json::to_value(entry).map_err(|_| AppError::Storage)?;
            assistant::release(batch, which, &key, &value)?;
        }
        self.saved = self.entries.len();
        Ok(())
    }

    /// The cell already released under this exact key, and whether the ledger hid it.
    fn answer<T: Figure>(&self, key: &Key) -> Option<(Cell<T>, bool)> {
        let (_, entry) = self.entries.iter().find(|(k, _)| k == key)?;
        if entry.cell.get("lt").is_some() {
            return Some((Cell::released(None), entry.by_ledger));
        }
        serde_json::from_value(entry.cell.clone()).ok().map(|v| (Cell::released(Some(v)), false))
    }

    /// Whether a released neighbour differs from this figure by a group of 1 to 10, or a held line total of
    /// another tool has these same predicates.
    fn clashes(&self, key: &Key, value: f64, people: u64) -> bool {
        let gap = |d: f64| (1.0..K as f64).contains(&d);
        self.entries.iter().filter(|(k, _)| k.neighbours(key)).any(|(k, e)| {
            if e.held && k.predicates == key.predicates {
                return true;
            }
            let by_value = key.unit.counts() && e.value.is_some_and(|v| gap((v - value).abs()));
            let by_people = key.unit != Unit::Rate && e.people.is_some_and(|p| small(p.abs_diff(people)));
            by_value || by_people
        })
    }

    fn record<T: Figure>(&mut self, key: Key, cell: Cell<T>, by_ledger: bool, exact: &Exact<T>) {
        let released = cell.value().is_some();
        let entry = Entry {
            cell: serde_json::to_value(cell).unwrap_or(Value::Null),
            by_ledger,
            value: released.then(|| exact.value.amount()),
            people: (released && key.unit != Unit::Rate).then_some(exact.people),
            held: false,
        };
        self.entries.push((key, entry));
    }

    /// Whether a figure with this key's predicates, from this tool or a neighbouring one, already went out.
    fn went_out(&self, key: &Key) -> bool {
        self.entries.iter().any(|(k, e)| {
            e.value.is_some() && k.predicates == key.predicates && (k == key || k.neighbours(key))
        })
    }

    /// Whether a cell under these same predicates, on the same snapshot and scope, was hidden.
    fn hid(&self, key: &Key) -> bool {
        self.entries.iter().any(|(k, e)| {
            k.snapshot == key.snapshot
                && k.scope == key.scope
                && k.predicates == key.predicates
                && e.cell.get("lt").is_some()
        })
    }

    /// Holds a grid line's total hidden for later calls, unless the ledger already has it.
    fn hold(&mut self, key: Key) {
        if self.entries.iter().any(|(k, _)| *k == key) {
            return;
        }
        let entry = Entry {
            cell: serde_json::to_value(Cell::<u64>::released(None)).unwrap_or(Value::Null),
            by_ledger: true,
            value: None,
            people: None,
            held: true,
        };
        self.entries.push((key, entry));
    }
}

/// Whether a figure passes on its own: k on its people, the rate rule, and the complement rule against
/// each parent (the same query with one predicate dropped). Zero stays zero.
fn passes<T: Figure>(exact: &Exact<T>, predicates: &[String], parent: &impl Fn(&[String]) -> u64) -> bool {
    if small(exact.people) || exact.of.is_some_and(small) {
        return false;
    }
    if exact.people == 0 && exact.value.amount() == 0.0 {
        return true;
    }
    (0..predicates.len()).all(|i| {
        let mut rest = predicates.to_vec();
        rest.remove(i);
        parent(&rest).checked_sub(exact.people).is_none_or(|gap| !small(gap))
    })
}

/// The rows and columns of a breakdown, as item indices. With one dimension the cells and the unknown cell
/// form one row. With two, every row and column counts as having a total: a breakdown by one of the two
/// dimensions could release it. A grid's line comes with the predicate its cells share.
fn lines<T>(data: &Data<T>, by: usize, unknown: Option<usize>) -> Vec<(Option<String>, Vec<usize>)> {
    match by {
        1 => vec![(None, (0..data.cells.len()).chain(unknown).collect())],
        2 => {
            let mut out: BTreeMap<(usize, String), Vec<usize>> = BTreeMap::new();
            for (i, cell) in data.cells.iter().enumerate() {
                for (side, dim) in cell.at.iter().enumerate().take(2) {
                    out.entry((side, predicate(dim))).or_default().push(i);
                }
            }
            out.into_iter().map(|((_, shared), line)| (Some(shared), line)).collect()
        }
        _ => vec![],
    }
}

/// Releases a breakdown, a total-only figure or a count. `parent` gives the distinct people behind a
/// predicate list on the same snapshot, for the complement rule. The ledger gets every cell this call
/// decides; save it in the batch that stores the result.
pub fn release<T: Figure>(
    ledger: &mut Ledger,
    ask: &Ask,
    data: &Data<T>,
    parent: impl Fn(&[String]) -> u64,
) -> std::result::Result<Release<T>, Rejected> {
    run(ledger, ask, data, parent).map(|(release, _)| release)
}

/// A release, and whether the ledger hid its total.
fn run<T: Figure>(
    ledger: &mut Ledger,
    ask: &Ask,
    data: &Data<T>,
    parent: impl Fn(&[String]) -> u64,
) -> std::result::Result<(Release<T>, bool), Rejected> {
    check(&ask.by, &ask.filters, &ask.terms, ask.has_person)?;
    let base: Vec<String> = ask.filters.iter().map(predicate).chain(ask.terms.iter().cloned()).collect();
    let base = canonical(base);
    let blocked = blocked(ask, base.len())?;

    // Every item: the cells, then the unknown cell, then the total.
    let zero = Exact::new(vec![], T::ZERO, 0);
    let unknown = (!ask.by.is_empty()).then(|| data.unknown.as_ref().unwrap_or(&zero));
    let unknown_term = format!("unknown={}", ask.by.iter().map(|a| a.name()).collect::<Vec<_>>().join("+"));
    let mut items: Vec<(&Exact<T>, Vec<String>)> = data
        .cells
        .iter()
        .map(|c| (c, canonical(base.iter().cloned().chain(c.at.iter().map(predicate)).collect())))
        .collect();
    let unknown_at = unknown.map(|u| {
        items.push((u, canonical(base.iter().cloned().chain([unknown_term.clone()]).collect())));
        items.len() - 1
    });
    items.push((&data.total, base.clone()));
    let total_at = items.len() - 1;

    let keys: Vec<Key> = items.iter().map(|(_, p)| ask.key(p.clone())).collect();
    let answers: Vec<Option<(Cell<T>, bool)>> = keys.iter().map(|k| ledger.answer(k)).collect();
    let fixed: Vec<Option<Cell<T>>> = answers.iter().map(|a| a.map(|(cell, _)| cell)).collect();
    let mut hidden: Vec<bool> = items.iter().map(|(e, p)| !passes(e, p, &parent)).collect();
    let mut by_ledger: Vec<bool> = answers.iter().map(|a| a.is_some_and(|(_, by)| by)).collect();
    for (i, (exact, _)) in items.iter().enumerate() {
        if fixed[i].is_none() && !hidden[i] && ledger.clashes(&keys[i], exact.value.amount(), exact.people) {
            hidden[i] = true;
            by_ledger[i] = true;
        }
    }

    // Secondary suppression: a row or column with a total and one hidden cell loses its next-smallest.
    let hidden_at = |i: usize, hidden: &[bool]| fixed[i].map_or(hidden[i], |c| c.value().is_none());
    let total_known = |hidden: &[bool]| !hidden_at(total_at, hidden);
    // Grid lines with one hidden cell and nothing else to hide. Their totals are held in the ledger.
    let mut held: BTreeSet<String> = BTreeSet::new();
    loop {
        let mut changed = false;
        for (shared, line) in lines(data, ask.by.len(), unknown_at) {
            if ask.by.len() == 1 && !total_known(&hidden) {
                continue;
            }
            if line.iter().filter(|i| hidden_at(**i, &hidden)).count() != 1 {
                continue;
            }
            let next = line
                .iter()
                .copied()
                .filter(|i| fixed[*i].is_none() && !hidden[*i])
                .filter(|i| items[*i].0.people > 0 || items[*i].0.value.amount() != 0.0)
                .min_by(|a, b| {
                    let (a, b) = (items[*a].0, items[*b].0);
                    (a.people, a.value.amount())
                        .partial_cmp(&(b.people, b.value.amount()))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            // A grid line whose total already went out: the hidden cell is that total less the rest, so an
            // empty cell beside it hides too.
            let out = shared.as_ref().is_some_and(|shared| {
                ledger.went_out(&ask.key(canonical(base.iter().cloned().chain([shared.clone()]).collect())))
            });
            let empty = || {
                line.iter().copied().find(|i| fixed[*i].is_none() && !hidden[*i] && Some(*i) != unknown_at)
            };
            if let Some(i) = next {
                hidden[i] = true;
                changed = true;
            } else if ask.by.len() == 1 && fixed[total_at].is_none() {
                // Nothing else in the row can hide, so the total would give the hidden cell away.
                hidden[total_at] = true;
                changed = true;
            } else if let Some(i) = empty().filter(|_| out) {
                hidden[i] = true;
                changed = true;
            } else if let Some(shared) = shared {
                // The grid has no line total to hide, but a later breakdown by one dimension would.
                held.insert(shared);
            }
        }
        if !changed {
            break;
        }
    }

    let small_base = ask.base < K;
    let cells: Vec<Cell<T>> = items
        .iter()
        .enumerate()
        .map(|(i, (exact, _))| {
            fixed[i].unwrap_or_else(|| Cell::released((!small_base && !hidden[i]).then_some(exact.value)))
        })
        .collect();
    let chart = Some(chart(data, unknown));
    if blocked && !(ask.withheld || ask.person_scoped) {
        // Too many predicates or a day window: the groups seen in that population would say who is in it.
        return Ok((Release { chart, ..blank(ask, Outcome::Suppressed) }, false));
    }
    if blocked {
        // Inside a withheld or person-scoped set: the same shape as a release, every cell hidden. The caller
        // lists every group of the whole book (`book::all_values`), so which groups appear says nothing.
        let under = || Cell::released(None);
        let groups = data.cells.iter().map(|c| Group { at: c.at.clone(), value: under() }).collect();
        let data = Breakdown { cells: groups, total: under(), unknown: unknown_at.map(|_| under()) };
        return Ok((Release { status: Outcome::Suppressed, data, chart }, false));
    }
    for (i, key) in keys.into_iter().enumerate() {
        if fixed[i].is_none() {
            ledger.record(key, cells[i], by_ledger[i], items[i].0);
        }
    }
    for shared in held {
        ledger.hold(ask.key(canonical(base.iter().cloned().chain([shared]).collect())));
    }
    let groups = data.cells.iter().zip(&cells).map(|(c, cell)| Group { at: c.at.clone(), value: *cell });
    let release = Release {
        status: Outcome::Ok,
        data: Breakdown {
            cells: groups.collect(),
            total: cells[total_at],
            unknown: unknown_at.map(|i| cells[i]),
        },
        chart,
    };
    Ok((release, by_ledger[total_at]))
}

/// Whether nothing in a call may go out: too many predicates, a withheld or person-scoped input, or a day
/// window on a person-linked kind.
fn blocked(ask: &Ask, predicates: usize) -> std::result::Result<bool, Rejected> {
    let open = predicates_release(predicates)?;
    let day_window = ask.link == Link::Person && matches!(ask.when, When::Window(_));
    Ok(!open || ask.withheld || ask.person_scoped || day_window)
}

/// Releases a warning's count, such as the people a breakdown can't place, as a cell like any other. Its
/// predicates are the call's filters and terms plus `term`, the gap as an `unknown=` term. Its key is the
/// ask's with those predicates, so a warning on a breakdown of people has the key of that breakdown's
/// unknown cell and gets the same cell back. Beyond k, the complement rule, the small-base rule and the
/// ledger's neighbours, it hides when any cell already decided under the same predicates was hidden:
/// a breakdown of policies or money hides its unknown cell under another unit, and the warning would
/// otherwise show the count that secondary suppression hid there.
pub fn warning(
    ledger: &mut Ledger,
    ask: &Ask,
    term: &str,
    exact: Exact<u64>,
    parent: impl Fn(&[String]) -> u64,
    make: fn(Cell<u64>) -> Warning,
) -> std::result::Result<Warning, Rejected> {
    check(&[], &ask.filters, &ask.terms, ask.has_person)?;
    let base: Vec<String> = ask.filters.iter().map(predicate).chain(ask.terms.iter().cloned()).collect();
    let blocked = blocked(ask, canonical(base.clone()).len())?;
    let predicates = canonical(base.into_iter().chain([term.to_owned()]).collect());
    let key = ask.key(predicates.clone());
    if let Some((cell, _)) = ledger.answer(&key) {
        return Ok(make(cell));
    }
    let by_ledger = ledger.hid(&key) || ledger.clashes(&key, exact.value.amount(), exact.people);
    let hidden = by_ledger || !passes(&exact, &predicates, &parent) || ask.base < K;
    if blocked {
        return Ok(make(Cell::released(None)));
    }
    let cell = Cell::released((!hidden).then_some(exact.value));
    ledger.record(key, cell, by_ledger, &exact);
    Ok(make(cell))
}

/// Releases one count, such as a `find` set's. It is a release with no dimensions. A count too small to
/// release comes back as `{"lt": 11}`. A withheld call, or a count the ledger pairs with a released one
/// (`tools.md` §5.3 item 13), comes back as `Withheld`; the user still sees it through `⟦s_x.count⟧`.
pub fn count(
    ledger: &mut Ledger,
    ask: &Ask,
    exact: Exact<u64>,
    parent: impl Fn(&[String]) -> u64,
) -> std::result::Result<(Count, Option<Chart>), Rejected> {
    let ask = Ask { by: vec![], ..ask.clone() };
    let data = Data { cells: vec![], unknown: None, total: exact };
    let (release, by_ledger) = run(ledger, &ask, &data, parent)?;
    let count = match release.status {
        Outcome::Ok if !by_ledger => Count::Released(release.data.total),
        _ => Count::Withheld,
    };
    Ok((count, release.chart))
}

/// A result with nothing released, in the same shape as one that was. A withheld input, a person-scoped
/// input and a stale snapshot all look like this, apart from the status.
pub fn blank<T>(ask: &Ask, status: Outcome) -> Release<T> {
    let under = || Cell::released(None);
    Release {
        status,
        data: Breakdown { cells: vec![], total: under(), unknown: (!ask.by.is_empty()).then(under) },
        chart: None,
    }
}

fn chart<T: Figure>(data: &Data<T>, unknown: Option<&Exact<T>>) -> Chart {
    let cells: Vec<Value> = data.cells.iter().map(|c| json!({ "at": c.at, "value": c.value })).collect();
    Chart {
        caption: CAPTION,
        figures: json!({
            "cells": cells,
            "unknown": unknown.map(|u| json!(u.value)),
            "total": data.total.value,
        }),
    }
}

/// The Monday on or before `day`: the person-linked cut of that week.
pub fn week_cut(day: NaiveDate) -> NaiveDate {
    day - Days::new(u64::from(day.weekday().num_days_from_monday()))
}

/// How long copies are kept.
const WEEKS_KEPT: u64 = 8;
const DAYS_KEPT: u64 = 7;

impl Link {
    fn kind(self) -> &'static str {
        match self {
            Link::Person => "week",
            Link::Unlinked => "day",
        }
    }

    /// The projections a copy of this kind holds. Both hold the book's: the record tools read agent-own
    /// kinds from the day copy and person-linked ones from the Monday copy.
    fn reads(self) -> &'static [Projection] {
        project::BOOK
    }

    fn cut(self, today: NaiveDate) -> NaiveDate {
        match self {
            Link::Person => week_cut(today),
            Link::Unlinked => today,
        }
    }
}

fn plain(value: rusqlite::types::Value) -> Value {
    use rusqlite::types::Value as Sql;
    match value {
        Sql::Null | Sql::Blob(_) => Value::Null,
        Sql::Integer(n) => n.into(),
        Sql::Real(x) => x.into(),
        Sql::Text(text) => text.into(),
    }
}

/// Writes this device's copies for the cuts that `today` falls in, when they are missing, and removes
/// Monday copies older than 8 weeks and day copies older than 7 days. A cut keeps its first copy.
pub fn keep_copies(db: &Connection, today: NaiveDate) -> Result<()> {
    let mark = serde_json::to_string(&sync::seen_clocks(db)?).map_err(|_| AppError::Storage)?;
    for link in [Link::Person, Link::Unlinked] {
        let cut = link.cut(today).to_string();
        if assistant::snapshot(db, &cut, link.kind())?.is_some() {
            continue;
        }
        let projections = serde_json::to_string(&Snapshot::live(db, link.reads())?.tables)
            .map_err(|_| AppError::Storage)?;
        assistant::keep_snapshot(db, &cut, link.kind(), &mark, &projections)?;
    }
    let weeks = week_cut(today) - Days::new(7 * WEEKS_KEPT);
    assistant::drop_snapshots(db, Link::Person.kind(), &weeks.to_string())?;
    assistant::drop_snapshots(db, Link::Unlinked.kind(), &(today - Days::new(DAYS_KEPT)).to_string())?;
    Ok(())
}

/// Whether a copy whose watermark is `copy` lacks changes that the device which pinned `pinned` had merged.
/// Each watermark is the newest clock seen from each device; an empty one has seen nothing. A copy is
/// behind when it is older for any device the pin names, even if it is newer for others. A watermark that
/// doesn't parse, such as one from an earlier build, counts as behind.
fn behind(copy: &str, pinned: &str) -> bool {
    let parse = |text: &str| -> Option<BTreeMap<String, String>> {
        if text.is_empty() { Some(BTreeMap::new()) } else { serde_json::from_str(text).ok() }
    };
    let (Some(copy), Some(pinned)) = (parse(copy), parse(pinned)) else { return true };
    pinned.iter().any(|(device, clock)| copy.get(device).is_none_or(|have| have < clock))
}

/// The watermarks of the device that pinned a snapshot, one per cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Marks {
    week: String,
    day: String,
}

/// The snapshot a conversation reads (spec §4.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// Names the pair of cuts. It goes in every ledger key.
    pub id: String,
    pub week: NaiveDate,
    pub day: NaiveDate,
    marks: Marks,
}

fn parse_pin(pinned: Pinned) -> Result<Pin> {
    let date = |text: &str| crate::records::parse_date(text).ok_or(AppError::Storage);
    Ok(Pin {
        week: date(&pinned.week_cut)?,
        day: date(&pinned.day_cut)?,
        marks: serde_json::from_str(&pinned.watermark).map_err(|_| AppError::Storage)?,
        id: pinned.snapshot_id,
    })
}

/// The conversation's snapshot. The first book tool pins it to this week's Monday and today, with the
/// watermarks of this device's copies, so every later call on any device reads the same one.
pub fn pin(batch: &Batch, conversation: &str, today: NaiveDate) -> Result<Pin> {
    if let Some(pinned) = assistant::pinned(&batch.tx, conversation)? {
        return parse_pin(pinned);
    }
    keep_copies(&batch.tx, today)?;
    let mark = |link: Link| -> Result<String> {
        let copy = assistant::snapshot(&batch.tx, &link.cut(today).to_string(), link.kind())?;
        Ok(copy.map(|(mark, _)| mark).unwrap_or_default())
    };
    let marks = Marks { week: mark(Link::Person)?, day: mark(Link::Unlinked)? };
    let (week, day) = (week_cut(today), today);
    let pinned = Pinned {
        snapshot_id: format!("w{week}.d{day}"),
        week_cut: week.to_string(),
        day_cut: day.to_string(),
        watermark: serde_json::to_string(&marks).map_err(|_| AppError::Storage)?,
    };
    assistant::pin(batch, conversation, &pinned)?;
    parse_pin(pinned)
}

/// This device's own Monday copy for a cut, whatever its watermark. The weekly digest reads it: it has no
/// conversation, so nothing is pinned.
pub fn own_copy(db: &Connection, week: NaiveDate) -> Result<Option<Snapshot>> {
    let Some((_, projections)) = assistant::snapshot(db, &week.to_string(), Link::Person.kind())? else {
        return Ok(None);
    };
    Ok(Snapshot::parse(&projections, Link::Person.reads()))
}

/// The name a projection's rows go under in a copy: its table and columns, so a copy taken by a build
/// that read other columns is never read by position.
fn layout(read: &Projection) -> String {
    let columns: Vec<&str> = read.columns.iter().chain(read.local).copied().collect();
    format!("{}:{}", read.table, columns.join(","))
}

/// Where the likely duplicate pairs go in a copy: the pair's two customers and how they match.
const DUPLICATES: &str = "duplicate_pair";

/// This device's copy of the projections at a cut.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    tables: BTreeMap<String, Vec<Vec<Value>>>,
}

impl Snapshot {
    /// A copy read from the vault now, as a cut would take it. The record tools' display path reads it for
    /// the live members of a day-window set; nothing in it goes out.
    pub fn live(db: &Connection, reads: &[Projection]) -> Result<Self> {
        let mut tables = BTreeMap::new();
        for read in reads {
            let rows: Vec<Vec<Value>> =
                read.read(db)?.into_iter().map(|row| row.into_iter().map(plain).collect()).collect();
            tables.insert(layout(read), rows);
        }
        let pairs = crate::records::merge::pairs_for_ai(db)?;
        let rows = pairs.into_iter().map(|(a, b, why)| vec![json!(a), json!(b), json!(why)]).collect();
        tables.insert(DUPLICATES.to_owned(), rows);
        Ok(Snapshot { tables })
    }

    /// A stored copy. `None` when it doesn't parse or lacks one of `reads` in this build's layout.
    fn parse(text: &str, reads: &[Projection]) -> Option<Self> {
        let tables: BTreeMap<String, Vec<Vec<Value>>> = serde_json::from_str(text).ok()?;
        reads.iter().all(|r| tables.contains_key(&layout(r))).then_some(Snapshot { tables })
    }

    /// The rows of one projection, one value per column in order.
    pub fn rows(&self, read: &Projection) -> &[Vec<Value>] {
        self.tables.get(&layout(read)).map_or(&[], Vec::as_slice)
    }

    /// The likely duplicate pairs: two customer ids and the match kind, as `merge::pairs_for_ai` gives them.
    pub fn duplicates(&self) -> Vec<(String, String, String)> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let rows = self.tables.get(DUPLICATES).map_or(&[][..], Vec::as_slice);
        rows.iter().filter(|r| r.len() == 3).map(|r| (text(&r[0]), text(&r[1]), text(&r[2]))).collect()
    }
}

/// The copy a pinned conversation reads for a kind. `None` means stale: this device has no copy for the
/// cut, or its copy is behind the watermark of the device that pinned it. Give the tool `stale` then.
pub fn read(db: &Connection, pin: &Pin, link: Link) -> Result<Option<Snapshot>> {
    let (cut, mark) = match link {
        Link::Person => (pin.week, &pin.marks.week),
        Link::Unlinked => (pin.day, &pin.marks.day),
    };
    let Some((watermark, projections)) = assistant::snapshot(db, &cut.to_string(), link.kind())? else {
        return Ok(None);
    };
    if behind(&watermark, mark) {
        return Ok(None);
    }
    Ok(Snapshot::parse(&projections, link.reads()))
}

#[cfg(test)]
mod tests;
