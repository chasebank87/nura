//! The weekly digest (spec §10.4). Local detectors read this week's Monday copy of the book and give
//! findings: a template sentence, exact figures for this device, a chart, the records it is about and the
//! actions it allows. Every unlocked device builds the week's digest when none exists, with the assistant
//! off and no network. Two devices with the same synced data write the same row.
//!
//! Each finding's counts also go through the release policy with the digest's own weekly ledger. That is
//! what the narration call carries (`narrate`), which only the narrator device sends. Nothing else here
//! sends anything.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use chrono::{Datelike, Days, Months, NaiveDate, NaiveTime};
use rusqlite::{Connection, types::Value as Sql};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    age,
    agg::{self, Ask, Axis, Data, Exact, Ledger, Link, Unit, When},
    compliance::{self, AEP, MA_OEP},
    outbound::Detector,
    project::{ACTIVITIES, CMS_AREAS, CMS_DATASETS, CMS_FIGURES, CMS_PLANS, CMS_TYPES, CUSTOMERS, PROOFS},
    tools::book::Book,
    wire::{Dim, Fips, Period, Status},
};
use crate::{
    app::{App, write, write_in},
    error::{AppError, Reason, Result, invalid},
    records::{
        Batch, Row,
        assistant::{self, Ledger as Which},
        counties,
        market::Cache,
        parse_date, settings, tasks,
    },
};

/// The synced setting that turns insights off for the whole vault. A missing value means on.
pub const SWITCH: &str = "ai.insights";

/// The notification when a week's digest has findings. No names and no counts.
pub const READY: &str = "Nura's weekly insights are ready.";

/// Whether insights are on. Only `0` turns them off.
pub fn on(db: &Connection) -> Result<bool> {
    Ok(settings::get(db, SWITCH)?.as_deref() != Some("0"))
}

/// The ISO week a day is in, such as `2026-W49`. A digest is named by it.
pub fn week_of(day: NaiveDate) -> String {
    let week = day.iso_week();
    format!("{}-W{:02}", week.year(), week.week())
}

/// What a finding lets the user do. Each detector lists the ones it allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    OpenSet,
    ComparePlans,
    OpenSource,
    OpenCalendar,
    CreateTasks,
    None,
}

impl Action {
    /// Actions that lead to contacting people about plans.
    pub fn outreach(self) -> bool {
        matches!(self, Action::ComparePlans | Action::CreateTasks)
    }
}

/// The kind of records a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Customer,
    Policy,
    Task,
    Event,
}

impl Kind {
    fn text(self) -> &'static str {
        match self {
            Kind::Customer => "customer",
            Kind::Policy => "policy",
            Kind::Task => "task",
            Kind::Event => "event",
        }
    }
}

/// The records a finding is about, by id. Names are looked up on the device when the list opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    pub kind: Kind,
    pub ids: Vec<String>,
}

/// One bar of a finding's chart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bar {
    pub label: String,
    pub value: i64,
}

/// A finding's chart with exact figures, for this device's screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chart {
    pub title: String,
    pub bars: Vec<Bar>,
}

/// One finding of the weekly digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Stable for a detector, so a narration can point at it.
    pub id: String,
    pub detector: Detector,
    /// The fixed rank without narration: higher comes first.
    pub score: u32,
    /// The detector's template sentence, with exact figures and no customer names.
    pub text: String,
    /// The exact figures, by name.
    pub figures: BTreeMap<String, i64>,
    pub chart: Option<Chart>,
    pub set: Option<Members>,
    /// What the finding allows, the first being its button.
    pub actions: Vec<Action>,
    /// The button's label, from a local template.
    pub button: String,
    /// Where the button goes on the device for an action that opens a page, such as comparing plans.
    pub link: Option<String>,
    /// The counts as the release policy let them out, with the digest's ledger.
    pub released: Vec<Value>,
    /// The county and plan year to compare plans in, when the finding allows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compare: Option<Compare>,
    /// Detector 11's news items, as the narration call may name them: source, date and places only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub news: Vec<NewsRef>,
}

/// Where a finding's plan comparison opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compare {
    pub county: String,
    pub year: i32,
}

/// One news item behind detector 11: its feed, its date and the places its tags name. Never its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsRef {
    pub source: String,
    pub published: String,
    pub states: Vec<String>,
    pub counties: Vec<String>,
}

// ---- What the detectors read ----

/// The book in the Monday copy, and what the digest adds to it.
struct Facts<'b> {
    /// The Monday the copy was cut. Every window counts from it.
    day: NaiveDate,
    book: &'b Book,
    /// The last day of contact with each customer.
    contact: BTreeMap<String, NaiveDate>,
    /// Each customer's Scopes of Appointment.
    proofs: BTreeMap<String, Proofs>,
    /// Each customer's contact permission.
    permission: BTreeMap<String, String>,
}

/// A customer's Scopes of Appointment: the newest dated one, and whether any has no readable date.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai) struct Proofs {
    pub(in crate::ai) newest: Option<NaiveDate>,
    pub(in crate::ai) undated: bool,
}

/// A customer's Scope of Appointment state on `day`, one of `egress::Form::ProofState`'s values
/// (`tools.md` §6.1). A scope is valid for 12 months from its date (42 CFR 422.2264(c)(3)); it is
/// `expiring_30_days` when that ends within 30 days. When the newest dated scope has expired, an undated
/// one makes the state `date_unknown`, since it might still be valid.
pub(in crate::ai) fn proof_state(proofs: Option<Proofs>, day: NaiveDate) -> &'static str {
    let Some(proofs) = proofs else { return "none" };
    match proofs.newest.and_then(|d| d.checked_add_months(Months::new(12))) {
        Some(ends) if day <= ends && ends < day + Days::new(30) => "expiring_30_days",
        Some(ends) if day <= ends => "valid",
        Some(_) if !proofs.undated => "expired",
        _ => "date_unknown",
    }
}

impl<'b> Facts<'b> {
    fn read(copy: &agg::Snapshot, book: &'b Book, day: NaiveDate) -> Self {
        let text = |row: &[Value], read: &super::project::Projection, column: &str| -> Option<String> {
            read.at(column).and_then(|i| row.get(i)).and_then(Value::as_str).map(str::to_owned)
        };
        let owners: BTreeMap<&str, &str> = book
            .policies
            .iter()
            .filter_map(|p| Some((p.money.id.as_str(), p.customer.as_deref()?)))
            .collect();
        let mut contact: BTreeMap<String, NaiveDate> = BTreeMap::new();
        for row in copy.rows(&ACTIVITIES) {
            let who = text(row, &ACTIVITIES, "customer_id").or_else(|| {
                text(row, &ACTIVITIES, "policy_id")
                    .and_then(|p| owners.get(p.as_str()).map(|c| (*c).to_owned()))
            });
            let on = text(row, &ACTIVITIES, "date").as_deref().and_then(parse_date);
            if let (Some(who), Some(on)) = (who, on) {
                let last = contact.entry(who).or_insert(on);
                *last = (*last).max(on);
            }
        }
        let mut proofs: BTreeMap<String, Proofs> = BTreeMap::new();
        for row in copy.rows(&PROOFS) {
            let Some(who) = text(row, &PROOFS, "customer_id") else { continue };
            let on = text(row, &PROOFS, "date").as_deref().and_then(parse_date);
            let held = proofs.entry(who).or_default();
            match on {
                Some(on) => held.newest = held.newest.max(Some(on)),
                None => held.undated = true,
            }
        }
        let permission = copy
            .rows(&CUSTOMERS)
            .iter()
            .filter_map(|row| Some((text(row, &CUSTOMERS, "id")?, text(row, &CUSTOMERS, "permission")?)))
            .collect();
        Facts { day, book, contact, proofs, permission }
    }
}

/// "Hamilton County, OH".
pub(super) fn county_name(fips: Fips) -> String {
    counties::find(&fips.to_string())
        .map_or_else(|| fips.to_string(), |(name, state)| format!("{name}, {state}"))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Whole dollars from cents, with thousands separators: "$1,250".
fn dollars(cents: i64) -> String {
    let whole = (cents.max(0) + 50) / 100;
    let digits = whole.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("${out}")
}

/// A share in tenths of a percent, rounded, as "40.1%" or "40%".
fn percent(part: usize, whole: usize) -> String {
    let tenths = (part * 2000 + whole) / (2 * whole.max(1));
    if tenths.is_multiple_of(10) {
        format!("{}%", tenths / 10)
    } else {
        format!("{}.{}%", tenths / 10, tenths % 10)
    }
}

fn month_name(day: NaiveDate) -> String {
    day.format("%B %Y").to_string()
}

/// The first day of the month `back` months before the month of `day`.
fn month_start(day: NaiveDate, back: u32) -> NaiveDate {
    let first = day.with_day(1).unwrap_or(day);
    first.checked_sub_months(Months::new(back)).unwrap_or(first)
}

/// A chart's bars from counts by label, largest first, then by label.
fn bars(counts: BTreeMap<String, i64>) -> Vec<Bar> {
    let mut bars: Vec<Bar> = counts.into_iter().map(|(label, value)| Bar { label, value }).collect();
    bars.sort_by(|a, b| b.value.cmp(&a.value).then_with(|| a.label.cmp(&b.label)));
    bars
}

/// The people behind a set of customer ids, as a sorted list.
fn sorted(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    ids.into_iter().collect::<BTreeSet<_>>().into_iter().collect()
}

// ---- Releasing counts with the digest's ledger ----

/// One counted thing: the customer behind it, what it can be grouped by and the terms it meets.
struct Item {
    person: Option<String>,
    dims: Vec<Dim>,
    terms: Vec<String>,
}

impl Item {
    fn new(person: Option<&str>, dims: Vec<Dim>) -> Self {
        Item { person: person.map(str::to_owned), dims, terms: vec![] }
    }

    fn meets(&self, predicate: &str) -> bool {
        if let Some(axes) = predicate.strip_prefix("unknown=") {
            return axes.split('+').any(|name| !self.dims.iter().any(|d| Axis::of(d).name() == name));
        }
        self.terms.iter().any(|t| t == predicate) || self.dims.iter().any(|d| agg::predicate(d) == predicate)
    }

    fn on(&self, axis: Axis) -> Option<&Dim> {
        self.dims.iter().find(|d| Axis::of(d) == axis)
    }
}

fn people(items: &[&Item]) -> u64 {
    items.iter().filter_map(|i| i.person.as_deref()).collect::<BTreeSet<_>>().len() as u64
}

/// Releases each finding's counts under the digest's own ledger, on the Monday copy.
struct Releaser {
    ledger: Ledger,
    week: String,
    snapshot: String,
    month: Period,
    /// The customers in the copy: the base population.
    base: u64,
}

impl Releaser {
    /// Releases a count of the items that meet `term`, by `by` when given. `pop` is everything the measure
    /// could count, so the complement rule can see each parent.
    fn release(&mut self, measure: &str, unit: Unit, by: Option<Axis>, pop: &[Item], term: &str) -> Value {
        let counted: Vec<&Item> = pop.iter().filter(|i| i.meets(term)).collect();
        let exact = |of: &[&Item]| Exact::new(vec![], of.len() as u64, people(of));
        let mut groups: BTreeMap<String, (Dim, Vec<&Item>)> = BTreeMap::new();
        let mut unknown = vec![];
        if let Some(axis) = by {
            for item in &counted {
                match item.on(axis) {
                    Some(dim) => groups
                        .entry(agg::predicate(dim))
                        .or_insert_with(|| (dim.clone(), vec![]))
                        .1
                        .push(item),
                    None => unknown.push(*item),
                }
            }
        }
        let cells = groups.into_values().map(|(dim, of)| Exact { at: vec![dim], ..exact(&of) }).collect();
        let data = Data { cells, unknown: by.map(|_| exact(&unknown)), total: exact(&counted) };
        let ask = Ask {
            tool: "digest".to_owned(),
            measure: measure.to_owned(),
            path: String::new(),
            scope: format!("digest@{}", self.week),
            part: "value".to_owned(),
            unit,
            snapshot: self.snapshot.clone(),
            by: by.into_iter().collect(),
            filters: vec![],
            terms: vec![term.to_owned()],
            when: When::Period(self.month),
            link: Link::Person,
            base: self.base,
            withheld: false,
            person_scoped: false,
            has_person: false,
        };
        let parent = |predicates: &[String]| -> u64 {
            let of: Vec<&Item> = pop.iter().filter(|i| predicates.iter().all(|p| i.meets(p))).collect();
            people(&of)
        };
        match agg::release(&mut self.ledger, &ask, &data, parent) {
            Ok(release) => json!({ "measure": measure, "status": release.status, "data": release.data }),
            Err(rejected) => json!({ "measure": measure, "refused": rejected }),
        }
    }
}

// ---- The detectors ----

/// A detector's fixed score, which ranks the digest without narration.
fn score(detector: Detector) -> u32 {
    match detector {
        Detector::ConsentAndScope => 90,
        Detector::RenewalExposure => 85,
        Detector::Calendar => 80,
        Detector::TurningSixtyFive => 75,
        Detector::FollowUpBacklog => 70,
        Detector::Lapses => 65,
        Detector::CarrierConcentration => 60,
        Detector::NewTopRatedPlans => 55,
        Detector::EventReturn => 50,
        Detector::MarketShifts => 40,
        Detector::FederalRules => 30,
    }
}

/// The finding's stable id: its detector's name.
fn id_of(detector: Detector) -> String {
    serde_json::to_value(detector).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// The parts every finding has. `actions` are the ones the detector allows, best first.
struct Draft {
    text: String,
    figures: Vec<(&'static str, i64)>,
    chart: Option<Chart>,
    set: Option<Members>,
    actions: Vec<Action>,
    /// The county to compare plans in, for `compare_plans`.
    compare: Option<(Fips, i32)>,
    released: Vec<Value>,
    news: Vec<NewsRef>,
}

/// Every action a detector can offer, whatever the week. A narration item that names another is dropped.
pub fn allows(detector: Detector) -> &'static [Action] {
    match detector {
        Detector::CarrierConcentration | Detector::ConsentAndScope | Detector::EventReturn => {
            &[Action::OpenSet]
        }
        Detector::RenewalExposure => &[Action::OpenSet, Action::ComparePlans, Action::CreateTasks],
        Detector::TurningSixtyFive | Detector::Lapses | Detector::FollowUpBacklog => {
            &[Action::OpenSet, Action::CreateTasks]
        }
        Detector::Calendar => &[Action::OpenSet, Action::OpenCalendar, Action::CreateTasks],
        Detector::NewTopRatedPlans => &[Action::ComparePlans],
        Detector::MarketShifts | Detector::FederalRules => &[Action::OpenSource],
    }
}

/// Whether a day is in the MA Open Enrollment Period, January 1 to March 31, when detectors 2 and 8 offer no
/// outreach (spec §10.4).
pub fn outreach_limited(detector: Detector, day: NaiveDate) -> bool {
    day.month() <= MA_OEP.1.0 && matches!(detector, Detector::RenewalExposure | Detector::Calendar)
}

/// From January 1 to March 31, detectors 2 and 8 lose their outreach actions (spec §10.4).
fn allowed(detector: Detector, actions: Vec<Action>, day: NaiveDate) -> Vec<Action> {
    let limited = outreach_limited(detector, day);
    let kept: Vec<Action> = actions.into_iter().filter(|a| !(limited && a.outreach())).collect();
    if kept.is_empty() { vec![Action::None] } else { kept }
}

/// The button's label for a finding's first action, from local templates.
pub(super) fn button(action: Action, set: Option<&Members>, compare: Option<(Fips, i32)>) -> String {
    let n = set.map_or(0, |s| s.ids.len());
    match action {
        Action::OpenSet => match set.map(|s| s.kind) {
            Some(Kind::Customer) => format!("See the {}", plural(n, "person", "people")),
            Some(Kind::Policy) => format!("See the {}", plural(n, "policy", "policies")),
            Some(Kind::Task) => format!("See the {}", plural(n, "task", "tasks")),
            Some(Kind::Event) => format!("See the {}", plural(n, "event", "events")),
            None => "See more".to_owned(),
        },
        Action::ComparePlans => match compare {
            Some((fips, _)) => format!("Compare plans in {}", county_name(fips)),
            None => "Compare plans".to_owned(),
        },
        Action::OpenCalendar => "See the dates".to_owned(),
        Action::OpenSource => "Read the source".to_owned(),
        Action::CreateTasks => "Plan follow-ups".to_owned(),
        Action::None => "See more".to_owned(),
    }
}

fn finish(detector: Detector, draft: Draft, day: NaiveDate) -> Finding {
    let actions = allowed(detector, draft.actions, day);
    let id = id_of(detector);
    let first = actions[0];
    let link = match first {
        Action::ComparePlans => {
            draft.compare.map(|(fips, year)| format!("/plans/compare?county={fips}&year={year}"))
        }
        _ => None,
    };
    Finding {
        button: button(first, draft.set.as_ref(), draft.compare),
        link,
        score: score(detector),
        text: draft.text,
        figures: draft.figures.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        chart: draft.chart,
        set: draft.set,
        actions,
        released: draft.released,
        compare: draft.compare.map(|(fips, year)| Compare { county: fips.to_string(), year }),
        news: draft.news,
        detector,
        id,
    }
}

/// Over 40% of in-force policies are with one carrier. The share is checked in whole numbers, so 40.0%
/// never fires and 40.1% does.
pub fn concentrated(carrier: usize, total: usize) -> bool {
    total > 0 && carrier * 5 > total * 2
}

/// Detector 1, carrier concentration.
fn carrier_concentration(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let held: Vec<_> = f.book.policies.iter().filter(|p| p.money.in_force(f.day) == Some(true)).collect();
    let mut by: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
    for (i, p) in held.iter().enumerate() {
        let key = p.label.to_lowercase();
        let entry = by.entry(key).or_insert_with(|| (p.label.clone(), vec![]));
        entry.0 = entry.0.clone().min(p.label.clone());
        entry.1.push(i);
    }
    let (name, top) = by
        .values()
        .filter(|(name, _)| !name.is_empty())
        .max_by(|a, b| a.1.len().cmp(&b.1.len()).then_with(|| b.0.cmp(&a.0)))?
        .clone();
    if !concentrated(top.len(), held.len()) {
        return None;
    }
    let pop: Vec<Item> = held
        .iter()
        .map(|p| {
            let mut item = Item::new(p.customer.as_deref(), vec![Dim::Carrier(p.carrier.clone())]);
            item.terms.push("in_force".to_owned());
            item
        })
        .collect();
    let released =
        vec![r.release("in_force_policies", Unit::Policies, Some(Axis::Carrier), &pop, "in_force")];
    let set = sorted(top.iter().filter_map(|i| held[*i].customer.clone()));
    let counts = by
        .values()
        .map(|(name, list)| {
            (if name.is_empty() { "No carrier".to_owned() } else { name.clone() }, list.len() as i64)
        })
        .collect();
    Some(Draft {
        text: format!(
            "{name} holds {} of your {} in-force policies. That's {}.",
            top.len(),
            held.len(),
            percent(top.len(), held.len())
        ),
        figures: vec![("carrier_policies", top.len() as i64), ("in_force_policies", held.len() as i64)],
        chart: Some(Chart { title: "In-force policies by carrier".to_owned(), bars: bars(counts) }),
        set: Some(Members { kind: Kind::Customer, ids: set }),
        actions: vec![Action::OpenSet],
        compare: None,
        released,
        news: vec![],
    })
}

/// A public plan's id parts.
type PlanKey = (String, String, String);

fn plan_key(id: &str) -> Option<PlanKey> {
    let mut parts = id.split('-');
    Some((parts.next()?.to_owned(), parts.next()?.to_owned(), parts.next()?.to_owned()))
}

fn loaded(db: &Connection, year: i32) -> Result<bool> {
    Ok(!CMS_DATASETS.read_where(db, &[("plan_year", Sql::Integer(year.into()))])?.is_empty())
}

/// One value of a projected row, by column.
fn value<'r>(row: &'r [Sql], read: &super::project::Projection, column: &str) -> Option<&'r Sql> {
    read.at(column).and_then(|i| row.get(i))
}

fn int(row: &[Sql], read: &super::project::Projection, column: &str) -> Option<i64> {
    match value(row, read, column) {
        Some(Sql::Integer(n)) => Some(*n),
        _ => None,
    }
}

fn texts(row: &[Sql], read: &super::project::Projection, column: &str) -> Option<String> {
    match value(row, read, column) {
        Some(Sql::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

/// What the CMS data says about one plan in one year.
struct Public {
    premium: Option<i64>,
    plan_type: Option<String>,
    moop: Option<i64>,
    stars: Option<i64>,
    counties: BTreeSet<String>,
}

fn public(db: &Connection, year: i32, key: &PlanKey) -> Result<Option<Public>> {
    let tests = |extra: Option<(&'static str, &str)>| {
        let mut t: Vec<(&'static str, Sql)> = vec![
            ("plan_year", Sql::Integer(year.into())),
            ("contract", Sql::Text(key.0.clone())),
            ("plan", Sql::Text(key.1.clone())),
            ("segment", Sql::Text(key.2.clone())),
        ];
        if let Some((c, v)) = extra {
            t.push((c, Sql::Text(v.to_owned())));
        }
        t
    };
    let Some(plan) = CMS_PLANS.read_where(db, &tests(None))?.into_iter().next() else { return Ok(None) };
    let detail = CMS_TYPES.read_where(db, &tests(None))?.into_iter().next();
    let figure = |name: &str| -> Result<Option<i64>> {
        let row = CMS_FIGURES.read_where(db, &tests(Some(("figure", name))))?.into_iter().next();
        Ok(row
            .filter(|r| texts(r, &CMS_FIGURES, "kind").is_some_and(|k| k == "amount" || k == "stars"))
            .and_then(|r| int(&r, &CMS_FIGURES, "low")))
    };
    let counties = CMS_AREAS
        .read_where(db, &tests(None))?
        .iter()
        .filter_map(|r| texts(r, &CMS_AREAS, "county_fips"))
        .collect();
    Ok(Some(Public {
        premium: int(&plan, &CMS_PLANS, "premium"),
        plan_type: detail.and_then(|d| texts(&d, &CMS_TYPES, "plan_type")),
        moop: figure("moop_in")?,
        stars: figure("stars_overall")?,
        counties,
    }))
}

/// Detector 2, renewal exposure: plans in the book that leave the client's county, change type, raise
/// premium or MOOP, or drop stars next year. It needs next year's CMS data.
fn renewal_exposure(db: &Connection, f: &Facts, r: &mut Releaser) -> Result<Option<Draft>> {
    let year = f.day.year();
    if !loaded(db, year + 1)? {
        return Ok(None);
    }
    let mut reasons: BTreeMap<&'static str, i64> = BTreeMap::new();
    let mut by_county: BTreeMap<String, i64> = BTreeMap::new();
    let mut top: BTreeMap<String, (Fips, i64)> = BTreeMap::new();
    let (mut set, mut pop) = (BTreeSet::new(), vec![]);
    let homes: BTreeMap<&str, Fips> =
        f.book.people.iter().filter_map(|p| Some((p.id.as_str(), p.county?))).collect();
    for held in f.book.policies.iter().filter(|p| p.money.in_force(f.day) == Some(true)) {
        let mut item = Item::new(held.customer.as_deref(), vec![]);
        let key = held.cms.and_then(|id| plan_key(&id.to_string()));
        if let (Some(key), Some(y)) = (key, held.plan_year.filter(|y| i32::from(*y) == year)) {
            let now = public(db, i32::from(y), &key)?;
            let next = public(db, year + 1, &key)?;
            let county = held.customer.as_deref().and_then(|c| homes.get(c).copied());
            // A plan only leaves when it is in this year's data. An id that matches no plan this year,
            // such as a mistyped one, says nothing about next year.
            let why = match (now, next) {
                (None, _) => None,
                (Some(_), None) => Some("leaves"),
                (Some(_), Some(n))
                    if county
                        .is_some_and(|c| !n.counties.is_empty() && !n.counties.contains(&c.to_string())) =>
                {
                    Some("leaves")
                }
                (Some(o), Some(n))
                    if o.plan_type.is_some() && n.plan_type.is_some() && o.plan_type != n.plan_type =>
                {
                    Some("changes_type")
                }
                (Some(o), Some(n)) if matches!((o.premium, n.premium), (Some(a), Some(b)) if b > a) => {
                    Some("premium_up")
                }
                (Some(o), Some(n)) if matches!((o.moop, n.moop), (Some(a), Some(b)) if b > a) => {
                    Some("moop_up")
                }
                (Some(o), Some(n)) if matches!((o.stars, n.stars), (Some(a), Some(b)) if b < a) => {
                    Some("stars_down")
                }
                _ => None,
            };
            if let Some(why) = why {
                *reasons.entry(why).or_default() += 1;
                set.extend(held.customer.clone());
                item.terms.push("renewal=exposed".to_owned());
                let label = county.map_or_else(|| "No county".to_owned(), county_name);
                *by_county.entry(label).or_default() += 1;
                if let Some(c) = county {
                    top.entry(c.to_string()).or_insert((c, 0)).1 += 1;
                }
            }
        }
        pop.push(item);
    }
    let exposed: i64 = reasons.values().sum();
    if exposed == 0 {
        return Ok(None);
    }
    let compare = top
        .iter()
        .max_by(|a, b| a.1.1.cmp(&b.1.1).then_with(|| b.0.cmp(a.0)))
        .map(|(_, (c, _))| (*c, year + 1));
    let released = vec![r.release("renewal_exposure", Unit::Policies, None, &pop, "renewal=exposed")];
    let mut figures = vec![("exposed_policies", exposed)];
    for (name, n) in &reasons {
        figures.push((name, *n));
    }
    Ok(Some(Draft {
        text: format!(
            "{} a plan that leaves or changes for {}.",
            plural(set.len(), "person has", "people have"),
            year + 1
        ),
        figures,
        chart: Some(Chart {
            title: format!("Policies whose plan changes for {}, by county", year + 1),
            bars: bars(by_county),
        }),
        set: Some(Members { kind: Kind::Customer, ids: sorted(set) }),
        actions: vec![Action::OpenSet, Action::ComparePlans, Action::CreateTasks],
        compare,
        released,
        news: vec![],
    }))
}

/// Detector 3: people turning 65 in the next 6 months, by county.
fn turning_65(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let end = f.day.checked_add_months(Months::new(6))?;
    let window = (end - f.day).num_days() - 1;
    let term = "t65_in=within_months:6";
    let (mut pop, mut set, mut by) = (vec![], vec![], BTreeMap::new());
    for person in &f.book.people {
        let mut item = Item::new(Some(&person.id), person.county.map(Dim::County).into_iter().collect());
        if person.birth.as_deref().and_then(|b| age::turning_65(b, f.day, window)).is_some() {
            item.terms.push(term.to_owned());
            set.push(person.id.clone());
            *by.entry(person.county.map_or_else(|| "No county".to_owned(), county_name)).or_insert(0) += 1;
        }
        pop.push(item);
    }
    if set.is_empty() {
        return None;
    }
    let chart = Chart { title: "Turning 65 in the next 6 months, by county".to_owned(), bars: bars(by) };
    let most = chart.bars.first().map(|b| b.label.clone()).unwrap_or_default();
    let released = vec![r.release("turning_65", Unit::People, Some(Axis::County), &pop, term)];
    let text = if chart.bars.len() > 1 {
        format!(
            "{} turn 65 in the next 6 months. The most are in {most}.",
            plural(set.len(), "person", "people")
        )
    } else {
        format!("{} turn 65 in the next 6 months, in {most}.", plural(set.len(), "person", "people"))
    };
    Some(Draft {
        text,
        figures: vec![("people", set.len() as i64)],
        chart: Some(chart),
        set: Some(Members { kind: Kind::Customer, ids: sorted(set) }),
        actions: vec![Action::OpenSet, Action::CreateTasks],
        compare: None,
        released,
        news: vec![],
    })
}

/// Detector 4: lapses last month against the average of the 3 months before it.
fn lapses(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let last = month_start(f.day, 1);
    let this = month_start(f.day, 0);
    let before = month_start(f.day, 4);
    let mut months: BTreeMap<NaiveDate, i64> = (1..=4).map(|b| (month_start(f.day, b), 0)).collect();
    let (mut pop, mut set) = (vec![], BTreeSet::new());
    for held in &f.book.policies {
        let mut item = Item::new(held.customer.as_deref(), vec![]);
        if let Some(end) = held.money.end.filter(|e| held.money.ever_active && before <= *e && *e < this) {
            *months.entry(month_start(end, 0)).or_default() += 1;
            if end >= last {
                item.terms.push("lapsed=last_month".to_owned());
                set.insert(held.money.id.clone());
            }
        }
        pop.push(item);
    }
    let now = months[&last];
    let earlier: i64 = months.iter().filter(|(m, _)| **m < last).map(|(_, n)| *n).sum();
    if now == 0 || now * 3 <= earlier {
        return None;
    }
    let tenths = (earlier * 20 + 3) / 6;
    let average = if tenths % 10 == 0 {
        format!("{}", tenths / 10)
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    let released = vec![r.release("lapses", Unit::Policies, None, &pop, "lapsed=last_month")];
    Some(Draft {
        text: format!(
            "{} lapsed in {}. The 3 months before averaged {average}.",
            plural(now as usize, "policy", "policies"),
            month_name(last)
        ),
        figures: vec![("lapsed", now), ("trailing_average_tenths", tenths)],
        chart: Some(Chart {
            title: "Policies that lapsed, by month".to_owned(),
            bars: months.iter().map(|(m, n)| Bar { label: month_name(*m), value: *n }).collect(),
        }),
        set: Some(Members { kind: Kind::Policy, ids: set.into_iter().collect() }),
        actions: vec![Action::OpenSet, Action::CreateTasks],
        compare: None,
        released,
        news: vec![],
    })
}

/// Detector 5, the follow-up backlog: overdue tasks, and clients with no contact in 180 days.
fn follow_up_backlog(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let now = f.day.and_time(NaiveTime::MIN);
    let mut pop = vec![];
    let mut overdue = vec![];
    for task in &f.book.tasks {
        let mut item = Item::new(task.customer.as_deref(), vec![]);
        if tasks::due(&task.row, now) == tasks::Due::Overdue {
            item.terms.push("due=overdue".to_owned());
            overdue.push(task.id.clone());
        }
        pop.push(item);
    }
    let since = f.day - Days::new(180);
    let mut quiet = vec![];
    let mut people = vec![];
    for person in &f.book.people {
        let mut item = Item::new(Some(&person.id), vec![]);
        if person.status == Some(Status::Client) && f.contact.get(&person.id).is_none_or(|d| *d < since) {
            item.terms.push("no_contact_180".to_owned());
            quiet.push(person.id.clone());
        }
        people.push(item);
    }
    if overdue.is_empty() && quiet.is_empty() {
        return None;
    }
    let released = vec![
        r.release("overdue_tasks", Unit::Tasks, None, &pop, "due=overdue"),
        r.release("no_contact_180", Unit::People, None, &people, "no_contact_180"),
    ];
    let mut parts = vec![];
    if !overdue.is_empty() {
        let verb = if overdue.len() == 1 { "is" } else { "are" };
        parts.push(format!("{} {verb} overdue", plural(overdue.len(), "task", "tasks")));
    }
    if !quiet.is_empty() {
        let verb = if quiet.len() == 1 { "has" } else { "have" };
        parts.push(format!("{} {verb} had no contact in 180 days", plural(quiet.len(), "client", "clients")));
    }
    let mut text = parts.join(" and ");
    text.push('.');
    let set = if quiet.is_empty() {
        Members { kind: Kind::Task, ids: sorted(overdue.clone()) }
    } else {
        Members { kind: Kind::Customer, ids: sorted(quiet.clone()) }
    };
    Some(Draft {
        text: capital(text),
        figures: vec![("overdue_tasks", overdue.len() as i64), ("no_contact_180", quiet.len() as i64)],
        chart: Some(Chart {
            title: "Follow-up backlog".to_owned(),
            bars: vec![
                Bar { label: "Overdue tasks".to_owned(), value: overdue.len() as i64 },
                Bar { label: "Clients with no contact in 180 days".to_owned(), value: quiet.len() as i64 },
            ],
        }),
        set: Some(set),
        actions: vec![Action::OpenSet, Action::CreateTasks],
        compare: None,
        released,
        news: vec![],
    })
}

fn capital(text: String) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// Detector 6: Scopes of Appointment that expire in the next 30 days, and clients without contact
/// permission.
fn consent_and_scope(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let mut pop = vec![];
    let (mut expiring, mut unasked) = (vec![], vec![]);
    for person in &f.book.people {
        let mut item = Item::new(Some(&person.id), vec![]);
        if proof_state(f.proofs.get(&person.id).copied(), f.day) == "expiring_30_days" {
            item.terms.push("soa=expiring_30_days".to_owned());
            expiring.push(person.id.clone());
        }
        let granted = f.permission.get(&person.id).is_some_and(|p| p == "granted");
        if person.status == Some(Status::Client) && !granted {
            item.terms.push("permission=not_granted".to_owned());
            unasked.push(person.id.clone());
        }
        pop.push(item);
    }
    if expiring.is_empty() && unasked.is_empty() {
        return None;
    }
    let released = vec![
        r.release("soa_expiring", Unit::People, None, &pop, "soa=expiring_30_days"),
        r.release("no_permission", Unit::People, None, &pop, "permission=not_granted"),
    ];
    let mut parts = vec![];
    if !expiring.is_empty() {
        let verb = if expiring.len() == 1 { "expires" } else { "expire" };
        parts.push(format!(
            "{} {verb} in the next 30 days.",
            plural(expiring.len(), "Scope of Appointment", "Scopes of Appointment")
        ));
    }
    if !unasked.is_empty() {
        let verb = if unasked.len() == 1 { "has" } else { "have" };
        parts.push(format!("{} {verb} no contact permission.", plural(unasked.len(), "client", "clients")));
    }
    let set = if expiring.is_empty() { sorted(unasked.clone()) } else { sorted(expiring.clone()) };
    Some(Draft {
        text: parts.join(" "),
        figures: vec![("soa_expiring", expiring.len() as i64), ("no_permission", unasked.len() as i64)],
        chart: Some(Chart {
            title: "Consent and Scopes of Appointment".to_owned(),
            bars: vec![
                Bar { label: "Scopes expiring in 30 days".to_owned(), value: expiring.len() as i64 },
                Bar { label: "Clients without contact permission".to_owned(), value: unasked.len() as i64 },
            ],
        }),
        set: Some(Members { kind: Kind::Customer, ids: set }),
        actions: vec![Action::OpenSet],
        compare: None,
        released,
        news: vec![],
    })
}

/// Detector 7, event return: what the last 3 months of events cost for each new policy they brought.
fn event_return(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let from = month_start(f.day, 3);
    let held: Vec<_> = f
        .book
        .events
        .iter()
        .filter(|e| e.status != "cancelled" && e.date.is_some_and(|d| from <= d && d < f.day))
        .collect();
    let cost: i64 = held.iter().map(|e| e.cost).sum();
    if cost <= 0 {
        return None;
    }
    let mut pop = vec![];
    let mut policies = BTreeSet::new();
    for e in &held {
        for (i, _, primary) in &e.links {
            let Some(p) = f.book.policies.get(*i).filter(|_| *primary) else { continue };
            if policies.insert(p.money.id.clone()) {
                let mut item = Item::new(p.customer.as_deref(), vec![]);
                item.terms.push("event=new_policy".to_owned());
                pop.push(item);
            }
        }
    }
    let n = policies.len() as i64;
    // Only the count of policies is released. The costs are money and stay on the device.
    let released = vec![r.release("event_policies", Unit::Policies, None, &pop, "event=new_policy")];
    let text = if n == 0 {
        format!("Events in the last 3 months cost {} and brought no new policies yet.", dollars(cost))
    } else {
        format!(
            "Events in the last 3 months cost {} and brought {}. That's {} per policy.",
            dollars(cost),
            plural(n as usize, "new policy", "new policies"),
            dollars(cost / n)
        )
    };
    let mut figures = vec![("cost_cents", cost), ("new_policies", n)];
    if n > 0 {
        figures.push(("cost_per_policy_cents", cost / n));
    }
    let mut ids: Vec<String> = held.iter().map(|e| e.id.clone()).collect();
    ids.sort();
    Some(Draft {
        text,
        figures,
        chart: Some(Chart {
            title: "New policies from events in the last 3 months".to_owned(),
            bars: vec![
                Bar { label: "Events".to_owned(), value: held.len() as i64 },
                Bar { label: "New policies".to_owned(), value: n },
            ],
        }),
        set: Some(Members { kind: Kind::Event, ids }),
        actions: vec![Action::OpenSet],
        compare: None,
        released,
        news: vec![],
    })
}

/// Detector 8, the calendar: AEP approaching or open, the MA OEP's outreach limits, and people entering their
/// Initial Enrollment Period in the next 30 days.
fn calendar(f: &Facts, r: &mut Releaser) -> Option<Draft> {
    let year = f.day.year();
    let on = |(m, d): (u32, u32)| NaiveDate::from_ymd_opt(year, m, d);
    let (aep_from, aep_to) = (on(AEP.0)?, on(AEP.1)?);
    let oep_to = on(MA_OEP.1)?;
    let mut parts = vec![];
    let mut figures = vec![];
    let warn = aep_from - Days::new(30);
    if warn <= f.day && f.day < aep_from {
        let days = (aep_from - f.day).num_days();
        parts.push(format!("AEP starts on October 15, in {}.", plural(days as usize, "day", "days")));
        figures.push(("days_to_aep", days));
    } else if aep_from <= f.day && f.day <= aep_to {
        parts.push("AEP is open until December 7.".to_owned());
    }
    if f.day <= oep_to {
        parts.push(
            "The Medicare Advantage Open Enrollment Period runs until March 31. Don't market plan changes to people in it."
                .to_owned(),
        );
    }
    let until = f.day + Days::new(30);
    let (mut pop, mut entering) = (vec![], vec![]);
    for person in &f.book.people {
        let mut item = Item::new(Some(&person.id), vec![]);
        let starts = person
            .birth
            .as_deref()
            .and_then(parse_date)
            .and_then(compliance::iep)
            .and_then(|(first, _)| NaiveDate::from_ymd_opt(first.year().into(), first.month().into(), 1));
        if starts.is_some_and(|s| f.day <= s && s < until) {
            item.terms.push("iep=starts_30_days".to_owned());
            entering.push(person.id.clone());
        }
        pop.push(item);
    }
    if !entering.is_empty() {
        let verb = if entering.len() == 1 { "starts" } else { "start" };
        parts.push(format!(
            "{} {verb} their Initial Enrollment Period in the next 30 days.",
            plural(entering.len(), "person", "people")
        ));
    }
    if parts.is_empty() {
        return None;
    }
    figures.push(("entering_iep", entering.len() as i64));
    let released = vec![r.release("entering_iep", Unit::People, None, &pop, "iep=starts_30_days")];
    let (set, actions) = if entering.is_empty() {
        (None, vec![Action::OpenCalendar])
    } else {
        (
            Some(Members { kind: Kind::Customer, ids: sorted(entering) }),
            vec![Action::OpenSet, Action::OpenCalendar, Action::CreateTasks],
        )
    };
    Some(Draft {
        text: parts.join(" "),
        figures,
        chart: None,
        set,
        actions,
        compare: None,
        released,
        news: vec![],
    })
}

/// Detector 9: Plans rated 4.5 stars or more that are new in the book's counties in the newest loaded plan
/// year.
fn new_top_rated_plans(db: &Connection, f: &Facts) -> Result<Option<Draft>> {
    let counties: BTreeSet<String> =
        f.book.people.iter().filter_map(|p| p.county.map(|c| c.to_string())).collect();
    let Some(year) = [f.day.year() + 1, f.day.year()]
        .into_iter()
        .find_map(|y| loaded(db, y).ok().filter(|l| *l).map(|_| y))
    else {
        return Ok(None);
    };
    if !loaded(db, year - 1)? {
        return Ok(None);
    }
    let mut by: BTreeMap<String, BTreeSet<PlanKey>> = BTreeMap::new();
    for county in &counties {
        let area = |y: i32| -> Result<BTreeSet<PlanKey>> {
            let rows = CMS_AREAS.read_where(
                db,
                &[("plan_year", Sql::Integer(y.into())), ("county_fips", Sql::Text(county.clone()))],
            )?;
            Ok(rows
                .iter()
                .filter_map(|r| {
                    Some((
                        texts(r, &CMS_AREAS, "contract")?,
                        texts(r, &CMS_AREAS, "plan")?,
                        texts(r, &CMS_AREAS, "segment")?,
                    ))
                })
                .collect())
        };
        let before = area(year - 1)?;
        for key in area(year)?.difference(&before) {
            let stars = public(db, year, key)?.and_then(|p| p.stars);
            if stars.is_some_and(|s| s >= 45) {
                by.entry(county.clone()).or_default().insert(key.clone());
            }
        }
    }
    let plans: BTreeSet<&PlanKey> = by.values().flatten().collect();
    if plans.is_empty() {
        return Ok(None);
    }
    let top = by
        .iter()
        .max_by(|a, b| a.1.len().cmp(&b.1.len()).then_with(|| b.0.cmp(a.0)))
        .and_then(|(c, _)| Fips::parse(c));
    let counts = by
        .iter()
        .map(|(c, list)| (Fips::parse(c).map_or_else(|| c.clone(), county_name), list.len() as i64))
        .collect();
    let released = vec![
        json!({ "measure": "new_top_rated_plans", "status": "ok", "data": { "total": agg::public(plans.len() as u64) } }),
    ];
    Ok(Some(Draft {
        text: format!(
            "{} rated 4.5 stars or more {} new in your counties for {year}.",
            plural(plans.len(), "plan", "plans"),
            if plans.len() == 1 { "is" } else { "are" }
        ),
        figures: vec![("plans", plans.len() as i64), ("plan_year", i64::from(year))],
        chart: Some(Chart {
            title: format!("New plans rated 4.5 stars or more for {year}, by county"),
            bars: bars(counts),
        }),
        set: None,
        actions: vec![Action::ComparePlans],
        compare: top.map(|c| (c, year)),
        released,
        news: vec![],
    }))
}

/// The book's counties and states, from where its people live. Used here only, on the device.
fn book_places(f: &Facts) -> (BTreeSet<String>, BTreeSet<String>) {
    let counties: BTreeSet<String> =
        f.book.people.iter().filter_map(|p| p.county.map(|c| c.to_string())).collect();
    let states = counties.iter().filter_map(|c| counties::find(c).map(|(_, s)| s.to_owned())).collect();
    (counties, states)
}

/// A change in MA penetration of this many percentage points or more is a shift.
const SHIFT_POINTS: f64 = 2.0;

/// Detector 10: MA penetration shifts in the book's counties, between the newest month in the public cache
/// and the oldest one kept (up to a year before). Without Market news, or with one month only, nothing.
fn market_shifts(market: Option<&Cache>, f: &Facts) -> Result<Option<Draft>> {
    let Some(cache) = market else { return Ok(None) };
    let months = cache.penetration_months()?;
    let (Some(newest), Some(oldest)) = (months.first(), months.last()) else { return Ok(None) };
    if newest == oldest {
        return Ok(None);
    }
    let (book, _) = book_places(f);
    let book: Vec<String> = book.into_iter().collect();
    let then: BTreeMap<String, f64> = cache
        .penetration(oldest, &book)?
        .into_iter()
        .filter_map(|r| Some((r.county_fips, r.penetration?)))
        .collect();
    let mut moved = BTreeMap::new();
    for row in cache.penetration(newest, &book)? {
        let (Some(now), Some(before)) = (row.penetration, then.get(&row.county_fips)) else { continue };
        if (now - before).abs() >= SHIFT_POINTS {
            let label = Fips::parse(&row.county_fips).map_or_else(|| row.county_fips.clone(), county_name);
            moved.insert(label, (now - before).round() as i64);
        }
    }
    if moved.is_empty() {
        return Ok(None);
    }
    let n = moved.len();
    let released = vec![
        json!({ "measure": "market_shifts", "status": "ok", "data": { "counties": agg::public(n as u64) } }),
    ];
    Ok(Some(Draft {
        text: format!(
            "MA penetration moved 2 points or more in {} since {oldest}.",
            plural(n, "of your counties", "of your counties")
        ),
        figures: vec![("counties", n as i64)],
        chart: Some(Chart {
            title: format!("Change in MA penetration from {oldest} to {newest}, in percentage points"),
            bars: bars(moved),
        }),
        set: None,
        actions: vec![Action::OpenSource],
        compare: None,
        released,
        news: vec![],
    }))
}

/// Detector 11: Federal Register rules and CMS releases of the past week tagged with the book's states. A
/// Federal Register rule or proposed rule that names no state applies in every state, so it counts too.
fn federal_rules(market: Option<&Cache>, f: &Facts) -> Result<Option<Draft>> {
    let Some(cache) = market else { return Ok(None) };
    let (_, states) = book_places(f);
    if states.is_empty() {
        return Ok(None);
    }
    let since = f.day - Days::new(7);
    let items: Vec<_> = cache
        .news(None, since)?
        .into_iter()
        .filter(|i| i.published <= f.day)
        .filter(|i| {
            let national = i.source == "federal_register" && ["RULE", "PRORULE"].contains(&i.kind.as_str());
            i.tags.states.iter().any(|s| states.contains(s)) || (national && i.tags.states.is_empty())
        })
        .collect();
    if items.is_empty() {
        return Ok(None);
    }
    let n = items.len();
    let news = items
        .iter()
        .map(|i| NewsRef {
            source: i.source.clone(),
            published: i.published.to_string(),
            states: i.tags.states.clone(),
            counties: i.tags.counties.clone(),
        })
        .collect();
    let mut by: BTreeMap<String, i64> = BTreeMap::new();
    for item in &items {
        let source = if item.source == "federal_register" { "Federal Register" } else { "CMS newsroom" };
        *by.entry(source.to_owned()).or_default() += 1;
    }
    let released = vec![
        json!({ "measure": "federal_rules", "status": "ok", "data": { "items": agg::public(n as u64) } }),
    ];
    Ok(Some(Draft {
        text: format!(
            "{} from CMS and the Federal Register {} your states this week.",
            plural(n, "new item", "new items"),
            if n == 1 { "touches" } else { "touch" }
        ),
        figures: vec![("items", n as i64)],
        chart: Some(Chart {
            title: "New CMS releases and rules this week, by source".to_owned(),
            bars: bars(by),
        }),
        set: None,
        actions: vec![Action::OpenSource],
        compare: None,
        released,
        news,
    }))
}

/// Every detector's finding for the week of `copy`, ranked by the fixed score.
fn detect(
    db: &Connection,
    market: Option<&Cache>,
    copy: &agg::Snapshot,
    day: NaiveDate,
    ledger: Ledger,
) -> Result<(Vec<Finding>, Ledger)> {
    let book = Book::read(db, copy)?;
    let facts = Facts::read(copy, &book, day);
    let mut r = Releaser {
        ledger,
        week: week_of(day),
        snapshot: format!("w{day}"),
        month: agg::month_of(day).map_or(Period::Ytd, Period::Month),
        base: book.people.len() as u64,
    };
    let drafts = [
        (Detector::CarrierConcentration, carrier_concentration(&facts, &mut r)),
        (Detector::RenewalExposure, renewal_exposure(db, &facts, &mut r)?),
        (Detector::TurningSixtyFive, turning_65(&facts, &mut r)),
        (Detector::Lapses, lapses(&facts, &mut r)),
        (Detector::FollowUpBacklog, follow_up_backlog(&facts, &mut r)),
        (Detector::ConsentAndScope, consent_and_scope(&facts, &mut r)),
        (Detector::EventReturn, event_return(&facts, &mut r)),
        (Detector::Calendar, calendar(&facts, &mut r)),
        (Detector::NewTopRatedPlans, new_top_rated_plans(db, &facts)?),
        (Detector::MarketShifts, market_shifts(market, &facts)?),
        (Detector::FederalRules, federal_rules(market, &facts)?),
    ];
    let mut findings: Vec<Finding> =
        drafts.into_iter().filter_map(|(d, draft)| draft.map(|draft| finish(d, draft, day))).collect();
    findings.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    Ok((findings, r.ledger))
}

/// Builds this week's digest from the Monday copy and writes it, when insights are on and no digest exists
/// for the week yet. It needs no network and works with the assistant off. `folder` is the app folder,
/// whose public market cache detectors 10 and 11 read while Market news is on. Returns whether it wrote one.
pub fn ensure(db: &mut Connection, folder: Option<&Path>, today: NaiveDate) -> Result<bool> {
    let day = agg::week_cut(today);
    let week = week_of(day);
    if !on(db)? || assistant::has_digest(db, &week)? {
        return Ok(false);
    }
    agg::keep_copies(db, today)?;
    let Some(copy) = agg::own_copy(db, day)? else { return Ok(false) };
    let ledger = Ledger::load(db, Which::Digest(&week))?;
    let market = super::news::cache_at(db, folder)?;
    let (findings, mut ledger) = detect(db, market.as_ref(), &copy, day, ledger)?;
    let findings = serde_json::to_value(&findings).map_err(|_| AppError::Storage)?;
    let batch = Batch::begin(db, "Nura's week")?;
    ledger.save(&batch, Which::Digest(&week))?;
    assistant::add_digest(&batch, &week, &findings)?;
    batch.commit(None)?;
    Ok(true)
}

// ---- Commands ----

/// One week's digest as the page shows it.
#[derive(Debug, Serialize)]
pub struct WeekView {
    pub week: String,
    pub findings: Vec<Finding>,
    /// The narrator device's ranked headlines, once it sent them and they synced here. Without them the
    /// findings' template text is the digest.
    pub narration: Option<Vec<narrate::Worded>>,
}

/// What the Insights page and the Today card show.
#[derive(Debug, Serialize)]
pub struct Insights {
    pub on: bool,
    /// This week's digest. `None` while insights are off or it isn't built yet.
    pub current: Option<WeekView>,
    pub earlier: Vec<WeekView>,
    pub saved: Vec<Row>,
}

fn view(week: assistant::Week) -> Result<WeekView> {
    let findings: Vec<Finding> = serde_json::from_value(week.findings).map_err(|_| AppError::Storage)?;
    let narration = week.narration.as_ref().and_then(|n| narrate::shown(n, &findings));
    Ok(WeekView { week: week.week, findings, narration })
}

/// How many earlier digests the page lists.
const EARLIER: i64 = 12;

pub fn get(db: &mut Connection, folder: Option<&Path>, today: NaiveDate) -> Result<Insights> {
    ensure(db, folder, today)?;
    let on = on(db)?;
    let week = week_of(agg::week_cut(today));
    let mut current = None;
    let mut earlier = vec![];
    for stored in assistant::digests(db, EARLIER + 1)? {
        if stored.week == week {
            current = Some(view(stored)?);
        } else if stored.week < week {
            earlier.push(view(stored)?);
        }
    }
    earlier.truncate(EARLIER as usize);
    Ok(Insights { on, current: current.filter(|_| on), earlier, saved: assistant::insights(db)? })
}

#[tauri::command]
pub async fn insights_get(shared: App<'_>) -> Result<Insights> {
    write_in(&shared, |db, folder| get(db, Some(folder), crate::records::today())).await
}

/// Turns insights on or off for every device.
pub fn set_on(db: &Connection, on: bool) -> Result<()> {
    settings::set(db, SWITCH, if on { "1" } else { "0" })
}

#[tauri::command]
pub async fn insights_set(shared: App<'_>, on: bool) -> Result<()> {
    write(&shared, move |db| set_on(db, on)).await
}

/// One record of a finding's list, for this device's screen.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub label: String,
}

/// The records of one finding, with their names, for when the user opens its list.
pub fn members(db: &Connection, week: &str, finding: &str) -> Result<(Kind, Vec<Member>)> {
    let Some(stored) = assistant::digest(db, week)? else { return Err(AppError::NotFound) };
    let findings: Vec<Finding> = serde_json::from_value(stored.findings).map_err(|_| AppError::Storage)?;
    let Some(set) = findings.into_iter().find(|f| f.id == finding).and_then(|f| f.set) else {
        return invalid("finding", Reason::NotAllowed);
    };
    let found = assistant::labels(db, set.kind.text(), &set.ids)?;
    Ok((set.kind, found.into_iter().map(|(id, label)| Member { id, label }).collect()))
}

#[derive(Debug, Serialize)]
pub struct List {
    pub kind: Kind,
    pub members: Vec<Member>,
}

#[tauri::command]
pub async fn insights_members(shared: App<'_>, week: String, finding: String) -> Result<List> {
    crate::app::read(&shared, move |db| {
        members(db, &week, &finding).map(|(kind, members)| List { kind, members })
    })
    .await
}

/// This week's digest's week and the time it was written, when insights are on and it has findings. The
/// reminder schedule tells the user once.
pub fn ready(db: &Connection, today: NaiveDate) -> Result<Option<(String, i64)>> {
    if !on(db)? {
        return Ok(None);
    }
    let week = week_of(agg::week_cut(today));
    Ok(assistant::digest(db, &week)?
        .filter(|d| d.findings.as_array().is_some_and(|f| !f.is_empty()))
        .map(|d| (d.week, d.created_at)))
}

pub mod narrate;

#[cfg(test)]
mod tests;
