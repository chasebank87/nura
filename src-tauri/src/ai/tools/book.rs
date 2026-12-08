//! The book tools (spec §7.1, `tools.md` §7). They read the conversation's pinned Monday copy of the book
//! projections, never the live tables and never the reports' own figures, and every number goes through
//! the release policy in `agg`. Tools that select people return a set handle and a count, never a list.
//!
//! The logic copies the Reports and Today pages: `records::money` does the money, `age` the birthdays and
//! `tasks::due` the task buckets, all on rows from the copy.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveTime};
use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Code, Config, Ctx, Mcp, Num, Tool, args, refuse, schema as s};
use crate::{
    ai::{
        age,
        agg::{
            self, Ask, Axis, Count, Data, Exact, Figure as Number, Ledger, Link, Pin, Rejected, Snapshot,
            Unit, When,
        },
        handles::{HandleError, Set, Target},
        outbound::Sent,
        project::{
            ATTENDEES, CMS_DATASETS, CMS_PLANS, CUSTOMERS, EVENT_POLICIES, EVENTS, HELD_PLANS, INTERESTS,
            OUTCOMES, PLAN_TYPES, PLANS, POLICIES, Projection, RESIDUALS, STATUS_STEPS, TASKS, Where,
        },
        wire::{
            Band, CarrierId, Cat, Cell, ContractPlanId, Dim, EventKind, Fips, Handle, Outcome, Period,
            Prefix, Public, Quarter, Snp, Standing, Status, Usps, Warning, Weekday, Wire, Year, YearMonth,
            Zip3, sanitize, sealed, wire_types,
        },
    },
    error::Result,
    records::{
        Row,
        assistant::Ledger as Which,
        counties,
        money::{self, COMMISSION_UNVERIFIED, ORIGINAL_MONTH, Policy, RESIDUAL_UNVERIFIED},
        parse_date, tasks,
    },
};

/// The book tools, in the order the registry lists them.
pub const ALL: [&Tool; 11] = [
    &BOOK_OVERVIEW,
    &BOOK_BREAKDOWN,
    &BOOK_TREND,
    &FUNNEL,
    &RETENTION,
    &TURNING_65,
    &RENEWAL_EXPOSURE,
    &ATTENTION_SUMMARY,
    &EVENT_PERFORMANCE,
    &BOOK_AREAS,
    &ENROLLMENT_SALES,
];

// ---- The book, read from the copy ----

fn cell<'r>(row: &'r [Value], read: &Projection, column: &str) -> &'r Value {
    read.at(column).and_then(|i| row.get(i)).unwrap_or(&Value::Null)
}

fn text<'r>(row: &'r [Value], read: &Projection, column: &str) -> Option<&'r str> {
    cell(row, read, column).as_str()
}

fn int(row: &[Value], read: &Projection, column: &str) -> Option<i64> {
    cell(row, read, column).as_i64()
}

fn date(row: &[Value], read: &Projection, column: &str) -> Option<NaiveDate> {
    text(row, read, column).and_then(parse_date)
}

/// The review marks a record holds, such as `commission_unverified`.
fn marks(row: &[Value], read: &Projection) -> Vec<String> {
    text(row, read, "review").and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default()
}

pub(in crate::ai) fn status_of(text: &str) -> Option<Status> {
    Some(match text {
        "lead" => Status::Lead,
        "prospect" => Status::Prospect,
        "client" => Status::Client,
        "inactive" => Status::Inactive,
        _ => return None,
    })
}

pub(in crate::ai) fn kind_of(text: &str) -> Option<EventKind> {
    Some(match text {
        "seminar" => EventKind::Seminar,
        "workshop" => EventKind::Workshop,
        "exhibition" => EventKind::Exhibition,
        "meeting" => EventKind::Meeting,
        "other" => EventKind::Other,
        _ => return None,
    })
}

/// A plan type's category, from its name. Medicare Advantage with drug coverage is MAPD.
pub(in crate::ai) fn category(plan_type: &str, drugs: Option<bool>) -> Cat {
    let name = plan_type.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["long-term", "long term", "ltc"]) {
        Cat::Ltc
    } else if has(&["supplement", "medigap"]) {
        Cat::Supplement
    } else if has(&["advantage", "mapd", "hmo", "ppo"]) {
        if drugs == Some(true) { Cat::Mapd } else { Cat::Ma }
    } else if has(&["drug", "pdp", "part d"]) {
        Cat::Pdp
    } else {
        Cat::Other
    }
}

fn snp_of(text: Option<&str>) -> Snp {
    let lower = text.unwrap_or_default().to_lowercase();
    if lower.starts_with('d') {
        Snp::Dual
    } else if lower.starts_with('c') {
        Snp::Chronic
    } else if lower.starts_with('i') {
        Snp::Institutional
    } else {
        Snp::Standard
    }
}

/// A customer as the book tools see them.
pub(in crate::ai) struct Person {
    pub(in crate::ai) id: String,
    pub(in crate::ai) county: Option<Fips>,
    pub(in crate::ai) state: Option<Usps>,
    pub(in crate::ai) zip3: Option<Zip3>,
    pub(in crate::ai) birth: Option<String>,
    pub(in crate::ai) status: Option<Status>,
    pub(in crate::ai) review: bool,
    /// The plan categories they are interested in.
    pub(in crate::ai) interests: Vec<Cat>,
}

impl Person {
    /// Where they live, their age band on `on` and their status.
    pub(in crate::ai) fn dims(&self, on: NaiveDate) -> Vec<Dim> {
        let band = self.birth.as_deref().and_then(parse_date).map(|b| Dim::AgeBand(agg::age_band(b, on)));
        [
            self.state.map(Dim::State),
            self.county.map(Dim::County),
            self.zip3.map(Dim::Zip3),
            band,
            self.status.map(Dim::Status),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// A policy as the book tools see it: the money facts and what it can be grouped by.
pub(in crate::ai) struct Held {
    pub(in crate::ai) money: Policy,
    pub(in crate::ai) customer: Option<String>,
    pub(in crate::ai) cat: Cat,
    pub(in crate::ai) carrier: CarrierId,
    /// The carrier as the agent typed it, trimmed. It stays on the device.
    pub(in crate::ai) label: String,
    pub(in crate::ai) cms: Option<ContractPlanId>,
    pub(in crate::ai) snp: Option<Snp>,
    pub(in crate::ai) plan_year: Option<u16>,
    pub(in crate::ai) sale: Option<NaiveDate>,
    pub(in crate::ai) review: bool,
    pub(in crate::ai) plan_id: Option<String>,
    /// The catalog plan's handle, set by a breakdown by catalog plan.
    pub(in crate::ai) catalog: Option<Handle>,
}

impl Held {
    fn dims(&self) -> Vec<Dim> {
        [
            Some(Dim::PlanCategory(self.cat)),
            self.snp.map(Dim::SnpType),
            self.cms.map(Dim::CmsPlan),
            Some(Dim::Carrier(self.carrier.clone())),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

pub(in crate::ai) struct Attendee {
    pub(in crate::ai) id: String,
    pub(in crate::ai) customer: Option<String>,
    pub(in crate::ai) role: Option<String>,
    pub(in crate::ai) registered: bool,
    pub(in crate::ai) attended: bool,
}

pub(in crate::ai) struct Event {
    pub(in crate::ai) id: String,
    pub(in crate::ai) kind: Option<EventKind>,
    pub(in crate::ai) status: String,
    pub(in crate::ai) date: Option<NaiveDate>,
    pub(in crate::ai) cost: i64,
    pub(in crate::ai) venue: Option<String>,
    pub(in crate::ai) review: bool,
    pub(in crate::ai) attendees: Vec<Attendee>,
    /// The newest outcome's typed counts: attended and prospects.
    pub(in crate::ai) outcome: Option<(Option<i64>, Option<i64>)>,
    pub(in crate::ai) capacity: Option<i64>,
    /// Linked policies, by index into the book's policies, with the link kind and whether it is primary.
    pub(in crate::ai) links: Vec<(usize, String, bool)>,
}

pub(in crate::ai) struct Task {
    pub(in crate::ai) id: String,
    pub(in crate::ai) row: Row,
    /// The customer it is about, directly or through a policy.
    pub(in crate::ai) customer: Option<String>,
    pub(in crate::ai) completed: Option<NaiveDate>,
    pub(in crate::ai) follow_up: bool,
}

struct Step {
    customer: String,
    new: String,
    day: Option<NaiveDate>,
}

/// The book in the pinned copy.
pub(in crate::ai) struct Book {
    pub(in crate::ai) people: Vec<Person>,
    pub(in crate::ai) policies: Vec<Held>,
    pub(in crate::ai) events: Vec<Event>,
    pub(in crate::ai) tasks: Vec<Task>,
    steps: Vec<Step>,
    plans_to_review: Vec<String>,
}

/// The CMS plan of a policy's id in a plan year: its public id, SNP type and drug coverage. An id without
/// a segment matches a plan's only segment.
pub(in crate::ai) fn cms_plan(
    db: &rusqlite::Connection,
    cms_id: &str,
    year: u16,
) -> Result<Option<(ContractPlanId, Snp, bool)>> {
    let parts: Vec<&str> = cms_id.split('-').collect();
    if parts.len() < 2 {
        return Ok(None);
    }
    let mut tests: Vec<Where> = vec![
        ("plan_year", Sql::Integer(year.into())),
        ("contract", Sql::Text(parts[0].to_owned())),
        ("plan", Sql::Text(parts[1].to_owned())),
    ];
    if let Some(segment) = parts.get(2) {
        tests.push(("segment", Sql::Text((*segment).to_owned())));
    }
    let found = HELD_PLANS.read_where(db, &tests)?;
    let [row] = &found[..] else { return Ok(None) };
    let at = |c: &str| HELD_PLANS.at(c).and_then(|i| row.get(i));
    let part = |c: &str| match at(c) {
        Some(Sql::Text(t)) => t.clone(),
        _ => String::new(),
    };
    let id = ContractPlanId::parse(&format!("{}-{}-{}", part("contract"), part("plan"), part("segment")));
    let snp = match at("snp_type") {
        Some(Sql::Text(t)) => snp_of(Some(t)),
        _ => Snp::Standard,
    };
    let drugs = matches!(at("drugs"), Some(Sql::Integer(1)));
    Ok(id.map(|id| (id, snp, drugs)))
}

/// Every carrier name in the loaded CMS data, lower case, with the name as CMS writes it.
fn cms_carriers(db: &rusqlite::Connection) -> Result<BTreeMap<String, String>> {
    Ok(CMS_PLANS
        .distinct(db, "carrier", &[])?
        .into_iter()
        .filter_map(|v| match v {
            Sql::Text(t) => Some((t.trim().to_lowercase(), t)),
            _ => None,
        })
        .collect())
}

impl Book {
    pub(in crate::ai) fn read(db: &rusqlite::Connection, copy: &Snapshot) -> Result<Self> {
        let people = copy
            .rows(&CUSTOMERS)
            .iter()
            .map(|r| {
                let county = text(r, &CUSTOMERS, "county_fips").and_then(Fips::parse);
                let state = county
                    .and_then(|c| counties::find(&c.to_string()))
                    .and_then(|(_, abbr)| Usps::parse(abbr));
                Person {
                    id: text(r, &CUSTOMERS, "id").unwrap_or_default().to_owned(),
                    county,
                    state,
                    zip3: text(r, &CUSTOMERS, "zip").and_then(agg::zip3),
                    birth: text(r, &CUSTOMERS, "birth_date").map(str::to_owned),
                    status: text(r, &CUSTOMERS, "status").and_then(status_of),
                    review: !marks(r, &CUSTOMERS).is_empty(),
                    interests: vec![],
                }
            })
            .collect();

        let mut people: Vec<Person> = people;
        let type_cats: BTreeMap<String, Cat> = copy
            .rows(&PLAN_TYPES)
            .iter()
            .map(|r| {
                let name = text(r, &PLAN_TYPES, "name").unwrap_or_default();
                (text(r, &PLAN_TYPES, "id").unwrap_or_default().to_owned(), category(name, None))
            })
            .collect();
        let mut interested: BTreeMap<String, Vec<Cat>> = BTreeMap::new();
        for r in copy.rows(&INTERESTS) {
            let (Some(who), Some(kind)) =
                (text(r, &INTERESTS, "customer_id"), text(r, &INTERESTS, "plan_type_id"))
            else {
                continue;
            };
            let cat = type_cats.get(kind).copied().unwrap_or(Cat::Other);
            let list = interested.entry(who.to_owned()).or_default();
            if !list.contains(&cat) {
                list.push(cat);
            }
        }
        for p in &mut people {
            p.interests = interested.remove(&p.id).unwrap_or_default();
        }

        // The money facts of each policy, as `money::load` builds them.
        let mut residuals: BTreeMap<String, Vec<(String, Option<i64>)>> = BTreeMap::new();
        for r in copy.rows(&RESIDUALS) {
            let month = text(r, &RESIDUALS, "from_month").unwrap_or_default().to_owned();
            let id = text(r, &RESIDUALS, "policy_id").unwrap_or_default().to_owned();
            residuals.entry(id).or_default().push((month, int(r, &RESIDUALS, "amount")));
        }
        for list in residuals.values_mut() {
            list.sort();
        }
        let types: Vec<(String, String, Option<i64>, Option<i64>)> = copy
            .rows(&PLAN_TYPES)
            .iter()
            .map(|r| {
                (
                    text(r, &PLAN_TYPES, "id").unwrap_or_default().to_owned(),
                    text(r, &PLAN_TYPES, "name").unwrap_or_default().to_owned(),
                    int(r, &PLAN_TYPES, "stand_in_commission"),
                    int(r, &PLAN_TYPES, "stand_in_residual"),
                )
            })
            .collect();
        let mut plans: BTreeMap<String, (Option<i64>, Option<i64>, String)> = BTreeMap::new();
        let mut plans_to_review = vec![];
        for r in copy.rows(&PLANS) {
            let id = text(r, &PLANS, "id").unwrap_or_default().to_owned();
            let review = marks(r, &PLANS);
            let own = |field: &str| {
                let unsure = review.iter().any(|m| *m == format!("{field}_unverified"));
                int(r, &PLANS, field).filter(|v| !unsure && *v >= 0)
            };
            if !review.is_empty() {
                plans_to_review.push(id.clone());
            }
            let kind = text(r, &PLANS, "plan_type_id").unwrap_or_default().to_owned();
            plans.insert(id, (own("default_commission"), own("default_residual"), kind));
        }
        let carriers = cms_carriers(db)?;
        let mut policies = vec![];
        for r in copy.rows(&POLICIES) {
            let id = text(r, &POLICIES, "id").unwrap_or_default().to_owned();
            let review = marks(r, &POLICIES);
            let unsure = |mark: &str| review.iter().any(|m| m == mark);
            let plan = text(r, &POLICIES, "plan_id").and_then(|p| plans.get(p));
            let plan_type = text(r, &POLICIES, "plan_type").unwrap_or_default();
            let kind = match plan {
                Some((_, _, kind)) => types.iter().find(|t| t.0 == *kind),
                None => types.iter().find(|t| t.1 == plan_type),
            };
            let stand_in = |mark: &str, own: Option<i64>, kind: Option<i64>| {
                (!unsure(mark)).then(|| own.or(kind)).flatten()
            };
            let mut own = residuals.remove(&id).unwrap_or_default();
            if unsure(RESIDUAL_UNVERIFIED) {
                own.retain(|(month, _)| month != ORIGINAL_MONTH);
            }
            let money = Policy {
                status: text(r, &POLICIES, "status").unwrap_or_default().to_owned(),
                ever_active: int(r, &POLICIES, "ever_active") == Some(1),
                effective: date(r, &POLICIES, "effective_date"),
                end: date(r, &POLICIES, "end_date"),
                commission: int(r, &POLICIES, "commission").filter(|_| !unsure(COMMISSION_UNVERIFIED)),
                residuals: own,
                commission_stand_in: stand_in(
                    COMMISSION_UNVERIFIED,
                    plan.and_then(|p| p.0),
                    kind.and_then(|k| k.2),
                ),
                residual_stand_in: stand_in(
                    RESIDUAL_UNVERIFIED,
                    plan.and_then(|p| p.1),
                    kind.and_then(|k| k.3),
                ),
                id,
            };
            let plan_year = int(r, &POLICIES, "plan_year").and_then(|y| u16::try_from(y).ok());
            let cms = match (text(r, &POLICIES, "cms_id"), plan_year) {
                (Some(cms_id), Some(year)) => cms_plan(db, cms_id, year)?,
                _ => None,
            };
            let label = text(r, &POLICIES, "carrier").unwrap_or_default().trim().to_owned();
            let carrier = match carriers.get(&label.to_lowercase()) {
                Some(name) => CarrierId::Cms(sanitize(Public::Name, name)),
                None => CarrierId::Other,
            };
            policies.push(Held {
                cat: category(plan_type, cms.map(|c| c.2)),
                carrier,
                label,
                cms: cms.map(|c| c.0),
                snp: cms.map(|c| c.1),
                customer: text(r, &POLICIES, "customer_id").map(str::to_owned),
                plan_year,
                sale: date(r, &POLICIES, "sale_date"),
                review: !review.is_empty(),
                plan_id: text(r, &POLICIES, "plan_id").map(str::to_owned),
                catalog: None,
                money,
            });
        }
        policies.sort_by(|a, b| a.money.id.cmp(&b.money.id));

        let mut events: Vec<Event> = copy
            .rows(&EVENTS)
            .iter()
            .map(|r| Event {
                id: text(r, &EVENTS, "id").unwrap_or_default().to_owned(),
                kind: text(r, &EVENTS, "kind").and_then(kind_of),
                status: text(r, &EVENTS, "status").unwrap_or_default().to_owned(),
                date: date(r, &EVENTS, "date"),
                cost: ["cost_marketing", "cost_booth", "cost_giveaway", "cost_other"]
                    .iter()
                    .filter_map(|c| int(r, &EVENTS, c))
                    .sum(),
                venue: text(r, &EVENTS, "location").map(venue_key).filter(|v| !v.is_empty()),
                review: !marks(r, &EVENTS).is_empty(),
                attendees: vec![],
                outcome: None,
                capacity: int(r, &EVENTS, "capacity"),
                links: vec![],
            })
            .collect();
        events.sort_by(|a, b| (a.date, &a.id).cmp(&(b.date, &b.id)));
        let at = |events: &[Event], id: Option<&str>| events.iter().position(|e| Some(e.id.as_str()) == id);
        for r in copy.rows(&ATTENDEES) {
            if let Some(i) = at(&events, text(r, &ATTENDEES, "event_id")) {
                events[i].attendees.push(Attendee {
                    id: text(r, &ATTENDEES, "id").unwrap_or_default().to_owned(),
                    customer: text(r, &ATTENDEES, "customer_id").map(str::to_owned),
                    role: text(r, &ATTENDEES, "role").map(str::to_owned),
                    registered: int(r, &ATTENDEES, "registered") == Some(1),
                    attended: int(r, &ATTENDEES, "attended") == Some(1),
                });
            }
        }
        let mut newest: BTreeMap<usize, i64> = BTreeMap::new();
        for r in copy.rows(&OUTCOMES) {
            let Some(i) = at(&events, text(r, &OUTCOMES, "event_id")) else { continue };
            let made = int(r, &OUTCOMES, "created_at").unwrap_or(0);
            if newest.get(&i).is_none_or(|m| made >= *m) {
                newest.insert(i, made);
                events[i].outcome = Some((int(r, &OUTCOMES, "attended"), int(r, &OUTCOMES, "prospects")));
            }
        }
        for r in copy.rows(&EVENT_POLICIES) {
            let Some(i) = at(&events, text(r, &EVENT_POLICIES, "event_id")) else { continue };
            let policy = text(r, &EVENT_POLICIES, "policy_id");
            let Some(p) = policies.iter().position(|h| Some(h.money.id.as_str()) == policy) else { continue };
            let kind = text(r, &EVENT_POLICIES, "kind").unwrap_or_default().to_owned();
            events[i].links.push((p, kind, int(r, &EVENT_POLICIES, "is_primary") == Some(1)));
        }

        let owner: BTreeMap<&str, &str> =
            policies.iter().filter_map(|p| Some((p.money.id.as_str(), p.customer.as_deref()?))).collect();
        let tasks = copy
            .rows(&TASKS)
            .iter()
            .map(|r| {
                let customer = text(r, &TASKS, "customer_id")
                    .or_else(|| text(r, &TASKS, "policy_id").and_then(|p| owner.get(p).copied()))
                    .map(str::to_owned);
                let mut row = Row::new();
                for field in ["state", "due_date"] {
                    row.insert(field.to_owned(), cell(r, &TASKS, field).clone());
                }
                // The copy is read at midnight, so a time of day never makes a task late.
                row.insert("due_time".to_owned(), Value::Null);
                Task {
                    id: text(r, &TASKS, "id").unwrap_or_default().to_owned(),
                    row,
                    customer,
                    completed: int(r, &TASKS, "completed_at")
                        .and_then(|at| DateTime::from_timestamp(at, 0))
                        .map(|at| at.with_timezone(&Local).date_naive()),
                    follow_up: int(r, &TASKS, "is_follow_up") == Some(1),
                }
            })
            .collect();

        let mut steps: Vec<(i64, i64, Step)> = copy
            .rows(&STATUS_STEPS)
            .iter()
            .filter(|r| text(r, &STATUS_STEPS, "old_status") != text(r, &STATUS_STEPS, "new_status"))
            .map(|r| {
                let entered = int(r, &STATUS_STEPS, "entered_at");
                let step = Step {
                    customer: text(r, &STATUS_STEPS, "customer_id").unwrap_or_default().to_owned(),
                    new: text(r, &STATUS_STEPS, "new_status").unwrap_or_default().to_owned(),
                    day: entered
                        .and_then(|at| DateTime::from_timestamp(at, 0))
                        .map(|at| at.with_timezone(&Local).date_naive()),
                };
                // Dated steps first, in order, as the funnel reads them.
                (entered.unwrap_or(i64::MAX), int(r, &STATUS_STEPS, "created_at").unwrap_or(0), step)
            })
            .collect();
        steps.sort_by_key(|(entered, made, _)| (*entered, *made));
        Ok(Book {
            people,
            policies,
            events,
            tasks,
            steps: steps.into_iter().map(|(_, _, s)| s).collect(),
            plans_to_review,
        })
    }

    fn person(&self, id: Option<&str>) -> Option<&Person> {
        self.people.iter().find(|p| Some(p.id.as_str()) == id)
    }
}

/// A venue's local key: its location, trimmed and in lower case with single spaces.
pub(in crate::ai) fn venue_key(location: &str) -> String {
    location.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

// ---- Counting ----

/// One counted thing: the person behind it, what it can be grouped by and what it adds.
#[derive(Clone)]
struct Item {
    person: Option<String>,
    dims: Vec<Dim>,
    terms: Vec<String>,
    value: f64,
    /// The record it counts, for `figure_set` and `in:`.
    record: Option<String>,
}

impl Item {
    fn new(person: Option<&str>, dims: Vec<Dim>, value: f64) -> Self {
        Item { person: person.map(str::to_owned), dims, terms: vec![], value, record: None }
    }

    fn of_record(mut self, id: &str) -> Self {
        self.record = Some(id.to_owned());
        self
    }

    fn term(mut self, term: impl Into<String>) -> Self {
        self.terms.push(term.into());
        self
    }

    fn on(&self, axis: Axis) -> Option<&Dim> {
        self.dims.iter().find(|d| Axis::of(d) == axis)
    }

    /// Whether the item meets a canonical predicate: a dimension's value, a term, or `unknown=` with the
    /// dimensions it has no value for.
    fn meets(&self, predicate: &str) -> bool {
        if let Some(axes) = predicate.strip_prefix("unknown=") {
            return axes.split('+').any(|name| !self.dims.iter().any(|d| Axis::of(d).name() == name));
        }
        self.terms.iter().any(|t| t == predicate) || self.dims.iter().any(|d| agg::predicate(d) == predicate)
    }
}

/// Everything a measure counts, before any filter.
struct Pop {
    items: Vec<Item>,
}

impl Pop {
    fn of(&self, predicates: &[String]) -> Vec<&Item> {
        self.items.iter().filter(|i| predicates.iter().all(|p| i.meets(p))).collect()
    }

    /// Distinct people among the items that meet every predicate.
    fn people(&self, predicates: &[String]) -> u64 {
        people(&self.of(predicates))
    }
}

fn people(items: &[&Item]) -> u64 {
    items.iter().filter_map(|i| i.person.as_deref()).collect::<BTreeSet<_>>().len() as u64
}

fn count(items: &[&Item]) -> u64 {
    items.len() as u64
}

fn sum(items: &[&Item]) -> f64 {
    let cents: f64 = items.iter().map(|i| i.value).sum();
    (cents.round()) / 100.0
}

/// The exact figures of a breakdown. `values` lists, for each dimension, the values that always get a
/// cell, such as every status or every month of a window; the values the items have are added.
fn tally<T: Number>(
    pop: &Pop,
    by: &[Axis],
    base: &[String],
    values: &[Vec<Dim>],
    total: fn(&[&Item]) -> T,
) -> Data<T> {
    let items = pop.of(base);
    let mut lists: Vec<Vec<Dim>> = vec![];
    for (i, axis) in by.iter().enumerate() {
        let mut list = values.get(i).cloned().unwrap_or_default();
        let mut seen: Vec<Dim> =
            items.iter().flat_map(|it| it.dims.iter().filter(|d| Axis::of(d) == *axis).cloned()).collect();
        seen.sort_by_key(agg::predicate);
        for d in seen {
            if !list.contains(&d) {
                list.push(d);
            }
        }
        lists.push(list);
    }
    let mut keys: Vec<Vec<Dim>> = if by.is_empty() { vec![] } else { vec![vec![]] };
    for list in &lists {
        keys = keys
            .iter()
            .flat_map(|k| list.iter().map(move |d| [k.clone(), vec![d.clone()]].concat()))
            .collect();
    }
    let exact = |of: &[&Item]| Exact::new(vec![], total(of), people(of));
    let cells = keys
        .into_iter()
        .map(|at| {
            let of: Vec<&Item> =
                items.iter().copied().filter(|i| at.iter().all(|d| i.dims.contains(d))).collect();
            Exact { at, ..exact(&of) }
        })
        .collect();
    let unknown: Vec<&Item> =
        items.iter().copied().filter(|i| by.iter().any(|a| i.on(*a).is_none())).collect();
    Data { cells, unknown: (!by.is_empty()).then(|| exact(&unknown)), total: exact(&items) }
}

// ---- Running a book tool ----

/// One cut of a breakdown: its value on each dimension and its figure.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cut<T> {
    pub at: Vec<Dim>,
    pub value: Num<T>,
}

/// A released breakdown. A hidden group still appears, as `{"lt": 11}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Table<T> {
    pub cells: Vec<Cut<T>>,
    pub total: Num<T>,
    pub unknown: Option<Num<T>>,
    pub chart: Handle,
}

/// A count that may be withheld, with its figure handle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Counted {
    pub id: Handle,
    pub count: Count,
}

impl<T: sealed::Number> sealed::Sealed for Cut<T> {}
impl<T: sealed::Number + Serialize> Wire for Cut<T> {}
impl<T: sealed::Number> sealed::Sealed for Table<T> {}
impl<T: sealed::Number + Serialize> Wire for Table<T> {}

/// What one release asks: the figure's names and shape. The rest of the `Ask` comes from the run.
struct Spec<'s> {
    measure: &'s str,
    part: &'s str,
    unit: Unit,
    by: Vec<Axis>,
    filters: Vec<Dim>,
    terms: Vec<String>,
}

impl<'s> Spec<'s> {
    fn new(measure: &'s str, unit: Unit) -> Self {
        Spec { measure, part: "value", unit, by: vec![], filters: vec![], terms: vec![] }
    }

    fn by(mut self, by: Vec<Axis>) -> Self {
        self.by = by;
        self
    }

    fn filters(mut self, filters: Vec<Dim>) -> Self {
        self.filters = filters;
        self
    }

    fn terms(mut self, terms: Vec<String>) -> Self {
        self.terms = terms;
        self
    }

    fn part(mut self, part: &'s str) -> Self {
        self.part = part;
        self
    }

    /// The predicates every counted item meets: the filters and the terms.
    fn base(&self) -> Vec<String> {
        self.filters.iter().map(agg::predicate).chain(self.terms.iter().cloned()).collect()
    }
}

/// A book tool's run: the pinned snapshot, the conversation's ledger and the release config.
struct Run<'c, 'a, 'b> {
    ctx: &'c Ctx<'a, 'b>,
    tool: &'static str,
    pin: Pin,
    ledger: Ledger,
    config: Config,
    /// The time the figures cover. Its text goes in each ledger key's scope.
    when: Option<Period>,
    /// A range of months the figures cover, such as a trend's, in place of `when`.
    span: Option<String>,
    /// Every release's exact figures, for the result's one chart.
    charts: Vec<Value>,
    /// The customers in the copy: the base population of a call with no filter.
    book_people: u64,
    /// The set a breakdown is `in:`, by its handle.
    inside: Option<(String, Set)>,
    /// The enrollment period and the last sale day `enrollment_sales` counted, for `figure_set`.
    sales: Option<Value>,
}

impl<'c, 'a, 'b> Run<'c, 'a, 'b> {
    /// Pins the conversation and reads its Monday copy. `None` when the copy is missing or behind.
    fn start(ctx: &'c Ctx<'a, 'b>, tool: &'static str) -> Result<Option<(Self, Book)>> {
        let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
        let Some(copy) = agg::read(ctx.db(), &pin, Link::Person)? else { return Ok(None) };
        let book = Book::read(ctx.db(), &copy)?;
        let run = Run {
            ledger: Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?,
            config: Config::read(ctx.db())?,
            ctx,
            tool,
            pin,
            when: None,
            span: None,
            charts: vec![],
            book_people: book.people.len() as u64,
            inside: None,
            sales: None,
        };
        Ok(Some((run, book)))
    }

    /// The day the copy holds: the Monday the conversation is pinned to.
    fn cut(&self) -> NaiveDate {
        self.pin.week
    }

    fn month(&self) -> Period {
        agg::month_of(self.cut()).map_or(Period::Ytd, Period::Month)
    }

    fn scope(&self) -> String {
        let book = match &self.inside {
            Some((handle, _)) => format!("in:{handle}"),
            None => "book".to_owned(),
        };
        match (&self.span, self.when) {
            (Some(span), _) => format!("{book}@{span}"),
            (None, None) => book,
            (None, Some(p)) => format!("{book}@{}", serde_json::to_string(&p).unwrap_or_default()),
        }
    }

    /// The people in the base population: the whole book, or those the call's filters and `in:` set keep.
    fn base(&self, spec: &Spec, filtered: u64) -> u64 {
        if spec.filters.is_empty() && self.inside.is_none() { self.book_people } else { filtered }
    }

    fn ask(&self, spec: &Spec, base: u64) -> Ask {
        Ask {
            tool: self.tool.to_owned(),
            measure: spec.measure.to_owned(),
            path: String::new(),
            scope: self.scope(),
            part: spec.part.to_owned(),
            unit: spec.unit,
            snapshot: self.pin.id.clone(),
            by: spec.by.clone(),
            filters: spec.filters.clone(),
            terms: spec.terms.clone(),
            when: When::Period(self.when.unwrap_or(Period::Ytd)),
            link: Link::Person,
            base: self.base(spec, base),
            withheld: self.inside.as_ref().is_some_and(|(_, set)| set.withheld),
            person_scoped: self.inside.as_ref().is_some_and(|(_, set)| set.person_scoped),
            // A breakdown inside a withheld or person-scoped set sends nothing, so it needs no person check.
            has_person: self.ctx.flags.has_person
                && !self.inside.as_ref().is_some_and(|(_, set)| set.withheld || set.person_scoped),
        }
    }

    /// What `figure_set` needs to make a figure's records again.
    fn spec_of(&self, spec: &Spec, at: &[Dim]) -> Value {
        let at: Vec<String> = at.iter().map(agg::predicate).collect();
        let mut made = json!({
            "tool": self.tool,
            "measure": spec.measure,
            "part": spec.part,
            "scope": self.scope(),
            "period": self.when,
            "predicates": spec.base(),
            "at": at,
            "in": self.inside.as_ref().map(|(h, _)| h.clone()),
            "person_scoped": self.inside.as_ref().is_some_and(|(_, set)| set.person_scoped),
        });
        if let Some(sales) = &self.sales {
            made["sales"] = sales.clone();
        }
        made
    }

    fn entity(&self, spec: &Spec, at: &[Dim]) -> String {
        let mut predicates = spec.base();
        predicates.extend(at.iter().map(agg::predicate));
        format!("{}:{}:{}@{}:{}", self.tool, spec.measure, spec.part, self.scope(), predicates.join("&"))
    }

    fn period_text(&self) -> String {
        match &self.span {
            Some(span) => span.clone(),
            None => serde_json::to_string(&self.when.unwrap_or_else(|| self.month())).unwrap_or_default(),
        }
    }

    /// Releases the figures of one spec, with a figure handle for each cell.
    fn release<T: Number>(
        &mut self,
        spec: &Spec,
        pop: &Pop,
        values: &[Vec<Dim>],
        total: fn(&[&Item]) -> T,
    ) -> std::result::Result<Result<Released<T>>, Rejected> {
        let data = tally(pop, &spec.by, &spec.base(), values, total);
        self.release_with(spec, &data, pop.people(&spec.base()), |p| pop.people(p))
    }

    /// Releases exact figures built by the tool. `base` is the people behind the base population and
    /// `parent` the people behind any predicate list, for the complement rule.
    fn release_with<T: Number>(
        &mut self,
        spec: &Spec,
        data: &Data<T>,
        base: u64,
        parent: impl Fn(&[String]) -> u64,
    ) -> std::result::Result<Result<Released<T>>, Rejected> {
        let ask = self.ask(spec, base);
        let release = agg::release(&mut self.ledger, &ask, data, parent)?;
        if let Some(chart) = &release.chart {
            self.charts.push(json!({ "measure": spec.measure, "part": spec.part, "figures": chart.figures }));
        }
        let period = self.period_text();
        let made = || -> Result<Released<T>> {
            let mut cells = vec![];
            for group in &release.data.cells {
                let entity = self.entity(spec, &group.at);
                let made = Some(self.spec_of(spec, &group.at));
                let value = self.ctx.spec_figure(group.value, entity, period.clone(), spec.unit, made)?;
                cells.push(Cut { at: group.at.clone(), value });
            }
            let made = Some(self.spec_of(spec, &[]));
            let total = self.ctx.spec_figure(
                release.data.total,
                self.entity(spec, &[]),
                period.clone(),
                spec.unit,
                made,
            )?;
            let unknown = match release.data.unknown {
                Some(u) => {
                    let entity = format!("{}:unknown", self.entity(spec, &[]));
                    Some(self.ctx.figure(u, entity, period.clone(), spec.unit)?)
                }
                None => None,
            };
            Ok(Released { status: release.status, cells, total, unknown })
        };
        Ok(made())
    }

    /// Releases a total on its own.
    fn total<T: Number>(
        &mut self,
        spec: &Spec,
        pop: &Pop,
        total: fn(&[&Item]) -> T,
    ) -> std::result::Result<Result<Num<T>>, Rejected> {
        Ok(self.release(spec, pop, &[], total)?.map(|r| r.total))
    }

    /// Releases a warning's count: the people in `pop` that meet the spec's filters and terms and `term`.
    fn warning(
        &mut self,
        spec: &Spec,
        pop: &Pop,
        term: &str,
        make: fn(Cell<u64>) -> Warning,
    ) -> std::result::Result<Warning, Rejected> {
        let base = spec.base();
        let gap = pop.people(&[base.clone(), vec![term.to_owned()]].concat());
        let ask = Ask { by: vec![], unit: Unit::People, ..self.ask(spec, pop.people(&base)) };
        agg::warning(&mut self.ledger, &ask, term, Exact::new(vec![], gap, gap), |p| pop.people(p), make)
    }

    /// Releases a count that the ledger may withhold, such as an agent-own count paired with its total.
    fn count(&mut self, spec: &Spec, pop: &Pop) -> std::result::Result<Result<Counted>, Rejected> {
        let base = spec.base();
        let of = pop.of(&base);
        let ask = self.ask(spec, pop.people(&base));
        let (counted, chart) =
            agg::count(&mut self.ledger, &ask, Exact::new(vec![], of.len() as u64, people(&of)), |p| {
                pop.people(p)
            })?;
        if let Some(chart) = chart {
            self.charts.push(json!({ "measure": spec.measure, "part": spec.part, "figures": chart.figures }));
        }
        let target = super::super::handles::Figure {
            result: self.ctx.call.clone(),
            entity: self.entity(spec, &[]),
            period: self.period_text(),
            unit: serde_json::to_value(spec.unit)
                .ok()
                .and_then(|u| u.as_str().map(str::to_owned))
                .unwrap_or_default(),
            spec: Some(self.spec_of(spec, &[])),
        };
        Ok(self.ctx.mint(Prefix::Figure, Target::Figure(target)).map(|id| Counted { id, count: counted }))
    }

    /// A frozen set of records the user can see with `show` and tokens. Its shape is the same whatever its
    /// size; only the count cell next to it differs.
    fn set(
        &self,
        kind: Prefix,
        members: Vec<String>,
        lineage: Vec<String>,
        withheld: bool,
    ) -> Result<Handle> {
        let mut lineage = lineage;
        lineage.sort();
        lineage.dedup();
        let set = Set {
            member_kind: kind,
            members,
            lineage,
            sort: None,
            withheld,
            person_scoped: false,
            scope: None,
        };
        self.ctx.mint(Prefix::Set, Target::Set(set))
    }

    /// Saves the ledger in the tool's batch and gives the chart handle for the result.
    fn finish(mut self) -> Result<Handle> {
        self.ledger.save(self.ctx.batch, Which::Conversation(&self.ctx.conversation))?;
        let as_of = self.cut().to_string();
        self.ctx.chart(json!({ "caption": agg::CAPTION, "releases": self.charts }), &as_of)
    }
}

/// A release with its figure handles.
struct Released<T> {
    status: Outcome,
    cells: Vec<Cut<T>>,
    total: Num<T>,
    unknown: Option<Num<T>>,
}

impl<T> Released<T> {
    fn table(self, chart: Handle) -> Table<T> {
        Table { cells: self.cells, total: self.total, unknown: self.unknown, chart }
    }
}

/// A refusal from the release policy, as the tool's fixed code.
fn refused(rejected: Rejected) -> Result<Sent> {
    refuse(Code::from(rejected))
}

/// Runs a release, refusing the call with the policy's code.
macro_rules! released {
    ($e:expr) => {
        match $e {
            Ok(made) => made?,
            Err(rejected) => return refused(rejected),
        }
    };
}

fn stale<T: Wire>(ctx: &Ctx, period: Period) -> Result<Sent> {
    Ok(ctx.envelope::<Option<T>>(Outcome::Stale, period, None))
}

/// The first and last day of a period, on a copy taken on `day`. A year to date ends on that day.
pub(in crate::ai) fn span(period: Period, day: NaiveDate) -> (NaiveDate, NaiveDate) {
    let first = |y: u16, m: u8| NaiveDate::from_ymd_opt(i32::from(y), u32::from(m), 1).unwrap_or(day);
    let last = |from: NaiveDate, months: u32| {
        from.checked_add_months(Months::new(months)).map_or(from, |next| next - Days::new(1))
    };
    match period {
        Period::Month(m) => {
            let from = first(m.year(), m.month());
            (from, last(from, 1))
        }
        Period::Quarter(q) => {
            let from = first(q.year(), (q.q() - 1) * 3 + 1);
            (from, last(from, 3))
        }
        Period::PlanYear(y) => {
            let from = first(y.get(), 1);
            (from, last(from, 12))
        }
        Period::Ytd => (NaiveDate::from_ymd_opt(day.year(), 1, 1).unwrap_or(day), day),
    }
}

/// The month before the one `day` is in: the last completed month.
fn last_month(day: NaiveDate) -> Period {
    let before = day.with_day(1).and_then(|d| d.pred_opt()).unwrap_or(day);
    agg::month_of(before).map_or(Period::Ytd, Period::Month)
}

/// The same days one year earlier, or enough whole years earlier that the two don't overlap. The logic of
/// the Reports page's comparison.
fn earlier(from: NaiveDate, to: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    (1..=6).find_map(|years| {
        let back = Months::new(12 * years);
        let (a, b) = (from.checked_sub_months(back)?, to.checked_sub_months(back)?);
        (b < from).then_some((a, b))
    })
}

// ---- Inputs ----

/// A dimension a book tool can group or filter by.
fn axis_of(text: &str) -> Option<Axis> {
    Some(match text {
        "state" => Axis::State,
        "county" => Axis::County,
        "zip3" => Axis::Zip3,
        "age_band" => Axis::AgeBand,
        "status" => Axis::Status,
        "plan_category" => Axis::PlanCategory,
        "snp_type" => Axis::SnpType,
        "cms_plan" => Axis::CmsPlan,
        "carrier" => Axis::Carrier,
        "catalog_plan" => Axis::CatalogPlan,
        "interest" => Axis::Interest,
        _ => return None,
    })
}

const PERSON_AXES: &[&str] = &["state", "county", "zip3", "age_band", "status"];
const POLICY_AXES: &[&str] = &["plan_category", "snp_type", "cms_plan", "carrier", "catalog_plan"];
/// Axes only a count of customers has.
const CUSTOMER_AXES: &[&str] = &["interest"];
/// The dimensions a filter can fix. A carrier is grouped by, never typed.
const FILTER_AXES: &[&str] =
    &["state", "county", "zip3", "age_band", "status", "plan_category", "snp_type", "cms_plan"];

pub(in crate::ai) fn band_of(text: &str) -> Option<Band> {
    Some(match text {
        "under_65" => Band::Under65,
        "65_69" => Band::From65To69,
        "70_74" => Band::From70To74,
        "75_79" => Band::From75To79,
        "80_84" => Band::From80To84,
        "85_89" => Band::From85To89,
        "90_plus" => Band::From90,
        _ => return None,
    })
}

pub(in crate::ai) fn cat_of(text: &str) -> Option<Cat> {
    Some(match text {
        "ma" => Cat::Ma,
        "mapd" => Cat::Mapd,
        "pdp" => Cat::Pdp,
        "supplement" => Cat::Supplement,
        "ltc" => Cat::Ltc,
        "other" => Cat::Other,
        _ => return None,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilterArg {
    dim: String,
    value: String,
}

impl FilterArg {
    fn dim(&self) -> Option<Dim> {
        let v = self.value.as_str();
        Some(match self.dim.as_str() {
            "state" => Dim::State(Usps::parse(v)?),
            "county" => Dim::County(Fips::parse(v)?),
            "zip3" => Dim::Zip3(Zip3::parse(v)?),
            "age_band" => Dim::AgeBand(band_of(v)?),
            "status" => Dim::Status(status_of(v)?),
            "plan_category" => Dim::PlanCategory(cat_of(v)?),
            "snp_type" => Dim::SnpType(match v {
                "d_snp" => Snp::Dual,
                "c_snp" => Snp::Chronic,
                "i_snp" => Snp::Institutional,
                "none" => Snp::Standard,
                _ => return None,
            }),
            "cms_plan" => Dim::CmsPlan(ContractPlanId::parse(v)?),
            _ => return None,
        })
    }
}

/// The closed values of a dimension that always get a cell.
fn enumerated(axis: Axis) -> Vec<Dim> {
    match axis {
        Axis::Status => {
            [Status::Lead, Status::Prospect, Status::Client, Status::Inactive].map(Dim::Status).to_vec()
        }
        Axis::AgeBand => {
            use Band::*;
            [Under65, From65To69, From70To74, From75To79, From80To84, From85To89, From90]
                .map(Dim::AgeBand)
                .to_vec()
        }
        Axis::PlanCategory => {
            use Cat::*;
            [Ma, Mapd, Pdp, Supplement, Ltc, Other].map(Dim::PlanCategory).to_vec()
        }
        Axis::SnpType => {
            [Snp::Dual, Snp::Chronic, Snp::Institutional, Snp::Standard].map(Dim::SnpType).to_vec()
        }
        Axis::Interest => {
            use Cat::*;
            [Ma, Mapd, Pdp, Supplement, Ltc, Other].map(Dim::Interest).to_vec()
        }
        _ => vec![],
    }
}

/// The checks every breakdown's dimensions and filters pass before anything is read: county is off in the
/// restricted config, and person dimensions only fit a person measure.
fn check_dims(config: Config, by: &[Axis], filters: &[Dim]) -> Option<Code> {
    let county = by.contains(&Axis::County) || filters.iter().any(|d| matches!(d, Dim::County(_)));
    (config.restricted && county).then_some(Code::OffInRestrictedConfig)
}

/// Warnings for the people a breakdown by area or age band can't place, among the people the breakdown
/// counts. Each count goes through the ledger with the gap as an `unknown=` term on the axes it covers, so
/// it never shows an unknown cell that secondary suppression hid.
fn gaps(run: &mut Run, spec: &Spec, pop: &Pop) -> std::result::Result<Vec<Warning>, Rejected> {
    let mut out = vec![];
    let area: Vec<String> =
        spec.by.iter().filter(|a| matches!(a, Axis::County | Axis::State)).map(|a| a.name()).collect();
    if !area.is_empty() {
        let term = format!("unknown={}", area.join("+"));
        out.push(run.warning(spec, pop, &term, |count| Warning::UnknownCounty { count })?);
    }
    if spec.by.contains(&Axis::AgeBand) {
        let term = format!("unknown={}", Axis::AgeBand.name());
        out.push(run.warning(spec, pop, &term, |count| Warning::MissingBirthDate { count })?);
    }
    Ok(out)
}

// ---- book_breakdown ----

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Measure {
    Customers,
    Policies,
    Commission,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum StandingArg {
    InForce,
    Pending,
    Scheduled,
    Cancelled,
    Ended,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BreakdownArgs {
    measure: Measure,
    #[serde(default)]
    by: Vec<String>,
    #[serde(default)]
    filter: Vec<FilterArg>,
    standing: Option<StandingArg>,
    period: Option<Period>,
    /// A set the breakdown counts inside (`tools.md` §7.1).
    #[serde(rename = "in")]
    inside: Option<String>,
}

/// Every customer, with where they live, their age band and their status.
fn customers(book: &Book, day: NaiveDate) -> Pop {
    let items = book.people.iter().map(|p| {
        let mut dims = p.dims(day);
        dims.extend(p.interests.iter().map(|c| Dim::Interest(*c)));
        Item::new(Some(&p.id), dims, 1.0).of_record(&p.id)
    });
    Pop { items: items.collect() }
}

/// A policy's item: its customer's dimensions and its own.
fn policy_item(book: &Book, held: &Held, day: NaiveDate, value: f64) -> Item {
    let mut dims = book.person(held.customer.as_deref()).map(|p| p.dims(day)).unwrap_or_default();
    dims.extend(held.dims());
    dims.extend(held.catalog.map(Dim::CatalogPlan));
    Item::new(held.customer.as_deref(), dims, value).of_record(&held.money.id)
}

/// Policies of one standing in a period, as the plan mix counts them. In force means on the period's last
/// day that has come.
fn standing_policies(
    book: &Book,
    standing: StandingArg,
    from: NaiveDate,
    to: NaiveDate,
    day: NaiveDate,
) -> Pop {
    let end = to.min(day);
    let items = book
        .policies
        .iter()
        .filter(|h| {
            let p = &h.money;
            let within = |d: Option<NaiveDate>| d.is_some_and(|d| from <= d && d <= to);
            match standing {
                StandingArg::InForce => p.in_force(end) == Some(true),
                StandingArg::Pending => p.status == "pending" && within(h.sale),
                StandingArg::Scheduled => p.state(day) == "scheduled" && within(h.sale),
                StandingArg::Cancelled => p.status == "cancelled" && within(p.end),
                StandingArg::Ended => p.status == "ended" && within(p.end),
            }
        })
        .map(|h| policy_item(book, h, day, 1.0))
        .collect();
    Pop { items }
}

/// Commission of policies whose effective date is in the period and has come, one item per policy.
fn commission_items(book: &Book, from: NaiveDate, to: NaiveDate, day: NaiveDate) -> Pop {
    let items = book
        .policies
        .iter()
        .filter_map(|h| {
            let total = money::commission(std::slice::from_ref(&h.money), from, to, day);
            (!total.policy_ids.is_empty()).then(|| policy_item(book, h, day, total.cents as f64))
        })
        .collect();
    Pop { items }
}

/// The `in:` set of a breakdown: its handle and set. The measure must count the set's kind.
fn inside_set(ctx: &Ctx, text: &str, measure: Measure) -> std::result::Result<(String, Set), Code> {
    let set = match ctx.map.resolve(ctx.db(), text, Prefix::Set) {
        Ok(entry) => match entry.target {
            Target::Set(set) => set,
            _ => return Err(Code::UnknownHandle),
        },
        Err(HandleError::Vault(_)) => return Err(Code::ToolFailed),
        Err(_) => return Err(Code::UnknownHandle),
    };
    let fits = match measure {
        Measure::Customers => set.member_kind == Prefix::Person,
        Measure::Policies | Measure::Commission => set.member_kind == Prefix::Policy,
    };
    if !fits {
        return Err(Code::InvalidInput);
    }
    Ok((text.to_owned(), set))
}

/// Gives each item the `in:` set's lineage as terms, so the base filters to the members and the complement
/// rule can drop one predicate of the lineage: an item in the set has all of it; one that only the set
/// made without one predicate has the rest.
fn within(ctx: &Ctx, pin: &Pin, set: &Set, pop: &mut Pop) -> Result<()> {
    let members: BTreeSet<&String> = set.members.iter().collect();
    let recipe = super::kinds::Recipe::of_set(set);
    let mut without: Vec<(String, BTreeSet<String>)> = vec![];
    if let (Some(recipe), Some(copy)) = (&recipe, agg::read(ctx.db(), pin, Link::Person)?) {
        let records = super::kinds::Records::read(ctx.db(), &copy, pin.week)?;
        for p in &set.lineage {
            if let Ok(Some(found)) = recipe.members(ctx.db(), &ctx.map, &records, Some(p)) {
                without.push((p.clone(), found.into_iter().collect()));
            }
        }
    }
    for item in &mut pop.items {
        let Some(id) = item.record.clone() else { continue };
        if members.contains(&id) {
            item.terms.extend(set.lineage.iter().cloned());
            continue;
        }
        let only: Vec<&String> = without.iter().filter(|(_, m)| m.contains(&id)).map(|(p, _)| p).collect();
        if let [dropped] = only[..] {
            item.terms.extend(set.lineage.iter().filter(|l| *l != dropped).cloned());
        }
    }
    Ok(())
}

/// Every value an axis takes in the whole population, so a breakdown `in:` a set lists the same groups
/// whoever is in the set.
fn all_values(book: &Book, day: NaiveDate, by: &[Axis]) -> Vec<Vec<Dim>> {
    // Every customer and every policy of the book, whatever the measure counts, so no group appears or
    // goes because of who holds what.
    let mut everyone = customers(book, day);
    everyone.items.extend(book.policies.iter().map(|h| policy_item(book, h, day, 0.0)));
    by.iter()
        .map(|axis| {
            let mut list = enumerated(*axis);
            let mut seen: Vec<Dim> = everyone
                .items
                .iter()
                .flat_map(|it| it.dims.iter().filter(|d| Axis::of(d) == *axis).cloned())
                .collect();
            seen.sort_by_key(agg::predicate);
            for d in seen {
                if !list.contains(&d) {
                    list.push(d);
                }
            }
            list
        })
        .collect()
}

fn book_breakdown(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<BreakdownArgs>(input) else { return refuse(Code::InvalidInput) };
    let person_measure = a.measure == Measure::Customers;
    let names_ok = a.by.iter().chain(a.filter.iter().map(|f| &f.dim)).all(|n| {
        PERSON_AXES.contains(&n.as_str())
            || (!person_measure && POLICY_AXES.contains(&n.as_str()))
            || (person_measure && CUSTOMER_AXES.contains(&n.as_str()))
    });
    let by: Option<Vec<Axis>> = a.by.iter().map(|n| axis_of(n)).collect();
    let filters: Option<Vec<Dim>> = a.filter.iter().map(FilterArg::dim).collect();
    let (true, Some(by), Some(filters)) = (names_ok, by, filters) else { return refuse(Code::InvalidInput) };
    if by.len() > 2 || filters.len() > 2 || (person_measure && a.standing.is_some()) {
        return refuse(Code::InvalidInput);
    }
    let config = Config::read(ctx.db())?;
    if let Some(code) = check_dims(config, &by, &filters) {
        return refuse(code);
    }
    if a.measure == Measure::Commission && !config.commission {
        return refuse(Code::CommissionOff);
    }
    let inside = match a.inside.as_deref().map(|t| inside_set(ctx, t, a.measure)).transpose() {
        Ok(inside) => inside,
        Err(code) => return refuse(code),
    };
    let Some((mut run, mut book)) = Run::start(ctx, "book_breakdown")? else {
        return stale::<Table<u64>>(ctx, a.period.unwrap_or_else(|| last_month(ctx.today)));
    };
    let period = a.period.unwrap_or_else(|| last_month(ctx.today));
    if let Err(rejected) = agg::check_period(period, run.cut()) {
        return refused(rejected);
    }
    run.when = Some(period);
    run.inside = inside.clone();
    if by.contains(&Axis::CatalogPlan) {
        // Each catalog plan goes as its own handle; a plan has no customer, so tools may mint one.
        let mut minted: BTreeMap<String, Option<Handle>> = BTreeMap::new();
        for held in &mut book.policies {
            let Some(plan) = held.plan_id.clone() else { continue };
            let handle = match minted.get(&plan) {
                Some(h) => *h,
                None => {
                    let h = ctx.mint(Prefix::Plan, Target::Record(plan.clone())).ok();
                    minted.insert(plan, h);
                    h
                }
            };
            held.catalog = handle;
        }
    }
    let (from, to) = span(period, run.cut());
    let day = run.cut();
    let standing = a.standing.unwrap_or(StandingArg::InForce);
    let measure = match (a.measure, standing) {
        (Measure::Customers, _) => "customers",
        (Measure::Commission, _) => "commission",
        (Measure::Policies, StandingArg::InForce) => "policies:in_force",
        (Measure::Policies, StandingArg::Pending) => "policies:pending",
        (Measure::Policies, StandingArg::Scheduled) => "policies:scheduled",
        (Measure::Policies, StandingArg::Cancelled) => "policies:cancelled",
        (Measure::Policies, StandingArg::Ended) => "policies:ended",
    };
    let (mut pop, unit) = match a.measure {
        Measure::Customers => (customers(&book, day), Unit::People),
        Measure::Policies => (standing_policies(&book, standing, from, to, day), Unit::Policies),
        Measure::Commission => (commission_items(&book, from, to, day), Unit::Dollars),
    };
    let values: Vec<Vec<Dim>> = match &inside {
        Some(_) => all_values(&book, day, &by),
        None => by.iter().map(|a| enumerated(*a)).collect(),
    };
    let lineage = inside.as_ref().map(|(_, set)| set.lineage.clone()).unwrap_or_default();
    if let Some((_, set)) = &inside {
        within(ctx, &run.pin, set, &mut pop)?;
    }
    let spec = Spec::new(measure, unit).by(by.clone()).filters(filters.clone()).terms(lineage);
    let (released, warnings) = match a.measure {
        Measure::Customers | Measure::Policies => {
            let released = released!(run.release(&spec, &pop, &values, count));
            (Figures::Count(released), gaps(&mut run, &spec, &pop))
        }
        Measure::Commission => {
            let released = released!(run.release(&spec, &pop, &values, sum));
            (Figures::Money(released), gaps(&mut run, &spec, &pop))
        }
    };
    let warnings = match warnings {
        Ok(warnings) => warnings,
        Err(rejected) => return refused(rejected),
    };
    let chart = run.finish()?;
    Ok(match released {
        Figures::Count(r) => ctx.warned(r.status, period, Some(r.table(chart)), warnings),
        Figures::Money(r) => ctx.warned(r.status, period, Some(r.table(chart)), warnings),
    })
}

/// Records with what each adds to a figure.
pub(in crate::ai) type Amounts = Vec<(String, f64)>;

/// The records a book figure counted, made again from its spec on the pinned copy, for `figure_set`
/// (`tools.md` §7.1): the kind, and each record with what it adds. `counted` is the figure's own records,
/// `base` the population it was cut from. For a commission figure, `undated`, `unknown_start`, `missing`
/// and `estimated` are the policies its warnings counted. `None` for a figure no projection made.
pub(in crate::ai) fn figure_records(
    ctx: &Ctx,
    pin: &Pin,
    book: &Book,
    spec: &Value,
    part: &str,
) -> Result<Option<(Prefix, Amounts)>> {
    let day = pin.week;
    if spec.get("sales").is_some_and(Value::is_object) {
        return Ok(sales_records(book, day, spec, part));
    }
    let period: Option<Period> = serde_json::from_value(spec["period"].clone()).ok();
    let (from, to) = period.map_or((day, day), |p| span(p, day));
    let strings = |key: &str| -> Vec<String> {
        spec[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    };
    let Some(measure) = spec["measure"].as_str() else { return Ok(None) };
    let standing = match measure.strip_prefix("policies:") {
        Some("in_force") => Some(StandingArg::InForce),
        Some("pending") => Some(StandingArg::Pending),
        Some("scheduled") => Some(StandingArg::Scheduled),
        Some("cancelled") => Some(StandingArg::Cancelled),
        Some("ended") => Some(StandingArg::Ended),
        Some(_) => return Ok(None),
        None => None,
    };
    let money_part = matches!(part, "undated" | "unknown_start" | "missing" | "estimated");
    let (mut pop, prefix) = match (measure, standing) {
        ("customers", _) => (customers(book, day), Prefix::Person),
        ("commission", _) if money_part => (
            Pop { items: book.policies.iter().map(|h| policy_item(book, h, day, 0.0)).collect() },
            Prefix::Policy,
        ),
        ("commission", _) => (commission_items(book, from, to, day), Prefix::Policy),
        (_, Some(standing)) => (standing_policies(book, standing, from, to, day), Prefix::Policy),
        _ => return Ok(None),
    };
    if money_part && measure != "commission" {
        return Ok(Some((prefix, vec![])));
    }
    if let Some(handle) = spec["in"].as_str() {
        let Ok((_, set)) = inside_set(
            ctx,
            handle,
            if prefix == Prefix::Person { Measure::Customers } else { Measure::Policies },
        ) else {
            return Ok(None);
        };
        within(ctx, pin, &set, &mut pop)?;
    }
    let mut predicates = strings("predicates");
    if part != "base" {
        predicates.extend(strings("at"));
    }
    let items = pop.of(&predicates);
    if !money_part {
        return Ok(Some((prefix, items.iter().filter_map(|i| Some((i.record.clone()?, i.value))).collect())));
    }
    let ids: BTreeSet<String> = items.iter().filter_map(|i| i.record.clone()).collect();
    let held: Vec<Policy> =
        book.policies.iter().filter(|h| ids.contains(&h.money.id)).map(|h| h.money.clone()).collect();
    let total = money::commission(&held, from, to, day);
    let picked = match part {
        "undated" | "unknown_start" => total.undated_ids,
        "missing" => total.missing_ids,
        _ => total.estimated_ids,
    };
    Ok(Some((prefix, picked.into_iter().map(|id| (id, 0.0)).collect())))
}

/// A breakdown of a count or of money.
enum Figures {
    Count(Released<u64>),
    Money(Released<f64>),
}

fn axes_schema(names: &[&str]) -> Value {
    json!({ "type": "array", "items": s::one_of(names), "maxItems": 2, "uniqueItems": true })
}

fn filter_schema() -> Value {
    s::array(s::record(&[("dim", s::one_of(FILTER_AXES)), ("value", s::text(16))]), 2)
}

fn breakdown_input() -> Value {
    let axes: Vec<&str> = PERSON_AXES.iter().chain(POLICY_AXES).chain(CUSTOMER_AXES).copied().collect();
    s::object(
        &[
            ("measure", s::one_of(&["customers", "policies", "commission"])),
            ("by", axes_schema(&axes)),
            ("filter", filter_schema()),
            ("standing", s::one_of(&["in_force", "pending", "scheduled", "cancelled", "ended"])),
            ("period", s::period()),
            ("in", s::handle("s")),
        ],
        &["measure"],
    )
}

/// One dimension's value in an output, as `Dim` writes it.
fn dim_schema() -> Value {
    let one = |name: &str, value: Value| s::record(&[(name, value)]);
    json!({ "oneOf": [
        one("state", s::usps()),
        one("county", s::fips()),
        one("zip3", s::pattern("^[0-9]{3}$")),
        one("age_band", s::one_of(&["under_65", "65_69", "70_74", "75_79", "80_84", "85_89", "90_plus"])),
        one("plan_category", s::one_of(&["ma", "mapd", "pdp", "supplement", "ltc", "other"])),
        one("snp_type", s::one_of(&["d_snp", "c_snp", "i_snp", "none"])),
        one("cms_plan", s::plan_id()),
        one("carrier", json!({ "oneOf": [
            s::record(&[("cms", s::ref_text())]),
            s::record(&[("label", s::handle("ca"))]),
            { "const": "other" },
        ] })),
        one("month", s::month()),
        one("quarter", s::record(&[("year", s::year()), ("q", s::integer(1, 4))])),
        one("status", s::one_of(&["lead", "prospect", "client", "inactive"])),
        one("interest", s::one_of(&["ma", "mapd", "pdp", "supplement", "ltc", "other"])),
        one("catalog_plan", s::handle("pl")),
    ] })
}

/// A released breakdown's schema.
fn table_schema() -> Value {
    let cut = s::record(&[("at", s::array(dim_schema(), 2)), ("value", s::num())]);
    s::record(&[
        ("cells", s::array(cut, 2000)),
        ("total", s::num()),
        ("unknown", s::nullable(s::num())),
        ("chart", s::handle("ch")),
    ])
}

fn breakdown_output() -> Value {
    s::envelope(table_schema())
}

pub const BOOK_BREAKDOWN: Tool = Tool {
    name: "book_breakdown",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: breakdown_input,
    output: breakdown_output,
    run: book_breakdown,
};

// ---- book_overview ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OverviewArgs {
    period: Option<Period>,
}

/// A money figure with the counts its label states.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Amount {
    pub value: Num<f64>,
    /// Policies whose amount is a plan type's stand-in.
    pub estimated: Num<u64>,
    /// Policies left out because a date or the amount is missing.
    pub left_out: Num<u64>,
    /// The same figure a year earlier, when the book had policies then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prior: Option<Num<f64>>,
}

/// The money on the Book card. Absent while the commission switch is off.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Money {
    pub commission: Amount,
    pub residual: Amount,
    pub run_rate: Amount,
    pub pipeline: Amount,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Overview {
    pub customers: Table<u64>,
    pub in_force: Num<u64>,
    pub pending: Num<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money: Option<Money>,
}

wire_types!(Counted, Amount, Money, Overview);

/// Totals some policies with one of the money formulas.
type Formula<'f> = &'f dyn Fn(&[Policy]) -> money::Total;

/// A money total as items: one per counted policy with its own cents, then the policies it estimated and
/// the ones it left out. `undated_counts` keeps undated policies in, as the pipeline does.
fn money_pops(book: &Book, formula: Formula, day: NaiveDate, undated_counts: bool) -> [Pop; 3] {
    let all: Vec<&Held> = book.policies.iter().collect();
    money_pops_of(book, &all, formula, day, undated_counts)
}

/// `money_pops` over some of the book's policies.
fn money_pops_of(
    book: &Book,
    of: &[&Held],
    formula: Formula,
    day: NaiveDate,
    undated_counts: bool,
) -> [Pop; 3] {
    let all: Vec<Policy> = of.iter().map(|h| h.money.clone()).collect();
    let total = formula(&all);
    let held = |id: &String| of.iter().copied().find(|h| h.money.id == *id);
    let items = |ids: &[String], each: &dyn Fn(&Held) -> f64| Pop {
        items: ids.iter().filter_map(held).map(|h| policy_item(book, h, day, each(h))).collect(),
    };
    let own = |h: &Held| formula(std::slice::from_ref(&h.money)).cents as f64;
    let mut left: Vec<String> = if undated_counts { vec![] } else { total.undated_ids.clone() };
    for id in &total.missing_ids {
        if !left.contains(id) {
            left.push(id.clone());
        }
    }
    [items(&total.policy_ids, &own), items(&total.estimated_ids, &|_| 1.0), items(&left, &|_| 1.0)]
}

/// Releases one money figure of the Book card, and the same figure over `prior` when there is one.
fn amount(
    run: &mut Run,
    book: &Book,
    measure: &str,
    now: (Option<Period>, Formula),
    prior: Option<(Period, Formula)>,
    undated_counts: bool,
) -> std::result::Result<Result<Amount>, Rejected> {
    let day = run.cut();
    run.when = now.0;
    let [counted, estimated, left] = money_pops(book, now.1, day, undated_counts);
    let value = run.total(&Spec::new(measure, Unit::Dollars), &counted, sum)?;
    let estimated = run.total(&Spec::new(measure, Unit::Policies).part("estimated"), &estimated, count)?;
    let left_out = run.total(&Spec::new(measure, Unit::Policies).part("left_out"), &left, count)?;
    let prior = match prior {
        Some((when, formula)) => {
            run.when = Some(when);
            let [counted, _, _] = money_pops(book, formula, day, undated_counts);
            Some(run.total(&Spec::new(measure, Unit::Dollars), &counted, sum)?)
        }
        None => None,
    };
    Ok((|| {
        Ok(Amount { value: value?, estimated: estimated?, left_out: left_out?, prior: prior.transpose()? })
    })())
}

/// The period a year or more before, as the Reports page compares, when the book had started policies by
/// its end.
fn prior_period(
    period: Period,
    from: NaiveDate,
    to: NaiveDate,
    policies: &[Policy],
) -> Option<(NaiveDate, NaiveDate, Period)> {
    let (a, b) = earlier(from, to)?;
    if !policies.iter().any(|p| p.started(b) == Some(true)) {
        return None;
    }
    let back = u16::try_from(from.year() - a.year()).ok()?;
    let shifted = match period {
        Period::Month(m) => Period::Month(YearMonth::new(m.year().checked_sub(back)?, m.month())?),
        Period::Quarter(q) => Period::Quarter(Quarter::new(q.year().checked_sub(back)?, q.q())?),
        Period::PlanYear(y) => Period::PlanYear(Year::new(y.get().checked_sub(back)?)?),
        Period::Ytd => return None,
    };
    Some((a, b, shifted))
}

fn book_overview(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<OverviewArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some((mut run, book)) = Run::start(ctx, "book_overview")? else {
        return stale::<Overview>(ctx, a.period.unwrap_or_else(|| last_month(ctx.today)));
    };
    let day = run.cut();
    let period = a.period.unwrap_or_else(|| last_month(ctx.today));
    if let Err(rejected) = agg::check_period(period, day) {
        return refused(rejected);
    }
    let (from, to) = span(period, day);
    let end = to.min(day);

    // Counts as of the copy's day, as the Book card shows them.
    let spec = Spec::new("customers", Unit::People).by(vec![Axis::Status]);
    let by_status = released!(run.release(&spec, &customers(&book, day), &[enumerated(Axis::Status)], count));
    let in_force = standing_policies(&book, StandingArg::InForce, day, day, day);
    let in_force = released!(run.total(&Spec::new("policies:in_force", Unit::Policies), &in_force, count));
    let pending = Pop {
        items: book
            .policies
            .iter()
            .filter(|h| h.money.status == "pending")
            .map(|h| policy_item(&book, h, day, 1.0))
            .collect(),
    };
    let pending = released!(run.total(&Spec::new("policies:pending", Unit::Policies), &pending, count));

    let money = if run.config.commission {
        let policies: Vec<Policy> = book.policies.iter().map(|h| h.money.clone()).collect();
        let before = prior_period(period, from, end, &policies);
        let commission = |f, t| move |p: &[Policy]| money::commission(p, f, t, day);
        let residual = |f, t| move |p: &[Policy]| money::residual(p, f, t);
        let (now_c, now_r) = (commission(from, end), residual(from, end));
        let then_c = before.map(|(f, t, _)| commission(f, t));
        let then_r = before.map(|(f, t, _)| residual(f, t));
        let shifted = before.map(|(_, _, p)| p);
        let prior_c = shifted.zip(then_c.as_ref()).map(|(p, f)| (p, f as Formula));
        let prior_r = shifted.zip(then_r.as_ref()).map(|(p, f)| (p, f as Formula));
        let commission =
            released!(amount(&mut run, &book, "commission", (Some(period), &now_c), prior_c, false));
        let residual = released!(amount(&mut run, &book, "residual", (Some(period), &now_r), prior_r, false));
        let rate = move |p: &[Policy]| money::run_rate(p, day);
        let run_rate = released!(amount(&mut run, &book, "run_rate", (None, &rate), None, false));
        let pipeline = released!(amount(&mut run, &book, "pipeline", (None, &money::pipeline), None, true));
        Some(Money { commission, residual, run_rate, pipeline })
    } else {
        None
    };
    let chart = run.finish()?;
    let data = Overview { customers: by_status.table(chart), in_force, pending, money };
    Ok(ctx.envelope(Outcome::Ok, period, Some(data)))
}

fn overview_output() -> Value {
    let amount = s::object(
        &[("value", s::num()), ("estimated", s::num()), ("left_out", s::num()), ("prior", s::num())],
        &["value", "estimated", "left_out"],
    );
    let money = s::record(&[
        ("commission", amount.clone()),
        ("residual", amount.clone()),
        ("run_rate", amount.clone()),
        ("pipeline", amount),
    ]);
    s::envelope(s::object(
        &[("customers", table_schema()), ("in_force", s::num()), ("pending", s::num()), ("money", money)],
        &["customers", "in_force", "pending"],
    ))
}

pub const BOOK_OVERVIEW: Tool = Tool {
    name: "book_overview",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: || s::object(&[("period", s::period())], &[]),
    output: overview_output,
    run: book_overview,
};

// ---- book_trend ----

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TrendMeasure {
    Started,
    Ended,
    InForce,
    Commission,
    Residual,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Interval {
    Month,
    Quarter,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrendArgs {
    measure: TrendMeasure,
    interval: Interval,
    from: YearMonth,
    to: YearMonth,
    by: Option<String>,
}

/// The most buckets a series may have.
const MOST_BUCKETS: usize = 36;

fn first_of(m: YearMonth) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(i32::from(m.year()), u32::from(m.month()), 1)
}

/// The buckets of a series from the first month to the last, each with its first and last day. Buckets
/// that start after the copy's day are left out, as the Reports page does.
fn buckets(
    interval: Interval,
    from: YearMonth,
    to: YearMonth,
    day: NaiveDate,
) -> Vec<(Dim, NaiveDate, NaiveDate)> {
    let (Some(mut first), Some(end)) = (first_of(from), first_of(to)) else { return vec![] };
    if interval == Interval::Quarter {
        first = first.with_month0(first.month0() / 3 * 3).unwrap_or(first);
    }
    let step = if interval == Interval::Month { 1 } else { 3 };
    let mut out = vec![];
    while first <= end && first <= day && out.len() <= MOST_BUCKETS {
        let Some(next) = first.checked_add_months(Months::new(step)) else { break };
        let dim = match interval {
            Interval::Month => agg::month_of(first).map(Dim::Month),
            Interval::Quarter => agg::quarter_of(first).map(Dim::Quarter),
        };
        if let Some(dim) = dim {
            out.push((dim, first, (next - Days::new(1)).min(day)));
        }
        first = next;
    }
    out
}

fn book_trend(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<TrendArgs>(input) else { return refuse(Code::InvalidInput) };
    let by: Option<Vec<Axis>> = a.by.iter().map(|n| axis_of(n)).collect();
    let Some(by) = by else { return refuse(Code::InvalidInput) };
    if a.to < a.from {
        return refuse(Code::InvalidInput);
    }
    let config = Config::read(ctx.db())?;
    if let Some(code) = check_dims(config, &by, &[]) {
        return refuse(code);
    }
    let money = matches!(a.measure, TrendMeasure::Commission | TrendMeasure::Residual);
    if money && !config.commission {
        return refuse(Code::CommissionOff);
    }
    let as_of = Period::Month(a.to);
    let Some((mut run, book)) = Run::start(ctx, "book_trend")? else {
        return stale::<Table<u64>>(ctx, as_of);
    };
    let day = run.cut();
    for m in [a.from, a.to] {
        if let Err(rejected) = agg::check_period(Period::Month(m), day) {
            return refused(rejected);
        }
    }
    let series = buckets(a.interval, a.from, a.to, day);
    if series.len() > MOST_BUCKETS {
        return refuse(Code::PeriodOutOfRange);
    }
    run.span = Some(format!("{}..{}", a.from, a.to));
    let mut items = vec![];
    for held in &book.policies {
        let one = std::slice::from_ref(&held.money);
        for (bucket, first, last) in &series {
            let (first, last) = (*first, *last);
            let value = match a.measure {
                TrendMeasure::Started => {
                    (!money::started(one, first, last, day).policy_ids.is_empty()).then_some(1.0)
                }
                TrendMeasure::Ended => {
                    (!money::ended(one, first, last, day).policy_ids.is_empty()).then_some(1.0)
                }
                TrendMeasure::InForce => (held.money.in_force(first) == Some(true)).then_some(1.0),
                TrendMeasure::Commission => {
                    let total = money::commission(one, first, last, day);
                    (!total.policy_ids.is_empty()).then_some(total.cents as f64)
                }
                TrendMeasure::Residual => {
                    let total = money::residual(one, first, last);
                    (!total.policy_ids.is_empty()).then_some(total.cents as f64)
                }
            };
            if let Some(value) = value {
                let mut item = policy_item(&book, held, day, value);
                item.dims.push(bucket.clone());
                items.push(item);
            }
        }
    }
    let pop = Pop { items };
    let interval = if a.interval == Interval::Month { Axis::Month } else { Axis::Quarter };
    let mut axes = vec![interval];
    axes.extend(by.iter().copied());
    let mut values = vec![series.iter().map(|(d, _, _)| d.clone()).collect::<Vec<_>>()];
    values.extend(by.iter().map(|a| enumerated(*a)));
    let measure = match a.measure {
        TrendMeasure::Started => "started",
        TrendMeasure::Ended => "ended",
        TrendMeasure::InForce => "policies:in_force",
        TrendMeasure::Commission => "commission",
        TrendMeasure::Residual => "residual",
    };
    if money {
        let spec = Spec::new(measure, Unit::Dollars).by(axes);
        let released = released!(run.release(&spec, &pop, &values, sum));
        let warnings = match gaps(&mut run, &spec, &pop) {
            Ok(warnings) => warnings,
            Err(rejected) => return refused(rejected),
        };
        let chart = run.finish()?;
        return Ok(ctx.warned(released.status, as_of, Some(released.table(chart)), warnings));
    }
    let spec = Spec::new(measure, Unit::Policies).by(axes);
    let released = released!(run.release(&spec, &pop, &values, count));
    let warnings = match gaps(&mut run, &spec, &pop) {
        Ok(warnings) => warnings,
        Err(rejected) => return refused(rejected),
    };
    let chart = run.finish()?;
    Ok(ctx.warned(released.status, as_of, Some(released.table(chart)), warnings))
}

fn trend_input() -> Value {
    let axes: Vec<&str> = PERSON_AXES.iter().chain(POLICY_AXES).copied().collect();
    s::object(
        &[
            ("measure", s::one_of(&["started", "ended", "in_force", "commission", "residual"])),
            ("interval", s::one_of(&["month", "quarter"])),
            ("from", s::month()),
            ("to", s::month()),
            ("by", s::one_of(&axes)),
        ],
        &["measure", "interval", "from", "to"],
    )
}

pub const BOOK_TREND: Tool = Tool {
    name: "book_trend",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["book_breakdown"],
    input: trend_input,
    output: breakdown_output,
    run: book_trend,
};

// ---- funnel ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RangeArgs {
    from: YearMonth,
    to: YearMonth,
}

impl RangeArgs {
    /// The first and last day, and the last of them that has come. `None` when the range is backwards.
    fn days(&self, day: NaiveDate) -> Option<(NaiveDate, NaiveDate, NaiveDate)> {
        let from = first_of(self.from)?;
        let to = first_of(self.to)?.checked_add_months(Months::new(1))? - Days::new(1);
        (from <= to && from <= day).then_some((from, to, to.min(day)))
    }

    fn check(&self, day: NaiveDate) -> std::result::Result<(), Rejected> {
        agg::check_period(Period::Month(self.from), day)?;
        agg::check_period(Period::Month(self.to), day)
    }
}

/// The median of whole days, as a number of days.
fn median_days(mut days: Vec<i64>) -> Option<f64> {
    days.sort_unstable();
    let n = days.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(days[n / 2] as f64),
        _ => Some((days[n / 2 - 1] + days[n / 2]) as f64 / 2.0),
    }
}

/// The median time from a status to Client.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Median {
    pub status: Status,
    /// `None` when nobody made the step.
    pub days: Option<Num<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Funnel {
    /// People who entered each status in the period.
    pub entered: Table<u64>,
    /// Leads and prospects who entered in the period and later became Client.
    pub became_client: Table<u64>,
    /// Leads who became Client without being a Prospect.
    pub direct: Num<u64>,
    pub median_days: Vec<Median>,
}

wire_types!(Median, Funnel);

const CLIENT: &str = "client";

fn funnel(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<RangeArgs>(input) else { return refuse(Code::InvalidInput) };
    let as_of = Period::Month(a.to);
    let Some((mut run, book)) = Run::start(ctx, "funnel")? else { return stale::<Funnel>(ctx, as_of) };
    let day = run.cut();
    if let Err(rejected) = a.check(day) {
        return refused(rejected);
    }
    let Some((from, _, end)) = a.days(day) else { return refuse(Code::InvalidInput) };
    run.span = Some(format!("{}..{}", a.from, a.to));
    let mut steps: BTreeMap<&str, Vec<&Step>> = BTreeMap::new();
    for step in &book.steps {
        steps.entry(step.customer.as_str()).or_default().push(step);
    }
    let (mut entered, mut became, mut direct) = (vec![], vec![], vec![]);
    let mut waits: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for person in &book.people {
        let mine = steps.get(person.id.as_str()).map(Vec::as_slice).unwrap_or_default();
        for status in ["lead", "prospect", CLIENT, "inactive"] {
            let Some(at) =
                mine.iter().position(|s| s.new == status && s.day.is_some_and(|d| from <= d && d <= end))
            else {
                continue;
            };
            let dim = vec![Dim::Status(status_of(status).unwrap_or(Status::Lead))];
            entered.push(Item::new(Some(&person.id), dim.clone(), 1.0));
            if status == CLIENT || status == "inactive" {
                continue;
            }
            let later = (at + 1..mine.len()).find(|i| mine[*i].new == CLIENT && mine[*i].day.is_some());
            if let Some(to) = later {
                became.push(Item::new(Some(&person.id), dim, 1.0));
                if let (Some(start), Some(stop)) = (mine[at].day, mine[to].day) {
                    waits.entry(status).or_default().push((stop - start).num_days());
                }
                if status == "lead" && !mine[at + 1..to].iter().any(|s| s.new == "prospect") {
                    direct.push(Item::new(Some(&person.id), vec![], 1.0));
                }
            }
        }
    }
    let statuses = enumerated(Axis::Status);
    let entered = Pop { items: entered };
    let spec = Spec::new("entered", Unit::People).by(vec![Axis::Status]);
    let entered = released!(run.release(&spec, &entered, &[statuses], count));
    let became = Pop { items: became };
    let leads = vec![Dim::Status(Status::Lead), Dim::Status(Status::Prospect)];
    let spec = Spec::new("became_client", Unit::People).by(vec![Axis::Status]);
    let became = released!(run.release(&spec, &became, &[leads], count));
    let direct = released!(run.total(&Spec::new("direct", Unit::People), &Pop { items: direct }, count));
    let mut medians = vec![];
    for (status, name) in [(Status::Lead, "median_days:lead"), (Status::Prospect, "median_days:prospect")] {
        let key = if status == Status::Lead { "lead" } else { "prospect" };
        let days = waits.remove(key).unwrap_or_default();
        let n = days.len() as u64;
        let days = match median_days(days) {
            Some(value) => {
                let data = Data { cells: vec![], unknown: None, total: Exact::new(vec![], value, n) };
                Some(released!(run.release_with(&Spec::new(name, Unit::Days), &data, n, |_| n)).total)
            }
            None => None,
        };
        medians.push(Median { status, days });
    }
    let chart = run.finish()?;
    let data = Funnel {
        entered: entered.table(chart),
        became_client: became.table(chart),
        direct,
        median_days: medians,
    };
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(data)))
}

fn range_input() -> Value {
    s::record(&[("from", s::month()), ("to", s::month())])
}

fn funnel_output() -> Value {
    let median = s::record(&[("status", s::one_of(&["lead", "prospect"])), ("days", s::nullable(s::num()))]);
    s::envelope(s::record(&[
        ("entered", table_schema()),
        ("became_client", table_schema()),
        ("direct", s::num()),
        ("median_days", s::array(median, 2)),
    ]))
}

pub const FUNNEL: Tool = Tool {
    name: "funnel",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: range_input,
    output: funnel_output,
    run: funnel,
};

// ---- retention ----

/// What was kept from the start of a period to its end.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kept {
    pub base: Num<u64>,
    pub kept: Num<u64>,
    /// A percentage of the base. `None` when the base is empty.
    pub rate: Option<Num<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Retention {
    pub policies: Kept,
    pub customers: Kept,
    /// Policies left out because a date they need is missing.
    pub undated: Num<u64>,
}

wire_types!(Kept, Retention);

/// Releases a base, what was kept from it and the rate. People are counted for both.
fn kept(
    run: &mut Run,
    measure: &str,
    unit: Unit,
    base: Pop,
    kept: Pop,
) -> std::result::Result<Result<Kept>, Rejected> {
    let named = |part: &'static str| (format!("retention:{measure}:{part}"), part);
    let (base_name, _) = named("base");
    let (kept_name, _) = named("kept");
    let (rate_name, _) = named("rate");
    let total = base.items.len() as u64;
    let held = kept.items.len() as u64;
    let base_people = base.people(&[]);
    let kept_people = kept.people(&[]);
    let base_num = run.total(&Spec::new(&base_name, unit), &base, count)?;
    let kept_num = run.total(&Spec::new(&kept_name, unit), &kept, count)?;
    let rate = if total == 0 {
        None
    } else {
        let value = (held as f64 * 1000.0 / total as f64).round() / 10.0;
        let data = Data {
            cells: vec![],
            unknown: None,
            total: Exact::rate(vec![], value, kept_people, base_people),
        };
        Some(
            run.release_with(&Spec::new(&rate_name, Unit::Rate), &data, base_people, |_| base_people)?
                .map(|r| r.total),
        )
    };
    Ok((|| Ok(Kept { base: base_num?, kept: kept_num?, rate: rate.transpose()? }))())
}

fn retention(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<RangeArgs>(input) else { return refuse(Code::InvalidInput) };
    let as_of = Period::Month(a.to);
    let Some((mut run, book)) = Run::start(ctx, "retention")? else { return stale::<Retention>(ctx, as_of) };
    let day = run.cut();
    if let Err(rejected) = a.check(day) {
        return refused(rejected);
    }
    let Some((first, to, _)) = a.days(day) else { return refuse(Code::InvalidInput) };
    let last = to.succ_opt().unwrap_or(to).min(day);
    run.span = Some(format!("{}..{}", a.from, a.to));
    let (mut base, mut stayed, mut undated) = (vec![], vec![], vec![]);
    // For each customer: any policy in force, and any unknown, on each day.
    let mut owners: BTreeMap<&str, [(bool, bool); 2]> = BTreeMap::new();
    for held in &book.policies {
        let days = [held.money.in_force(first), held.money.in_force(last)];
        let item = || policy_item(&book, held, day, 1.0);
        match days {
            [Some(true), Some(then)] => {
                base.push(item());
                if then {
                    stayed.push(item());
                }
            }
            [None, _] | [Some(true), None] => undated.push(item()),
            [Some(false), _] => {}
        }
        if let Some(customer) = held.customer.as_deref() {
            let entry = owners.entry(customer).or_default();
            for (known, state) in days.iter().zip(entry) {
                state.0 |= *known == Some(true);
                state.1 |= known.is_none();
            }
        }
    }
    let (mut had, mut kept_people) = (vec![], vec![]);
    for (id, [start, end]) in owners {
        let known = |(any, unknown): (bool, bool)| if any { Some(true) } else { (!unknown).then_some(false) };
        if let (Some(true), Some(then)) = (known(start), known(end)) {
            had.push(Item::new(Some(id), vec![], 1.0));
            if then {
                kept_people.push(Item::new(Some(id), vec![], 1.0));
            }
        }
    }
    let policies =
        released!(kept(&mut run, "policies", Unit::Policies, Pop { items: base }, Pop { items: stayed }));
    let customers =
        released!(kept(&mut run, "customers", Unit::People, Pop { items: had }, Pop { items: kept_people }));
    let undated =
        released!(run.total(&Spec::new("retention:undated", Unit::Policies), &Pop { items: undated }, count));
    let _ = run.finish()?;
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(Retention { policies, customers, undated })))
}

fn retention_output() -> Value {
    let kept = s::record(&[("base", s::num()), ("kept", s::num()), ("rate", s::nullable(s::num()))]);
    s::envelope(s::record(&[("policies", kept.clone()), ("customers", kept), ("undated", s::num())]))
}

pub const RETENTION: Tool = Tool {
    name: "retention",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: range_input,
    output: retention_output,
    run: retention,
};

// ---- turning_65 ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TurningArgs {
    months_ahead: u8,
    by: Option<String>,
}

/// Counts of people turning 65, by birthday month, and the set they make.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Turning {
    pub months: Table<u64>,
    pub set: Handle,
}

wire_types!(Turning);

fn turning_65(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<TurningArgs>(input) else { return refuse(Code::InvalidInput) };
    let by = match a.by.as_deref() {
        None => vec![],
        Some("state") => vec![Axis::State],
        Some("county") => vec![Axis::County],
        Some(_) => return refuse(Code::InvalidInput),
    };
    if !(1..=12).contains(&a.months_ahead) {
        return refuse(Code::InvalidInput);
    }
    if let Some(code) = check_dims(Config::read(ctx.db())?, &by, &[]) {
        return refuse(code);
    }
    let Some((mut run, book)) = Run::start(ctx, "turning_65")? else {
        return stale::<Turning>(ctx, last_month(ctx.today));
    };
    let day = run.cut();
    let as_of = run.month();
    let Some(end) = day.checked_add_months(Months::new(u32::from(a.months_ahead))) else {
        return refuse(Code::InvalidInput);
    };
    // Birthdays from the copy's day up to the day before the same date `months_ahead` months on.
    let window = (end - day).num_days() - 1;
    let term = format!("t65_in=within_months:{}", a.months_ahead);
    let (mut items, mut members) = (vec![], vec![]);
    for person in &book.people {
        let mut dims = person.dims(day);
        let mut item_terms = vec![];
        if let Some(found) = person.birth.as_deref().and_then(|b| age::turning_65(b, day, window)) {
            dims.extend(agg::month_of(found.on).map(Dim::Month));
            item_terms.push(term.clone());
            members.push(person.id.clone());
        }
        items.push(Item {
            person: Some(person.id.clone()),
            dims,
            terms: item_terms,
            value: 1.0,
            record: None,
        });
    }
    let mut months = vec![];
    let mut at = day.with_day(1).unwrap_or(day);
    while at < end {
        months.extend(agg::month_of(at).map(Dim::Month));
        let Some(next) = at.checked_add_months(Months::new(1)) else { break };
        at = next;
    }
    let pop = Pop { items };
    let mut axes = vec![Axis::Month];
    axes.extend(by.iter().copied());
    let spec = Spec::new("customers", Unit::People).by(axes).terms(vec![term.clone()]);
    let released = released!(run.release(&spec, &pop, &[months], count));
    // A missing birth date keeps a person out of every month, so its warning counts the whole book.
    let birth = format!("unknown={}", Axis::AgeBand.name());
    let everyone = Spec::new("customers", Unit::People);
    let missing =
        run.warning(&everyone, &customers(&book, day), &birth, |count| Warning::MissingBirthDate { count });
    let warnings =
        match missing.and_then(|missing| Ok([vec![missing], gaps(&mut run, &spec, &pop)?].concat())) {
            Ok(warnings) => warnings,
            Err(rejected) => return refused(rejected),
        };
    let withheld = released.total.value.value().is_none();
    let set = run.set(Prefix::Person, members, vec![term], withheld)?;
    let status = released.status;
    let chart = run.finish()?;
    Ok(ctx.warned(status, as_of, Some(Turning { months: released.table(chart), set }), warnings))
}

fn turning_input() -> Value {
    s::object(
        &[("months_ahead", s::integer(1, 12)), ("by", s::one_of(&["state", "county"]))],
        &["months_ahead"],
    )
}

fn turning_output() -> Value {
    s::envelope(s::record(&[("months", table_schema()), ("set", s::handle("s"))]))
}

pub const TURNING_65: Tool = Tool {
    name: "turning_65",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::CountsOnly,
    needs: &[],
    input: turning_input,
    output: turning_output,
    run: turning_65,
};

// ---- renewal_exposure ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenewalArgs {
    plan_year: u16,
}

/// What `not_found` means: a plan missing from next year's data is only "not found", never "terminated".
/// Only CMS's plan crosswalk says a plan ends, and those policies count in `terminated` instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewalNote {
    NotFoundInNextYearsCmsData,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Renewal {
    pub plan_year: Year,
    pub next_year: Year,
    /// Policies of the plan year in force on the copy's day.
    pub policies: Num<u64>,
    /// Their CMS plan is in next year's data under the same id, or under the id the crosswalk names.
    pub continues: Num<u64>,
    /// CMS's plan crosswalk says their plan is terminated or not renewed.
    pub terminated: Num<u64>,
    /// Whether the crosswalk into next year is in the public cache. Without it nothing counts as terminated.
    pub crosswalk: bool,
    /// Their CMS plan is not found in next year's data.
    pub not_found: Num<u64>,
    /// They have no CMS plan id to look for.
    pub no_cms_id: Num<u64>,
    /// The policies not found, by CMS plan.
    pub not_found_by_plan: Table<u64>,
    pub note: RenewalNote,
    /// The customers and the policies that were not found.
    pub people: Handle,
    pub policy_set: Handle,
}

wire_types!(RenewalNote, Renewal);

fn renewal_exposure(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<RenewalArgs>(input) else { return refuse(Code::InvalidInput) };
    let (Some(year), Some(next)) = (Year::new(a.plan_year), Year::new(a.plan_year.saturating_add(1))) else {
        return refuse(Code::InvalidInput);
    };
    let as_of = Period::PlanYear(year);
    let loaded = |y: Year| -> Result<bool> {
        Ok(!CMS_DATASETS.read_where(ctx.db(), &[("plan_year", Sql::Integer(y.get().into()))])?.is_empty())
    };
    if !loaded(next)? {
        return Ok(ctx.envelope::<Option<Renewal>>(Outcome::Unavailable, as_of, None));
    }
    let Some((mut run, book)) = Run::start(ctx, "renewal_exposure")? else {
        return stale::<Renewal>(ctx, as_of);
    };
    let day = run.cut();
    run.when = Some(as_of);
    let walk = match super::news::cache(ctx)? {
        Some(cache) if cache.has_crosswalk(next.get().into())? => Some(cache),
        _ => None,
    };
    let mut items = vec![];
    let (mut people, mut policies) = (BTreeSet::new(), vec![]);
    for held in book
        .policies
        .iter()
        .filter(|h| h.plan_year == Some(a.plan_year) && h.money.in_force(day) == Some(true))
    {
        let outcome = match held.cms {
            None => "no_cms_id",
            Some(id) => {
                let text = id.to_string();
                let key: Vec<String> = text.split('-').map(str::to_owned).collect();
                let line = match (&walk, <[String; 3]>::try_from(key)) {
                    (Some(cache), Ok(key)) => cache.crosswalk(next.get().into(), &key)?,
                    _ => None,
                };
                let found = |id: &str| -> Result<&str> {
                    Ok(if cms_plan(ctx.db(), id, next.get())?.is_some() { "continues" } else { "not_found" })
                };
                match line {
                    Some(line) if line.status == "terminated" => "terminated",
                    Some(line) => match line.current {
                        Some(current) => found(&current.join("-"))?,
                        None => found(&text)?,
                    },
                    None => found(&text)?,
                }
            }
        };
        if outcome == "not_found" || outcome == "terminated" {
            people.extend(held.customer.clone());
            policies.push(held.money.id.clone());
        }
        items.push(policy_item(&book, held, day, 1.0).term(format!("renewal={outcome}")));
    }
    let pop = Pop { items };
    let mut counts = vec![];
    for outcome in ["continues", "not_found", "no_cms_id", "terminated"] {
        let spec = Spec::new("renewal", Unit::Policies).terms(vec![format!("renewal={outcome}")]);
        counts.push(released!(run.total(&spec, &pop, count)));
    }
    let total = released!(run.total(&Spec::new("renewal", Unit::Policies), &pop, count));
    let spec = Spec::new("renewal", Unit::Policies)
        .by(vec![Axis::CmsPlan])
        .terms(vec!["renewal=not_found".to_owned()]);
    let by_plan = released!(run.release(&spec, &pop, &[], count));
    let lineage = vec![format!("renewal_affected_year={}", a.plan_year)];
    let withheld = counts[1].value.value().is_none() || counts[3].value.value().is_none();
    let people = run.set(Prefix::Person, people.into_iter().collect(), lineage.clone(), withheld)?;
    let policy_set = run.set(Prefix::Policy, policies, lineage, withheld)?;
    let label = sanitize(Public::Name, &format!("CMS plan data {}", next.get()));
    ctx.source(
        &format!("cms_landscape:{}", next.get()),
        super::super::wire::SourceKind::CmsLandscape,
        super::super::wire::Tier::Gov,
        label,
    )?;
    let chart = run.finish()?;
    let [continues, not_found, no_cms_id, terminated]: [Num<u64>; 4] =
        counts.try_into().map_err(|_| crate::error::AppError::Storage)?;
    let data = Renewal {
        plan_year: year,
        next_year: next,
        policies: total,
        continues,
        terminated,
        crosswalk: walk.is_some(),
        not_found,
        no_cms_id,
        not_found_by_plan: by_plan.table(chart),
        note: RenewalNote::NotFoundInNextYearsCmsData,
        people,
        policy_set,
    };
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(data)))
}

fn renewal_output() -> Value {
    s::envelope(s::record(&[
        ("plan_year", s::year()),
        ("next_year", s::year()),
        ("policies", s::num()),
        ("continues", s::num()),
        ("terminated", s::num()),
        ("crosswalk", s::boolean()),
        ("not_found", s::num()),
        ("no_cms_id", s::num()),
        ("not_found_by_plan", table_schema()),
        ("note", s::one_of(&["not_found_in_next_years_cms_data"])),
        ("people", s::handle("s")),
        ("policy_set", s::handle("s")),
    ]))
}

pub const RENEWAL_EXPOSURE: Tool = Tool {
    name: "renewal_exposure",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::CountsOnly,
    needs: &["landscape_changes"],
    input: || s::record(&[("plan_year", s::year())]),
    output: renewal_output,
    run: renewal_exposure,
};

// ---- attention_summary ----

/// A bucket of tasks: how many, how many have no customer, and the set.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tasks {
    pub count: Counted,
    pub unlinked: Counted,
    pub set: Handle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Events {
    pub count: Counted,
    pub set: Handle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewKind {
    Customer,
    Policy,
    Plan,
    Event,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewReason {
    NoEffectiveDate,
    Review,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToReview {
    pub kind: ReviewKind,
    pub reason: ReviewReason,
    pub count: Counted,
    pub set: Handle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attention {
    pub overdue: Tasks,
    pub due_today: Tasks,
    pub done_today: Tasks,
    pub follow_ups_7d: Tasks,
    pub events_14d: Events,
    pub review: Vec<ToReview>,
}

wire_types!(Tasks, Events, ReviewKind, ReviewReason, ToReview, Attention);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

/// What is to review: its kind and reason, the handle kind of its records, and each record with its
/// customer.
type Review = (ReviewKind, ReviewReason, Prefix, Vec<(String, Option<String>)>);

fn attention_summary(ctx: &Ctx, input: Value) -> Result<Sent> {
    if args::<NoArgs>(input).is_none() {
        return refuse(Code::InvalidInput);
    }
    let Some((mut run, book)) = Run::start(ctx, "attention_summary")? else {
        return stale::<Attention>(ctx, last_month(ctx.today));
    };
    let day = run.cut();
    let as_of = run.month();
    let now = day.and_time(NaiveTime::MIN);
    // Each task once, with the buckets it is in and whether it has a customer.
    let mut items = vec![];
    for task in &book.tasks {
        let mut item = Item::new(task.customer.as_deref(), vec![], 1.0);
        match tasks::due(&task.row, now) {
            tasks::Due::Overdue => item.terms.push("due=overdue".into()),
            tasks::Due::Today => item.terms.push("due=today".into()),
            tasks::Due::Week if task.follow_up => item.terms.push("due=follow_up_7d".into()),
            tasks::Due::Completed if task.completed == Some(day) => item.terms.push("due=done_today".into()),
            _ => {}
        }
        if task.customer.is_none() {
            item.terms.push("linked=none".into());
        }
        items.push((task.id.clone(), item));
    }
    let pop = Pop { items: items.iter().map(|(_, i)| i.clone()).collect() };
    let bucket = |run: &mut Run, due: &str| -> std::result::Result<Result<Tasks>, Rejected> {
        let term = format!("due={due}");
        let count = run.count(&Spec::new("tasks", Unit::Tasks).terms(vec![term.clone()]), &pop)?;
        let unlinked = run
            .count(&Spec::new("tasks", Unit::Tasks).terms(vec![term.clone(), "linked=none".into()]), &pop)?;
        let members = items.iter().filter(|(_, i)| i.meets(&term)).map(|(id, _)| id.clone()).collect();
        Ok((|| {
            let count = count?;
            let withheld = !matches!(count.count, Count::Released(c) if c.value().is_some());
            Ok(Tasks {
                count,
                unlinked: unlinked?,
                set: run.set(Prefix::Task, members, vec![term.clone()], withheld)?,
            })
        })())
    };
    let overdue = released!(bucket(&mut run, "overdue"));
    let due_today = released!(bucket(&mut run, "today"));
    let done_today = released!(bucket(&mut run, "done_today"));
    let follow_ups_7d = released!(bucket(&mut run, "follow_up_7d"));

    let until = day + Days::new(14);
    let soon: Vec<&Event> = book
        .events
        .iter()
        .filter(|e| matches!(e.status.as_str(), "planned" | "in_progress"))
        .filter(|e| e.date.is_some_and(|d| day <= d && d <= until))
        .collect();
    // An event has no customer of its own. A meeting's attendees who are customers are behind it.
    let events = Pop {
        items: soon
            .iter()
            .map(|e| {
                let who = (e.kind == Some(EventKind::Meeting))
                    .then(|| e.attendees.iter().find_map(|a| a.customer.clone()))
                    .flatten();
                Item::new(who.as_deref(), vec![], 1.0).term("due=events_14d")
            })
            .collect(),
    };
    let count = released!(
        run.count(&Spec::new("events", Unit::Events).terms(vec!["due=events_14d".into()]), &events)
    );
    let withheld = !matches!(count.count, Count::Released(c) if c.value().is_some());
    let set = run.set(
        Prefix::Event,
        soon.iter().map(|e| e.id.clone()).collect(),
        vec!["due=events_14d".into()],
        withheld,
    )?;
    let events_14d = Events { count, set };

    let no_date = |h: &&Held| h.money.status == "active" && h.money.effective.is_none();
    let groups: [Review; 5] = [
        (
            ReviewKind::Customer,
            ReviewReason::Review,
            Prefix::Person,
            book.people.iter().filter(|p| p.review).map(|p| (p.id.clone(), Some(p.id.clone()))).collect(),
        ),
        (
            ReviewKind::Policy,
            ReviewReason::NoEffectiveDate,
            Prefix::Policy,
            book.policies.iter().filter(no_date).map(|h| (h.money.id.clone(), h.customer.clone())).collect(),
        ),
        (
            ReviewKind::Policy,
            ReviewReason::Review,
            Prefix::Policy,
            book.policies
                .iter()
                .filter(|h| h.review && !no_date(h))
                .map(|h| (h.money.id.clone(), h.customer.clone()))
                .collect(),
        ),
        (
            ReviewKind::Plan,
            ReviewReason::Review,
            Prefix::Plan,
            book.plans_to_review.iter().map(|id| (id.clone(), None)).collect(),
        ),
        (
            ReviewKind::Event,
            ReviewReason::Review,
            Prefix::Event,
            book.events.iter().filter(|e| e.review).map(|e| (e.id.clone(), None)).collect(),
        ),
    ];
    let mut review = vec![];
    for (kind, reason, prefix, found) in groups {
        let term = format!(
            "review={}:{}",
            serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
            serde_json::to_value(reason).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
        );
        let pop = Pop {
            items: found
                .iter()
                .map(|(_, who)| Item::new(who.as_deref(), vec![], 1.0).term(term.clone()))
                .collect(),
        };
        let unit = match kind {
            ReviewKind::Customer => Unit::People,
            ReviewKind::Policy => Unit::Policies,
            ReviewKind::Plan => Unit::Plans,
            ReviewKind::Event => Unit::Events,
        };
        let count = released!(run.count(&Spec::new("review", unit).terms(vec![term.clone()]), &pop));
        let withheld = !matches!(count.count, Count::Released(c) if c.value().is_some());
        let set = run.set(prefix, found.into_iter().map(|(id, _)| id).collect(), vec![term], withheld)?;
        review.push(ToReview { kind, reason, count, set });
    }
    let _ = run.finish()?;
    let data = Attention { overdue, due_today, done_today, follow_ups_7d, events_14d, review };
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(data)))
}

/// A count that may be withheld, with its figure handle.
fn counted_schema() -> Value {
    s::record(&[("id", s::handle("f")), ("count", json!({ "anyOf": [s::cell(), { "const": "withheld" }] }))])
}

fn attention_output() -> Value {
    let tasks =
        s::record(&[("count", counted_schema()), ("unlinked", counted_schema()), ("set", s::handle("s"))]);
    let review = s::record(&[
        ("kind", s::one_of(&["customer", "policy", "plan", "event"])),
        ("reason", s::one_of(&["no_effective_date", "review"])),
        ("count", counted_schema()),
        ("set", s::handle("s")),
    ]);
    s::envelope(s::record(&[
        ("overdue", tasks.clone()),
        ("due_today", tasks.clone()),
        ("done_today", tasks.clone()),
        ("follow_ups_7d", tasks),
        ("events_14d", s::record(&[("count", counted_schema()), ("set", s::handle("s"))])),
        ("review", s::array(review, 5)),
    ]))
}

pub const ATTENTION_SUMMARY: Tool = Tool {
    name: "attention_summary",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::CountsOnly,
    needs: &[],
    input: || s::object(&[], &[]),
    output: attention_output,
    run: attention_summary,
};

// ---- event_performance ----

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum EventBy {
    EventKind,
    Venue,
    Weekday,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PerformanceArgs {
    from: YearMonth,
    to: YearMonth,
    event: Option<String>,
    by: Option<EventBy>,
}

/// Where an event's attended and prospect counts came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    List,
    Override,
}

/// What a row of `event_performance` is about: one group, the events with no value for the grouping, or
/// the whole window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKey {
    At(Dim),
    Unknown,
    All,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventMoney {
    pub cost: Num<f64>,
    pub expected_commission: Num<f64>,
    pub cost_per_policy: Option<Num<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventRow {
    pub key: EventKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<Basis>,
    pub events: Num<u64>,
    pub registered: Num<u64>,
    pub attended: Num<u64>,
    pub prospects: Num<u64>,
    pub policies: Num<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money: Option<EventMoney>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Performance {
    pub rows: Vec<EventRow>,
    pub chart: Handle,
}

wire_types!(Basis, EventKey, EventMoney, EventRow, Performance);

/// One group's figures and the customers behind its policies.
#[derive(Default, Clone)]
struct Tally {
    events: u64,
    registered: u64,
    attended: u64,
    prospects: u64,
    policies: u64,
    cost: i64,
    commission: i64,
    owners: BTreeSet<String>,
    /// Its cells need 11 attendees: a meeting, a group or total that holds one, or a venue used only by
    /// meetings.
    strict: bool,
    basis: Option<Basis>,
}

impl Tally {
    fn add(&mut self, other: &Tally) {
        self.events += other.events;
        self.registered += other.registered;
        self.attended += other.attended;
        self.prospects += other.prospects;
        self.policies += other.policies;
        self.cost += other.cost;
        self.commission += other.commission;
        self.owners.extend(other.owners.iter().cloned());
        // A group that holds a meeting needs 11 attendees, or the meeting's figures would show in it.
        self.strict |= other.strict;
    }

    /// The people behind a figure: each attendee is one, a policy's are its customers, and an event count
    /// or a cost has none of its own. Under a strict group with fewer than 11 attendees, every figure is
    /// treated as one person, so it is hidden.
    fn people(&self, measure: &str) -> u64 {
        if self.strict && self.attended < agg::K {
            return 1;
        }
        match measure {
            "registered" => self.registered,
            "attended" => self.attended,
            "prospects" => self.prospects,
            "policies" | "expected_commission" | "cost_per_policy" => self.owners.len() as u64,
            _ => 0,
        }
    }
}

fn weekday(day: NaiveDate) -> Weekday {
    match day.weekday() {
        chrono::Weekday::Mon => Weekday::Mon,
        chrono::Weekday::Tue => Weekday::Tue,
        chrono::Weekday::Wed => Weekday::Wed,
        chrono::Weekday::Thu => Weekday::Thu,
        chrono::Weekday::Fri => Weekday::Fri,
        chrono::Weekday::Sat => Weekday::Sat,
        chrono::Weekday::Sun => Weekday::Sun,
    }
}

/// The venues used only by meetings. Their cells need 11 attendees (`tools.md` §7.4).
fn meeting_venues(events: &[&Event]) -> BTreeSet<String> {
    let mut venues: BTreeMap<&str, bool> = BTreeMap::new();
    for e in events {
        if let Some(v) = &e.venue {
            *venues.entry(v).or_insert(true) &= e.kind == Some(EventKind::Meeting);
        }
    }
    venues.into_iter().filter(|(_, only)| *only).map(|(v, _)| v.to_owned()).collect()
}

/// The figures of one event.
fn event_tally(book: &Book, e: &Event, day: NaiveDate) -> Tally {
    let typed = e.outcome.and_then(|(attended, _)| attended);
    let listed = e.attendees.iter().filter(|x| x.attended).count() as u64;
    let prospects = match e.outcome.and_then(|(_, p)| p) {
        Some(p) => p.max(0) as u64,
        None => {
            e.attendees.iter().filter(|x| x.attended && x.role.as_deref() == Some("prospect")).count() as u64
        }
    };
    let primary: Vec<Policy> =
        e.links.iter().filter(|l| l.2).map(|l| book.policies[l.0].money.clone()).collect();
    Tally {
        events: 1,
        registered: e.attendees.iter().filter(|x| x.registered).count() as u64,
        attended: typed.map_or(listed, |n| n.max(0) as u64),
        prospects,
        policies: e.links.len() as u64,
        cost: e.cost,
        commission: money::commission(&primary, NaiveDate::MIN, day, day).cents,
        owners: e.links.iter().filter_map(|l| book.policies[l.0].customer.clone()).collect(),
        strict: e.kind == Some(EventKind::Meeting),
        basis: Some(if typed.is_some() { Basis::Override } else { Basis::List }),
    }
}

fn event_performance(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<PerformanceArgs>(input) else { return refuse(Code::InvalidInput) };
    if a.to < a.from || (a.event.is_some() && a.by.is_some()) {
        return refuse(Code::InvalidInput);
    }
    let only = match &a.event {
        None => None,
        Some(text) => match ctx.map.resolve(ctx.db(), text, Prefix::Event) {
            Ok(entry) => match entry.target {
                Target::Record(id) => Some(id),
                _ => return refuse(Code::UnknownHandle),
            },
            Err(HandleError::Vault(error)) => return Err(error),
            Err(_) => return refuse(Code::UnknownHandle),
        },
    };
    let as_of = Period::Month(a.to);
    let Some((mut run, book)) = Run::start(ctx, "event_performance")? else {
        return stale::<Performance>(ctx, as_of);
    };
    let day = run.cut();
    let range = RangeArgs { from: a.from, to: a.to };
    if let Err(rejected) = range.check(day) {
        return refused(rejected);
    }
    let Some((from, to, _)) = range.days(day) else { return refuse(Code::InvalidInput) };
    run.span = Some(format!("{}..{}", a.from, a.to));
    let chosen: Vec<&Event> = book
        .events
        .iter()
        .filter(|e| e.date.is_some_and(|d| from <= d && d <= to))
        .filter(|e| only.as_ref().is_none_or(|id| *id == e.id))
        .collect();
    let meetings_only = meeting_venues(&chosen);

    // Each group's figures, keyed by its local value so each handle is made once.
    let mut groups: BTreeMap<String, (Option<Dim>, Tally, usize)> = BTreeMap::new();
    let mut unknown = Tally::default();
    let mut whole = Tally::default();
    for e in &chosen {
        let tally = event_tally(&book, e, day);
        whole.add(&tally);
        let key = match a.by {
            None => Some((format!("event:{}", e.id), None)),
            Some(EventBy::EventKind) => e.kind.map(|k| (format!("kind:{k:?}"), Some(Dim::EventKind(k)))),
            Some(EventBy::Weekday) => e.date.map(|d| {
                (format!("weekday:{}", d.weekday().num_days_from_monday()), Some(Dim::Weekday(weekday(d))))
            }),
            Some(EventBy::Venue) => e.venue.as_ref().map(|v| (format!("venue:{v}"), None)),
        };
        let Some((key, dim)) = key else {
            unknown.add(&tally);
            continue;
        };
        let dim = match (dim, a.by) {
            (Some(dim), _) => dim,
            (None, Some(EventBy::Venue)) => match groups.get(&key) {
                Some((Some(dim), _, _)) => dim.clone(),
                _ => Dim::Venue(ctx.mint(Prefix::Venue, Target::Value(e.venue.clone().unwrap_or_default()))?),
            },
            (None, _) => Dim::Event(ctx.mint(Prefix::Event, Target::Record(e.id.clone()))?),
        };
        let first = groups.len();
        let entry = groups.entry(key).or_insert_with(|| (Some(dim), Tally::default(), first));
        let basis = tally.basis;
        entry.1.add(&tally);
        if matches!(a.by, Some(EventBy::Venue)) {
            entry.1.strict = e.venue.as_ref().is_some_and(|v| meetings_only.contains(v));
        }
        entry.1.basis = if a.by.is_none() { basis } else { None };
    }
    // Rows in the order their first event came.
    let mut ordered: Vec<(usize, Dim, Tally)> =
        groups.into_values().filter_map(|(d, t, i)| d.map(|d| (i, d, t))).collect();
    ordered.sort_by_key(|(i, _, _)| *i);
    let rows: Vec<(Dim, Tally)> = ordered.into_iter().map(|(_, d, t)| (d, t)).collect();
    let axis = match a.by {
        None => Axis::Event,
        Some(EventBy::EventKind) => Axis::EventKind,
        Some(EventBy::Venue) => Axis::Venue,
        Some(EventBy::Weekday) => Axis::Weekday,
    };
    let has_unknown = unknown.events > 0;
    let commission_on = run.config.commission;
    let mut measures: Vec<(&str, Unit)> = vec![
        ("events", Unit::Events),
        ("registered", Unit::People),
        ("attended", Unit::People),
        ("prospects", Unit::People),
        ("policies", Unit::Policies),
    ];
    if commission_on {
        measures.extend([("cost", Unit::Dollars), ("expected_commission", Unit::Dollars)]);
    }
    let value = |measure: &str, t: &Tally| -> f64 {
        match measure {
            "events" => t.events as f64,
            "registered" => t.registered as f64,
            "attended" => t.attended as f64,
            "prospects" => t.prospects as f64,
            "policies" => t.policies as f64,
            "cost" => t.cost as f64 / 100.0,
            _ => t.commission as f64 / 100.0,
        }
    };
    // Each measure is one breakdown, so a hidden group can't come back from the total less the rest.
    let mut released: BTreeMap<&str, Released<f64>> = BTreeMap::new();
    let mut counts: BTreeMap<&str, Released<u64>> = BTreeMap::new();
    for (measure, unit) in &measures {
        let exact = |at: Vec<Dim>, t: &Tally| Exact {
            at,
            ..Exact::new(vec![], value(measure, t), t.people(measure))
        };
        let people_of: BTreeMap<String, u64> =
            rows.iter().map(|(d, t)| (agg::predicate(d), t.people(measure))).collect();
        let whole_people = whole.people(measure);
        let parent = |p: &[String]| match p {
            [] => whole_people,
            [one] => people_of.get(one).copied().unwrap_or(0),
            _ => 0,
        };
        let spec = Spec::new(measure, *unit).by(vec![axis]);
        if *unit == Unit::Dollars {
            let data = Data {
                cells: rows.iter().map(|(d, t)| exact(vec![d.clone()], t)).collect(),
                unknown: Some(exact(vec![], &unknown)),
                total: exact(vec![], &whole),
            };
            released.insert(measure, released!(run.release_with(&spec, &data, whole_people, parent)));
        } else {
            let whole_count = |at: Vec<Dim>, t: &Tally| Exact {
                at,
                ..Exact::new(vec![], value(measure, t) as u64, t.people(measure))
            };
            let data = Data {
                cells: rows.iter().map(|(d, t)| whole_count(vec![d.clone()], t)).collect(),
                unknown: Some(whole_count(vec![], &unknown)),
                total: whole_count(vec![], &whole),
            };
            counts.insert(measure, released!(run.release_with(&spec, &data, whole_people, parent)));
        }
    }
    // Cost for each policy is a rate on the policies' customers.
    let mut per_policy: Vec<Option<Num<f64>>> = vec![];
    if commission_on {
        for (key, t) in rows.iter().map(|(d, t)| (vec![d.clone()], t)).chain([(vec![], &whole)]) {
            if t.policies == 0 {
                per_policy.push(None);
                continue;
            }
            let value = (t.cost as f64 / t.policies as f64).round() / 100.0;
            let who = t.people("cost_per_policy");
            let data = Data { cells: vec![], unknown: None, total: Exact::rate(vec![], value, who, who) };
            let terms = key.iter().map(agg::predicate).collect();
            let spec = Spec::new("cost_per_policy", Unit::Dollars).terms(terms);
            let whole_people = whole.people("cost_per_policy");
            let num = released!(run.release_with(&spec, &data, who, |p| if p.is_empty() {
                whole_people
            } else {
                who
            }));
            per_policy.push(Some(num.total));
        }
    }
    let mut out = vec![];
    let row_count = rows.len();
    let take_count = |measure: &str, i: Option<usize>| -> Option<Num<u64>> {
        let r = counts.get(measure)?;
        Some(match i {
            Some(i) => r.cells.get(i)?.value,
            None => r.total,
        })
    };
    let take_money = |measure: &str, i: Option<usize>| -> Option<Num<f64>> {
        let r = released.get(measure)?;
        Some(match i {
            Some(i) => r.cells.get(i)?.value,
            None => r.total,
        })
    };
    let unknown_of = |measure: &str| counts.get(measure).and_then(|r| r.unknown);
    let mut keys: Vec<(EventKey, Option<usize>, Option<Basis>)> =
        rows.iter().enumerate().map(|(i, (d, t))| (EventKey::At(d.clone()), Some(i), t.basis)).collect();
    if has_unknown {
        keys.push((EventKey::Unknown, None, None));
    }
    keys.push((EventKey::All, None, None));
    for (key, i, basis) in keys {
        let is_unknown = key == EventKey::Unknown;
        let pick =
            |measure: &str| -> Option<Num<u64>> { if is_unknown { unknown_of(measure) } else { None } };
        let mut five = vec![];
        for measure in ["events", "registered", "attended", "prospects", "policies"] {
            let num = if is_unknown { pick(measure) } else { take_count(measure, i) };
            five.push(num.ok_or(crate::error::AppError::Storage)?);
        }
        let money = if commission_on {
            let money_at = |measure: &str| -> Option<Num<f64>> {
                if is_unknown {
                    released.get(measure).and_then(|r| r.unknown)
                } else {
                    take_money(measure, i)
                }
            };
            let per =
                if is_unknown { None } else { per_policy.get(i.unwrap_or(row_count)).cloned().flatten() };
            Some(EventMoney {
                cost: money_at("cost").ok_or(crate::error::AppError::Storage)?,
                expected_commission: money_at("expected_commission")
                    .ok_or(crate::error::AppError::Storage)?,
                cost_per_policy: per,
            })
        } else {
            None
        };
        let [events, registered, attended, prospects, policies]: [Num<u64>; 5] =
            five.try_into().map_err(|_| crate::error::AppError::Storage)?;
        out.push(EventRow { key, basis, events, registered, attended, prospects, policies, money });
    }
    let mut warnings = vec![];
    if commission_on {
        let primary: Vec<Policy> = chosen
            .iter()
            .flat_map(|e| e.links.iter().filter(|l| l.2).map(|l| book.policies[l.0].money.clone()))
            .collect();
        let total = money::commission(&primary, NaiveDate::MIN, day, day);
        let base = whole.owners.len() as u64;
        let owners_of = |ids: &[String]| -> u64 {
            book.policies
                .iter()
                .filter(|h| ids.contains(&h.money.id))
                .filter_map(|h| h.customer.as_deref())
                .collect::<BTreeSet<_>>()
                .len() as u64
        };
        warnings.push(agg::warn(
            |count| Warning::CommissionMissing { count },
            owners_of(&total.missing_ids),
            base,
        ));
        warnings.push(agg::warn(
            |count| Warning::CommissionUndated { count },
            owners_of(&total.undated_ids),
            base,
        ));
        warnings.push(agg::warn(
            |count| Warning::CommissionEstimated { count },
            owners_of(&total.estimated_ids),
            base,
        ));
    }
    let chart = run.finish()?;
    Ok(ctx.warned(Outcome::Ok, as_of, Some(Performance { rows: out, chart }), warnings))
}

fn performance_input() -> Value {
    s::object(
        &[
            ("from", s::month()),
            ("to", s::month()),
            ("event", s::handle("e")),
            ("by", s::one_of(&["event_kind", "venue", "weekday"])),
        ],
        &["from", "to"],
    )
}

fn performance_output() -> Value {
    let at = json!({ "oneOf": [
        s::record(&[("event", s::handle("e"))]),
        s::record(&[("event_kind", s::one_of(&["seminar", "workshop", "exhibition", "meeting", "other"]))]),
        s::record(&[("venue", s::handle("vn"))]),
        s::record(&[("weekday", s::one_of(&["mon", "tue", "wed", "thu", "fri", "sat", "sun"]))]),
    ] });
    let key = json!({ "oneOf": [{ "const": "all" }, { "const": "unknown" }, s::record(&[("at", at)])] });
    let money = s::record(&[
        ("cost", s::num()),
        ("expected_commission", s::num()),
        ("cost_per_policy", s::nullable(s::num())),
    ]);
    let row = s::object(
        &[
            ("key", key),
            ("basis", s::one_of(&["list", "override"])),
            ("events", s::num()),
            ("registered", s::num()),
            ("attended", s::num()),
            ("prospects", s::num()),
            ("policies", s::num()),
            ("money", money),
        ],
        &["key", "events", "registered", "attended", "prospects", "policies"],
    );
    s::envelope(s::record(&[("rows", s::array(row, 500)), ("chart", s::handle("ch"))]))
}

pub const EVENT_PERFORMANCE: Tool = Tool {
    name: "event_performance",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: performance_input,
    output: performance_output,
    run: event_performance,
};

// ---- book_areas ----

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StateArea {
    pub state: Usps,
    pub clients: Num<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CountyArea {
    pub county: Fips,
    pub clients: Num<u64>,
}

/// The states and counties with at least 11 in-force clients. In the restricted config, states only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Areas {
    pub states: Vec<StateArea>,
    pub counties: Vec<CountyArea>,
}

wire_types!(StateArea, CountyArea, Areas);

/// What `book_areas` releases, or why it can't.
pub(in crate::ai) enum AreasOf {
    Released(Period, Areas),
    Stale(Period),
    Refused(Rejected),
}

/// The released states and counties. `market_news` matches `my_areas` against these on the device.
pub(in crate::ai) fn areas_of(ctx: &Ctx) -> Result<AreasOf> {
    let Some((mut run, book)) = Run::start(ctx, "book_areas")? else {
        return Ok(AreasOf::Stale(last_month(ctx.today)));
    };
    let day = run.cut();
    let as_of = run.month();
    let clients: BTreeSet<&str> = book
        .policies
        .iter()
        .filter(|h| h.money.in_force(day) == Some(true))
        .filter_map(|h| h.customer.as_deref())
        .collect();
    let pop = Pop {
        items: book
            .people
            .iter()
            .filter(|p| clients.contains(p.id.as_str()))
            .map(|p| Item::new(Some(&p.id), p.dims(day), 1.0))
            .collect(),
    };
    let passes = |cell: &Cut<u64>| cell.value.value.value().is_some_and(|n| *n >= agg::K);
    let spec = Spec::new("clients:in_force", Unit::People).by(vec![Axis::State]);
    let by_state = match run.release(&spec, &pop, &[], count) {
        Ok(made) => made?,
        Err(rejected) => return Ok(AreasOf::Refused(rejected)),
    };
    let states = by_state
        .cells
        .into_iter()
        .filter(passes)
        .filter_map(|c| match c.at.first() {
            Some(Dim::State(state)) => Some(StateArea { state: *state, clients: c.value }),
            _ => None,
        })
        .collect();
    let mut counties = vec![];
    if !run.config.restricted {
        let spec = Spec::new("clients:in_force", Unit::People).by(vec![Axis::County]);
        let by_county = match run.release(&spec, &pop, &[], count) {
            Ok(made) => made?,
            Err(rejected) => return Ok(AreasOf::Refused(rejected)),
        };
        counties = by_county
            .cells
            .into_iter()
            .filter(passes)
            .filter_map(|c| match c.at.first() {
                Some(Dim::County(county)) => Some(CountyArea { county: *county, clients: c.value }),
                _ => None,
            })
            .collect();
    }
    let _ = run.finish()?;
    Ok(AreasOf::Released(as_of, Areas { states, counties }))
}

fn book_areas(ctx: &Ctx, input: Value) -> Result<Sent> {
    if args::<NoArgs>(input).is_none() {
        return refuse(Code::InvalidInput);
    }
    match areas_of(ctx)? {
        AreasOf::Released(as_of, areas) => Ok(ctx.envelope(Outcome::Ok, as_of, Some(areas))),
        AreasOf::Stale(as_of) => stale::<Areas>(ctx, as_of),
        AreasOf::Refused(rejected) => refused(rejected),
    }
}

fn areas_output() -> Value {
    let state = s::record(&[("state", s::usps()), ("clients", s::num())]);
    let county = s::record(&[("county", s::fips()), ("clients", s::num())]);
    s::envelope(s::record(&[("states", s::array(state, 60)), ("counties", s::array(county, 3300))]))
}

pub const BOOK_AREAS: Tool = Tool {
    name: "book_areas",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: || s::object(&[], &[]),
    output: areas_output,
    run: book_areas,
};

// ---- enrollment_sales ----

/// The enrollment period a call asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonName {
    Aep,
    Oep,
}

/// Where one policy falls in a period's years.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    In(i32),
    /// It may belong to the year, but a date the rule needs is missing.
    LeftOut(i32, &'static str),
    Out,
}

impl SeasonName {
    /// The first and last day of sales in `year`: AEP October 15 to December 7, OEP January 1 to March 31.
    pub(crate) fn window(self, year: i32) -> Option<(NaiveDate, NaiveDate)> {
        let day = |month, day| NaiveDate::from_ymd_opt(year, month, day);
        match self {
            SeasonName::Aep => Some((day(10, 15)?, day(12, 7)?)),
            SeasonName::Oep => Some((day(1, 1)?, day(3, 31)?)),
        }
    }

    fn holds(self, sale: NaiveDate) -> bool {
        self.window(sale.year()).is_some_and(|(from, to)| from <= sale && sale <= to)
    }

    /// The Reports page's rule (`records/reports/enrollment.rs`, whose tests check that the two agree). AEP:
    /// sold in the window and effective January 1 of the next year. OEP: sold in the window. A policy with no
    /// sale date whose start fits the period is left out, so the user can add the date.
    pub(crate) fn place(self, sale: Option<NaiveDate>, start: Option<NaiveDate>) -> Place {
        let first = |d: NaiveDate| d.day() == 1;
        match (self, sale, start) {
            (SeasonName::Aep, Some(sale), start) if self.holds(sale) => match start {
                None => Place::LeftOut(sale.year(), "no_effective_date"),
                Some(start) if first(start) && start.month() == 1 && start.year() == sale.year() + 1 => {
                    Place::In(sale.year())
                }
                Some(_) => Place::Out,
            },
            (SeasonName::Oep, Some(sale), _) if self.holds(sale) => Place::In(sale.year()),
            (SeasonName::Aep, None, Some(start)) if first(start) && start.month() == 1 => {
                Place::LeftOut(start.year() - 1, "no_sale_date")
            }
            (SeasonName::Oep, None, Some(start)) if first(start) && (2..=4).contains(&start.month()) => {
                Place::LeftOut(start.year(), "no_sale_date")
            }
            _ => Place::Out,
        }
    }

    /// The sold count's measure, such as `aep_sold`.
    fn measure(self) -> &'static str {
        match self {
            SeasonName::Aep => "aep_sold",
            SeasonName::Oep => "oep_sold",
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum SalesBy {
    Carrier,
    PlanCategory,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SalesArgs {
    season: SeasonName,
    year: Option<u16>,
    by: Option<SalesBy>,
}

/// The policies a period's rule would count but can't, by reason.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LeftOut {
    /// No sale date, with a start that fits the period.
    pub no_sale_date: Num<u64>,
    /// AEP only: sold in the window with no effective date.
    pub no_effective_date: Num<u64>,
    /// A sale date after the copy's day.
    pub sold_later: Num<u64>,
}

/// The money of the policies sold. Absent while the commission switch is off.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SalesMoney {
    pub sold_commission: Amount,
    /// The commission of those still pending.
    pub pending_commission: Amount,
    /// The residual of their first month.
    pub first_residual: Amount,
}

/// One enrollment period's sales on the copy.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sales {
    pub season: SeasonName,
    pub year: Year,
    /// The window was still open on the copy's day, so the counts run to that day.
    pub open: bool,
    /// The policies sold, by where each stands on the copy's day. Its total is the sold count.
    pub sold: Table<u64>,
    pub left_out: LeftOut,
    /// The same period a year earlier, sold up to the same day. Absent when nothing was sold then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prior: Option<Num<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Table<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money: Option<SalesMoney>,
}

wire_types!(Sales, LeftOut, SalesMoney);

/// One year of a period on the copy: the policies sold by `day` with their sale days, and those left out
/// by reason, placed by `SeasonName::place`.
#[derive(Default)]
struct Placed<'b> {
    sold: Vec<(&'b Held, NaiveDate)>,
    left_out: BTreeMap<&'static str, Vec<&'b Held>>,
}

impl<'b> Placed<'b> {
    fn of(book: &'b Book, rule: SeasonName, year: i32, day: NaiveDate) -> Self {
        let mut out = Placed::default();
        for h in &book.policies {
            match rule.place(h.sale, h.money.effective) {
                Place::In(y) if y == year => match h.sale {
                    Some(sale) if sale <= day => out.sold.push((h, sale)),
                    _ => out.left_out.entry("sold_later").or_default().push(h),
                },
                Place::LeftOut(y, reason) if y == year => out.left_out.entry(reason).or_default().push(h),
                _ => {}
            }
        }
        out
    }

    /// The policies sold up to and including `to`.
    fn sold_by(&self, to: NaiveDate) -> Vec<&'b Held> {
        self.sold.iter().filter(|(_, sale)| *sale <= to).map(|(h, _)| *h).collect()
    }
}

/// Where a sold policy stands on `day`, as the Reports page places it. An active policy with no effective
/// date stands nowhere.
fn standing_on(p: &Policy, day: NaiveDate) -> Option<Standing> {
    match (p.state(day), p.in_force(day)) {
        ("pending", _) => Some(Standing::Pending),
        ("scheduled", _) => Some(Standing::Scheduled),
        (_, Some(true)) => Some(Standing::InForce),
        ("cancelled", _) => Some(Standing::Cancelled),
        ("active", None) => None,
        _ => Some(Standing::Ended),
    }
}

/// Sold policies as items, each with where it stands today.
fn sold_pop(book: &Book, held: &[&Held], day: NaiveDate) -> Pop {
    let items = held
        .iter()
        .map(|h| {
            let mut item = policy_item(book, h, day, 1.0);
            item.dims.extend(standing_on(&h.money, day).map(Dim::Standing));
            item
        })
        .collect();
    Pop { items }
}

const STANDINGS: [Standing; 5] =
    [Standing::Pending, Standing::Scheduled, Standing::InForce, Standing::Cancelled, Standing::Ended];

/// A money figure of the sold policies: its measure's suffix, its formula and whether undated policies count.
type SalesFormula = (&'static str, fn(&[Policy]) -> money::Total, bool);

const SALES_MONEY: [SalesFormula; 3] = [
    ("sold_commission", money::sold_commission, false),
    ("pending_commission", money::pipeline, true),
    ("first_residual", money::first_residual, false),
];

/// Releases one money figure of the sold policies, with the policies it estimated and left out.
fn sales_amount(
    run: &mut Run,
    book: &Book,
    held: &[&Held],
    measure: &str,
    (formula, undated_counts): (fn(&[Policy]) -> money::Total, bool),
) -> std::result::Result<Result<Amount>, Rejected> {
    let day = run.cut();
    let [counted, estimated, left] = money_pops_of(book, held, &formula, day, undated_counts);
    let value = run.total(&Spec::new(measure, Unit::Dollars), &counted, sum)?;
    let estimated = run.total(&Spec::new(measure, Unit::Policies).part("estimated"), &estimated, count)?;
    let left_out = run.total(&Spec::new(measure, Unit::Policies).part("left_out"), &left, count)?;
    Ok((|| Ok(Amount { value: value?, estimated: estimated?, left_out: left_out?, prior: None }))())
}

/// The spec `figure_set` reads back: the period, its year and the last sale day counted.
fn sales_spec(season: SeasonName, year: i32, to: NaiveDate) -> Value {
    json!({ "season": season, "year": year, "to": to.to_string() })
}

fn enrollment_sales(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<SalesArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some((mut run, book)) = Run::start(ctx, "enrollment_sales")? else {
        return stale::<Sales>(ctx, last_month(ctx.today));
    };
    let day = run.cut();
    let rule = a.season;
    let opened = |y: i32| rule.window(y).is_some_and(|(from, _)| from <= day);
    // By default the latest window that has opened.
    let year = match a.year {
        Some(y) => i32::from(y),
        None if opened(day.year()) => day.year(),
        None => day.year() - 1,
    };
    let shown = u16::try_from(year).ok().and_then(Year::new);
    let window = rule.window(year);
    let (Some(shown), Some((_, last))) = (shown, window) else { return refuse(Code::PeriodOutOfRange) };
    // A window still to come has no sales, and one more than three years back is out of reach.
    if !opened(year) || agg::check_period(Period::PlanYear(shown), day).is_err() {
        return refuse(Code::PeriodOutOfRange);
    }
    let end = last.min(day);
    let measure = a.season.measure();
    let word = match a.season {
        SeasonName::Aep => "AEP",
        SeasonName::Oep => "OEP",
    };
    run.span = Some(format!("{word} {year}"));
    run.sales = Some(sales_spec(a.season, year, end));

    let now = Placed::of(&book, rule, year, day);
    let held = now.sold_by(end);
    let pop = sold_pop(&book, &held, day);
    let spec = Spec::new(measure, Unit::Policies).by(vec![Axis::Standing]);
    let sold = released!(run.release(&spec, &pop, &[STANDINGS.map(Dim::Standing).to_vec()], count));
    let by = match a.by {
        None => None,
        Some(by) => {
            let axis = match by {
                SalesBy::Carrier => Axis::Carrier,
                SalesBy::PlanCategory => Axis::PlanCategory,
            };
            let spec = Spec::new(measure, Unit::Policies).by(vec![axis]);
            Some(released!(run.release(&spec, &pop, &[enumerated(axis)], count)))
        }
    };
    let left = |run: &mut Run, reason: &str| {
        let items = now.left_out.get(reason).into_iter().flatten().map(|h| policy_item(&book, h, day, 1.0));
        let pop = Pop { items: items.collect() };
        run.total(&Spec::new(measure, Unit::Policies).part(reason), &pop, count)
    };
    let no_sale_date = released!(left(&mut run, "no_sale_date"));
    let no_effective_date = released!(left(&mut run, "no_effective_date"));
    let sold_later = released!(left(&mut run, "sold_later"));
    let left_out = LeftOut { no_sale_date, no_effective_date, sold_later };

    let money = if run.config.commission {
        let mut amounts = vec![];
        for (suffix, formula, undated_counts) in SALES_MONEY {
            let name = format!("{measure}:{suffix}");
            amounts.push(released!(sales_amount(&mut run, &book, &held, &name, (formula, undated_counts))));
        }
        let [sold_commission, pending_commission, first_residual]: [Amount; 3] =
            amounts.try_into().map_err(|_| crate::error::AppError::Storage)?;
        Some(SalesMoney { sold_commission, pending_commission, first_residual })
    } else {
        None
    };

    // The year before, to the same day, when anything was sold in its window.
    let before = Placed::of(&book, rule, year - 1, day);
    let back = end.checked_sub_months(Months::new(12));
    let prior = match back {
        Some(back) if !before.sold.is_empty() => {
            run.span = Some(format!("{word} {} through {}", year - 1, back.format("%B %-d")));
            run.sales = Some(sales_spec(a.season, year - 1, back));
            let then = sold_pop(&book, &before.sold_by(back), day);
            Some(released!(run.total(&Spec::new(measure, Unit::Policies), &then, count)))
        }
        _ => None,
    };

    let chart = run.finish()?;
    let data = Sales {
        season: a.season,
        year: shown,
        open: day <= last,
        sold: sold.table(chart),
        left_out,
        prior,
        by: by.map(|r| r.table(chart)),
        money,
    };
    Ok(ctx.envelope(Outcome::Ok, run_month(day), Some(data)))
}

/// The month of the copy's day, as a result's `as_of`.
fn run_month(day: NaiveDate) -> Period {
    agg::month_of(day).map_or(Period::Ytd, Period::Month)
}

/// The records of an `enrollment_sales` figure, made again on the copy. `None` for a part it has no records
/// for.
fn sales_records(book: &Book, day: NaiveDate, spec: &Value, part: &str) -> Option<(Prefix, Amounts)> {
    let sales = &spec["sales"];
    let season: SeasonName = serde_json::from_value(sales["season"].clone()).ok()?;
    let year = i32::try_from(sales["year"].as_i64()?).ok()?;
    let to = sales["to"].as_str().and_then(parse_date)?;
    let money_part = matches!(part, "undated" | "unknown_start" | "missing" | "estimated");
    let placed = Placed::of(book, season, year, day);
    let spec_part = spec["part"].as_str().unwrap_or("value");
    let held = match spec_part {
        // A money figure's estimated and left-out counts are of the same sold policies as its value.
        "value" | "estimated" | "left_out" => placed.sold_by(to),
        reason @ ("no_sale_date" | "no_effective_date" | "sold_later") => {
            placed.left_out.get(reason).cloned().unwrap_or_default()
        }
        _ => return None,
    };
    let measure = spec["measure"].as_str()?;
    let pop = match (measure.strip_prefix(season.measure()), spec_part) {
        // The sold count estimates nothing and leaves nothing out of a sum.
        (Some(""), _) if money_part => return Some((Prefix::Policy, vec![])),
        (Some(""), "value" | "no_sale_date" | "no_effective_date" | "sold_later") => {
            sold_pop(book, &held, day)
        }
        (Some(suffix), _) if !suffix.is_empty() => {
            let (_, formula, undated_counts) =
                SALES_MONEY.into_iter().find(|(name, ..)| suffix.strip_prefix(':') == Some(*name))?;
            if money_part {
                // The policies the money figure's warnings counted, as `figure_records` gives for commission.
                let all: Vec<Policy> = held.iter().map(|h| h.money.clone()).collect();
                let total = formula(&all);
                let picked = match part {
                    "undated" | "unknown_start" => total.undated_ids,
                    "missing" => total.missing_ids,
                    _ => total.estimated_ids,
                };
                return Some((Prefix::Policy, picked.into_iter().map(|id| (id, 0.0)).collect()));
            }
            let [counted, estimated, left] = money_pops_of(book, &held, &formula, day, undated_counts);
            match spec_part {
                "value" => counted,
                "estimated" => estimated,
                "left_out" => left,
                _ => return None,
            }
        }
        _ => return None,
    };
    let strings = |key: &str| -> Vec<String> {
        spec[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    };
    let mut predicates = strings("predicates");
    if part != "base" {
        predicates.extend(strings("at"));
    }
    let items = pop.of(&predicates);
    Some((Prefix::Policy, items.iter().filter_map(|i| Some((i.record.clone()?, i.value))).collect()))
}

fn sales_input() -> Value {
    s::object(
        &[
            ("season", s::one_of(&["aep", "oep"])),
            ("year", s::year()),
            ("by", s::one_of(&["carrier", "plan_category"])),
        ],
        &["season"],
    )
}

fn sales_output() -> Value {
    let standing =
        s::record(&[("standing", s::one_of(&["pending", "scheduled", "in_force", "cancelled", "ended"]))]);
    let cut = s::record(&[("at", s::array(standing, 1)), ("value", s::num())]);
    let sold = s::record(&[
        ("cells", s::array(cut, 5)),
        ("total", s::num()),
        ("unknown", s::nullable(s::num())),
        ("chart", s::handle("ch")),
    ]);
    let left_out =
        s::record(&[("no_sale_date", s::num()), ("no_effective_date", s::num()), ("sold_later", s::num())]);
    let amount = s::object(
        &[("value", s::num()), ("estimated", s::num()), ("left_out", s::num())],
        &["value", "estimated", "left_out"],
    );
    let money = s::record(&[
        ("sold_commission", amount.clone()),
        ("pending_commission", amount.clone()),
        ("first_residual", amount),
    ]);
    s::envelope(s::object(
        &[
            ("season", s::one_of(&["aep", "oep"])),
            ("year", s::year()),
            ("open", json!({ "type": "boolean" })),
            ("sold", sold),
            ("left_out", left_out),
            ("prior", s::num()),
            ("by", table_schema()),
            ("money", money),
        ],
        &["season", "year", "open", "sold", "left_out"],
    ))
}

pub const ENROLLMENT_SALES: Tool = Tool {
    name: "enrollment_sales",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["enrollment_calendar"],
    input: sales_input,
    output: sales_output,
    run: enrollment_sales,
};

#[cfg(test)]
pub(in crate::ai) mod tests;
