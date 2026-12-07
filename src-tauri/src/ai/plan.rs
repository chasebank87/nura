//! Nura's sales plan (spec §7.5): a week of follow-up work from fixed playbooks, which the user approves in
//! a review sheet. Nura never creates a task on its own.
//!
//! - The playbooks select people through the book's projections, the same rows `find` reads, and build
//!   each task from a local template: title, channel, purpose, priority and the latest day it may be due.
//!   Every person goes through `contact_gate` and `oep_guard` when the plan is built and again on approval.
//! - `plan_tasks` gives the model a fixed weekly summary: per playbook, how many tasks and how many people
//!   left out, as released cells, from the conversation's pinned Monday copy with the default horizon and
//!   cap. Its `focus`, `horizon` and `daily_cap` change only the review sheet, kept in the `pr_` spec, so a
//!   second call with other arguments returns the same counts.
//! - The review sheet and the Today card read live data on the device, with real names. They work with
//!   the assistant off.
//! - `apply` writes the checked rows in one `Batch` labelled "Nura's plan". Each task's id is a UUID v5 of
//!   the ISO week, the playbook and the person, so two devices that approve the same week offline write the
//!   same rows.
//! - `ai_plan` keeps one state per ISO week, with no person ids.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate};
use rusqlite::{Connection, types::Value as Sql};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    agg::{self, Ask, Axis, Data, Exact, Ledger, Link, Snapshot, Unit, When},
    compliance::{
        self, Basis, Contact, Coverage, Gate, Hold, Intent, Line as CoverageLine, Oep, OepWhy, contact_gate,
        oep_guard,
    },
    handles::Target,
    insights::week_of,
    lint,
    outbound::Sent,
    project::{
        self, ACTIVITIES, ATTENDEES, CMS_DATASETS, CONTACTS, CUSTOMERS, EVENTS, INTERESTS, PLAN_PEOPLE,
        PLAN_TYPES, POLICIES, PROOFS, Projection, TASKS,
    },
    tools::{Code, Ctx, Mcp, Tool, args, book, refuse, schema as s},
    wire::{Cat, Cell, Dim, Handle, Outcome, Period, Playbook, Prefix, YearMonth, wire_types},
};
use crate::{
    app::{App, read, write},
    error::{AppError, Result},
    records::{Batch, assistant, consent::Channel, settings, tasks},
    row,
};

// MARK: settings

/// The synced switch for the whole plan. On unless set to `0`.
pub const SWITCH: &str = "ai.plan";
/// The synced daily cap, 1 to 30.
pub const DAILY_CAP: &str = "ai.plan_daily_cap";
/// The synced working days, as a JSON list of ISO weekday numbers (Monday is 1).
pub const DAYS: &str = "ai.plan_days";
/// One synced switch per playbook, such as `ai.playbook.welcome`. On unless set to `0`.
pub const PLAYBOOK: &str = "ai.playbook.";
pub const DEFAULT_CAP: u32 = 8;
const DEFAULT_DAYS: [u32; 5] = [1, 2, 3, 4, 5];
/// `data_cleanup` takes at most this many tasks a day.
const CLEANUP_PER_DAY: u32 = 3;

/// The plan's settings, as every device reads them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub on: bool,
    pub daily_cap: u32,
    /// ISO weekday numbers, Monday 1 to Sunday 7.
    pub days: Vec<u32>,
    /// The playbooks turned off.
    pub off: Vec<Playbook>,
}

impl Settings {
    pub fn read(db: &Connection) -> Result<Self> {
        let cap = settings::get(db, DAILY_CAP)?
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|n| (1..=30).contains(n))
            .unwrap_or(DEFAULT_CAP);
        let days: Vec<u32> = settings::get(db, DAYS)?
            .and_then(|v| serde_json::from_str::<Vec<u32>>(&v).ok())
            .map(|d| {
                d.into_iter().filter(|n| (1..=7).contains(n)).collect::<BTreeSet<_>>().into_iter().collect()
            })
            .filter(|d: &Vec<u32>| !d.is_empty())
            .unwrap_or_else(|| DEFAULT_DAYS.to_vec());
        let mut off = vec![];
        for p in Playbook::ALL {
            if settings::get(db, &format!("{PLAYBOOK}{}", p.name()))?.as_deref() == Some("0") {
                off.push(p);
            }
        }
        Ok(Settings { on: settings::get(db, SWITCH)?.as_deref() != Some("0"), daily_cap: cap, days, off })
    }

    pub fn write(&self, db: &Connection) -> Result<()> {
        if !(1..=30).contains(&self.daily_cap)
            || self.days.is_empty()
            || self.days.iter().any(|d| !(1..=7).contains(d))
        {
            return crate::error::invalid("plan", crate::error::Reason::NotAllowed);
        }
        settings::set(db, SWITCH, if self.on { "1" } else { "0" })?;
        settings::set(db, DAILY_CAP, &self.daily_cap.to_string())?;
        let days: BTreeSet<u32> = self.days.iter().copied().collect();
        settings::set(db, DAYS, &serde_json::to_string(&days).map_err(|_| AppError::Storage)?)?;
        for p in Playbook::ALL {
            settings::set(
                db,
                &format!("{PLAYBOOK}{}", p.name()),
                if self.off.contains(&p) { "0" } else { "1" },
            )?;
        }
        Ok(())
    }
}

// MARK: the review sheet's spec

/// How far ahead the plan looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Horizon {
    /// Through the Sunday of the week of the first working day from today.
    #[default]
    #[serde(rename = "this_week")]
    ThisWeek,
    #[serde(rename = "next_7_days")]
    Next7Days,
    #[serde(rename = "next_14_days")]
    Next14Days,
}

/// What the review sheet shows: the horizon, the playbooks in focus (all when empty) and the daily cap. A
/// `pr_` handle keeps the model's; the Today card uses the defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(default)]
    pub horizon: Horizon,
    #[serde(default)]
    pub focus: Vec<Playbook>,
    #[serde(default)]
    pub daily_cap: Option<u32>,
}

// MARK: playbooks

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    High,
    Medium,
    Low,
}

impl Priority {
    fn name(self) -> &'static str {
        match self {
            Priority::High => "high",
            Priority::Medium => "medium",
            Priority::Low => "low",
        }
    }
}

/// How a playbook contacts people: the intent `contact_gate` gets (spec §11.1), the channels it tries in
/// order, and the intent `oep_guard` gets.
struct Rules {
    gate: Option<Intent>,
    channels: &'static [Channel],
    oep: Option<Intent>,
}

const BEST: &[Channel] = &[Channel::Call, Channel::Text, Channel::Email, Channel::Mail];
const PLAN_BUSINESS: &[Channel] = &[Channel::Call, Channel::Text];

fn rules(p: Playbook) -> Rules {
    use Playbook::*;
    let follow = Some(Intent::FollowUp);
    let service = Some(Intent::Service);
    match p {
        NewLeadFollowUp => {
            Rules { gate: follow, channels: &[Channel::Call, Channel::Text, Channel::Email], oep: follow }
        }
        Turning65 | StalledProspect | RenewalReview => Rules { gate: follow, channels: BEST, oep: follow },
        NewLeadPermission => Rules {
            gate: Some(Intent::PermissionCard),
            channels: &[Channel::Mail],
            oep: Some(Intent::PermissionCard),
        },
        EventFollowUp => Rules {
            gate: Some(Intent::EventAttendeeFollowUp),
            channels: &[Channel::Call],
            oep: Some(Intent::EventAttendeeFollowUp),
        },
        LapseFollowUp => Rules {
            gate: Some(Intent::DisenrollmentSurvey),
            channels: BEST,
            oep: Some(Intent::DisenrollmentSurvey),
        },
        SoaBeforeAppointment => Rules { gate: service, channels: &[], oep: service },
        Welcome | NewClient30Days => Rules { gate: service, channels: PLAN_BUSINESS, oep: service },
        // A service playbook that re-contacts clients with no service reason: `oep_guard` checks it as
        // follow-up from January to March (spec §11.1(4)).
        RetentionCheckIn => Rules { gate: service, channels: PLAN_BUSINESS, oep: follow },
        // A card by mail asks nothing of the client, so it needs only what plan business needs: not
        // do-not-contact, denied or refused (spec §7.5). The gate runs as service with no channel.
        BirthdayCard => Rules { gate: service, channels: &[], oep: service },
        // These contact the carrier or no one, so the gate isn't called.
        PendingApplication | DataCleanup => Rules { gate: None, channels: &[], oep: None },
    }
}

fn priority(p: Playbook) -> Priority {
    use Playbook::*;
    match p {
        NewLeadFollowUp | SoaBeforeAppointment | Turning65 | EventFollowUp | RenewalReview => Priority::High,
        NewLeadPermission | StalledProspect | PendingApplication | Welcome | LapseFollowUp => {
            Priority::Medium
        }
        NewClient30Days | RetentionCheckIn | BirthdayCard | DataCleanup => Priority::Low,
    }
}

fn purpose(p: Playbook) -> &'static str {
    use Playbook::*;
    match p {
        NewLeadFollowUp | Turning65 | StalledProspect | EventFollowUp | RenewalReview | LapseFollowUp => {
            "follow_up"
        }
        NewLeadPermission => "outreach",
        _ => "service",
    }
}

/// The title template. `{name}`, `{event}` and `{attendee}` are filled on the device from the records.
fn template(p: Playbook) -> &'static str {
    use Playbook::*;
    match p {
        NewLeadFollowUp => "Follow up with {name} about their Medicare questions",
        NewLeadPermission => "Mail {name} a permission-to-contact card",
        SoaBeforeAppointment => "Get {name}'s Scope of Appointment before {date}",
        Turning65 => "Talk with {name} about turning 65 ({month})",
        StalledProspect => "Check in with {name}",
        EventFollowUp => "Follow up with {name} from {event}",
        PendingApplication => "Check {name}'s application status with {carrier}",
        Welcome => "Welcome call: confirm {name}'s ID card arrived",
        NewClient30Days => "30-day check-in with {name}",
        RenewalReview => "Review {plan_year} changes with {name}",
        RetentionCheckIn => "Annual check-in with {name}",
        LapseFollowUp => "Ask {name} why the policy ended",
        BirthdayCard => "Send {name} a birthday card",
        DataCleanup => "Fix {name}'s record: {issue}",
    }
}

/// The title of an unlinked attendee's task.
const ADD_ATTENDEE: &str = "Add {attendee} to Nura";

/// The playbooks whose call tasks get the fixed call notes.
const SALES: &[Playbook] = &[
    Playbook::NewLeadFollowUp,
    Playbook::Turning65,
    Playbook::StalledProspect,
    Playbook::EventFollowUp,
    Playbook::RenewalReview,
];

/// The notes on a sales call task, by contract year (42 CFR 422.2274(g)(2)(ii), 422.2267(e)(41),
/// 422.2264(c)(3)). The model never writes or reads them.
pub const CALL_NOTES: &[(u16, &str)] = &[(
    2027,
    "Record this call and keep the recording 6 years (the first 3 as audio). Tell them the call is recorded. \
     Read the TPMO disclaimer before discussing benefits. Confirm a Scope of Appointment covers every product \
     you discuss.",
)];

/// The call notes for a day's contract year: the newest version not after it, or the oldest.
pub fn call_notes(today: NaiveDate) -> &'static str {
    let year = lint::contract_year(today);
    CALL_NOTES.iter().rev().find(|(y, _)| i32::from(*y) <= year).unwrap_or(&CALL_NOTES[0]).1
}

/// The line a recorded `beneficiary_requested` basis adds to the task's notes.
pub const ASKED_NOTE: &str = "Basis: the beneficiary asked to be contacted.";

/// The annual opt-out notice reminder (42 CFR 422.2264(b), spec §11.3).
pub const OPT_OUT_REMINDER: &str = "Plan-business contacts (calls and texts to current clients about their plans) \
                                    need a written notice at least once a year of the client's right to opt out \
                                    of them (422.2264(b)). Check whether the carrier sends it; if not, send it \
                                    yourself.";

/// The playbooks whose call or text tasks bring the opt-out reminder.
const PLAN_BUSINESS_PLAYBOOKS: &[Playbook] =
    &[Playbook::RetentionCheckIn, Playbook::Welcome, Playbook::NewClient30Days];

// MARK: the book, as the playbooks read it

struct Person {
    status: String,
    birth: Option<NaiveDate>,
    county: bool,
    review: bool,
    interests: Vec<Cat>,
    contact: Option<Contact>,
    added: Option<NaiveDate>,
    address: bool,
}

struct Policy {
    id: String,
    customer: String,
    cat: Cat,
    carrier: String,
    status: String,
    sale: Option<NaiveDate>,
    effective: Option<NaiveDate>,
    end: Option<NaiveDate>,
    in_force_year: Option<u16>,
    cms_id: Option<String>,
}

struct Event {
    kind: String,
    status: String,
    date: Option<NaiveDate>,
}

struct Attendee {
    id: String,
    event: String,
    customer: Option<String>,
    attended: Option<i64>,
}

struct Task {
    customer: Option<String>,
    due: Option<NaiveDate>,
    purpose: String,
    open: bool,
    source_kind: Option<String>,
    source_ref: Option<String>,
    id: String,
}

struct Proof {
    date: Option<NaiveDate>,
    cats: Vec<Cat>,
    document: bool,
}

/// The book as the playbooks read it: people, policies, events and tasks from a copy of the projections,
/// with each person's contact rules read live.
pub struct World {
    people: BTreeMap<String, Person>,
    policies: Vec<Policy>,
    events: BTreeMap<String, Event>,
    attendees: Vec<Attendee>,
    tasks: Vec<Task>,
    /// Each customer's newest activity day.
    contacted: BTreeMap<String, NaiveDate>,
    proofs: BTreeMap<String, Vec<Proof>>,
    /// Policies whose CMS plan isn't in next year's data (`renewal_exposure`).
    leaves: BTreeSet<String>,
}

fn cell<'r>(row: &'r [Value], read: &Projection, column: &str) -> &'r Value {
    read.at(column).and_then(|i| row.get(i)).unwrap_or(&Value::Null)
}

fn text(row: &[Value], read: &Projection, column: &str) -> Option<String> {
    cell(row, read, column).as_str().map(str::to_owned).filter(|t| !t.trim().is_empty())
}

fn day_of(row: &[Value], read: &Projection, column: &str) -> Option<NaiveDate> {
    text(row, read, column).as_deref().and_then(crate::records::parse_date)
}

fn sql_text(row: &[Sql], read: &Projection, column: &str) -> Option<String> {
    match read.at(column).and_then(|i| row.get(i)) {
        Some(Sql::Text(t)) if !t.trim().is_empty() => Some(t.clone()),
        _ => None,
    }
}

/// The local day of a record's creation time, in seconds.
fn local_day(seconds: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp(seconds, 0).map(|d| d.with_timezone(&Local).date_naive())
}

impl World {
    /// The book from a copy, with contact rules, creation days and addresses read live.
    pub fn read(db: &Connection, copy: &Snapshot, today: NaiveDate) -> Result<Self> {
        let type_cats: BTreeMap<String, Cat> = copy
            .rows(&PLAN_TYPES)
            .iter()
            .filter_map(|r| {
                Some((text(r, &PLAN_TYPES, "id")?, book::category(&text(r, &PLAN_TYPES, "name")?, None)))
            })
            .collect();
        let mut interests: BTreeMap<String, Vec<Cat>> = BTreeMap::new();
        for r in copy.rows(&INTERESTS) {
            let (Some(who), Some(kind)) =
                (text(r, &INTERESTS, "customer_id"), text(r, &INTERESTS, "plan_type_id"))
            else {
                continue;
            };
            let cat = type_cats.get(&kind).copied().unwrap_or(Cat::Other);
            let list = interests.entry(who).or_default();
            if !list.contains(&cat) {
                list.push(cat);
            }
        }
        let mut contacts: BTreeMap<String, Contact> = BTreeMap::new();
        for r in CONTACTS.read(db)? {
            if let Some(id) = sql_text(&r, &CONTACTS, "id") {
                contacts.insert(id, Contact::of_row(&r));
            }
        }
        let mut extra: BTreeMap<String, (Option<NaiveDate>, bool)> = BTreeMap::new();
        for r in PLAN_PEOPLE.read(db)? {
            let Some(id) = sql_text(&r, &PLAN_PEOPLE, "id") else { continue };
            let added = match PLAN_PEOPLE.at("created_at").and_then(|i| r.get(i)) {
                Some(Sql::Integer(n)) => local_day(*n),
                _ => None,
            };
            extra.insert(id, (added, sql_text(&r, &PLAN_PEOPLE, "address").is_some()));
        }
        let mut people = BTreeMap::new();
        for r in copy.rows(&CUSTOMERS) {
            let Some(id) = text(r, &CUSTOMERS, "id") else { continue };
            let marks: Vec<String> =
                text(r, &CUSTOMERS, "review").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            let (added, address) = extra.get(&id).copied().unwrap_or((None, false));
            people.insert(
                id.clone(),
                Person {
                    status: text(r, &CUSTOMERS, "status").unwrap_or_default(),
                    birth: day_of(r, &CUSTOMERS, "birth_date"),
                    county: text(r, &CUSTOMERS, "county_fips").is_some(),
                    review: !marks.is_empty(),
                    interests: interests.remove(&id).unwrap_or_default(),
                    contact: contacts.remove(&id),
                    added,
                    address,
                },
            );
        }
        let mut policies: Vec<Policy> = copy
            .rows(&POLICIES)
            .iter()
            .filter_map(|r| {
                let year = cell(r, &POLICIES, "plan_year").as_i64().and_then(|y| u16::try_from(y).ok());
                Some(Policy {
                    id: text(r, &POLICIES, "id")?,
                    customer: text(r, &POLICIES, "customer_id")?,
                    cat: book::category(&text(r, &POLICIES, "plan_type").unwrap_or_default(), None),
                    carrier: text(r, &POLICIES, "carrier").unwrap_or_default().trim().to_owned(),
                    status: text(r, &POLICIES, "status").unwrap_or_default(),
                    sale: day_of(r, &POLICIES, "sale_date"),
                    effective: day_of(r, &POLICIES, "effective_date"),
                    end: day_of(r, &POLICIES, "end_date"),
                    in_force_year: year,
                    cms_id: text(r, &POLICIES, "cms_id"),
                })
            })
            .collect();
        policies.sort_by(|a, b| a.id.cmp(&b.id));
        let events = copy
            .rows(&EVENTS)
            .iter()
            .filter_map(|r| {
                Some((
                    text(r, &EVENTS, "id")?,
                    Event {
                        kind: text(r, &EVENTS, "kind").unwrap_or_default(),
                        status: text(r, &EVENTS, "status").unwrap_or_default(),
                        date: day_of(r, &EVENTS, "date"),
                    },
                ))
            })
            .collect();
        let mut attendees: Vec<Attendee> = copy
            .rows(&ATTENDEES)
            .iter()
            .filter_map(|r| {
                Some(Attendee {
                    id: text(r, &ATTENDEES, "id")?,
                    event: text(r, &ATTENDEES, "event_id")?,
                    customer: text(r, &ATTENDEES, "customer_id"),
                    attended: cell(r, &ATTENDEES, "attended").as_i64(),
                })
            })
            .collect();
        attendees.sort_by(|a, b| a.id.cmp(&b.id));
        let tasks = copy
            .rows(&TASKS)
            .iter()
            .filter_map(|r| {
                Some(Task {
                    id: text(r, &TASKS, "id")?,
                    customer: text(r, &TASKS, "customer_id"),
                    due: day_of(r, &TASKS, "due_date"),
                    purpose: text(r, &TASKS, "purpose").unwrap_or_default(),
                    open: text(r, &TASKS, "state").as_deref() == Some("open"),
                    source_kind: text(r, &TASKS, "source_kind"),
                    source_ref: text(r, &TASKS, "source_ref"),
                })
            })
            .collect();
        let owner: BTreeMap<&str, &str> =
            policies.iter().map(|p| (p.id.as_str(), p.customer.as_str())).collect();
        let mut contacted: BTreeMap<String, NaiveDate> = BTreeMap::new();
        for r in copy.rows(&ACTIVITIES) {
            let Some(on) = day_of(r, &ACTIVITIES, "date") else { continue };
            let who = text(r, &ACTIVITIES, "customer_id").or_else(|| {
                text(r, &ACTIVITIES, "policy_id").and_then(|p| owner.get(p.as_str()).map(|c| c.to_string()))
            });
            if let Some(who) = who {
                let newest = contacted.entry(who).or_insert(on);
                *newest = (*newest).max(on);
            }
        }
        let mut proofs: BTreeMap<String, Vec<Proof>> = BTreeMap::new();
        for r in copy.rows(&PROOFS) {
            let Some(who) = text(r, &PROOFS, "customer_id") else { continue };
            let ids: Vec<String> = text(r, &PROOFS, "plan_type_ids")
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let cats = ids.iter().map(|id| type_cats.get(id).copied().unwrap_or(Cat::Other)).collect();
            proofs.entry(who).or_default().push(Proof {
                date: day_of(r, &PROOFS, "date"),
                cats,
                document: text(r, &PROOFS, "document_id").is_some(),
            });
        }
        // `renewal_exposure`: plans in force this year whose CMS id isn't in next year's loaded data.
        let next = today.year() + 1;
        let loaded = !CMS_DATASETS.read_where(db, &[("plan_year", Sql::Integer(next.into()))])?.is_empty();
        let mut leaves = BTreeSet::new();
        if loaded && let Ok(next) = u16::try_from(next) {
            for p in &policies {
                let this_year = p.in_force_year.map(i32::from) == Some(today.year());
                let active = p.status == "active" && p.end.is_none_or(|e| e >= today);
                if let (true, true, Some(id)) = (this_year, active, &p.cms_id)
                    && book::cms_plan(db, id, next)?.is_none()
                {
                    leaves.insert(p.id.clone());
                }
            }
        }
        Ok(World { people, policies, events, attendees, tasks, contacted, proofs, leaves })
    }

    fn coverage(&self, customer: &str) -> Vec<Coverage> {
        self.policies
            .iter()
            .filter(|p| p.customer == customer)
            .map(|p| Coverage {
                line: match p.cat {
                    Cat::Ma | Cat::Mapd => CoverageLine::Ma,
                    Cat::Pdp => CoverageLine::Pdp,
                    _ => CoverageLine::Other,
                },
                sale: p.sale,
                effective: p.effective,
                end: p.end,
                ended: matches!(p.status.as_str(), "ended" | "cancelled"),
            })
            .collect()
    }

    /// Whether the person has an open task from this playbook, in any week.
    fn has_open(&self, customer: &str, p: Playbook) -> bool {
        let start = format!("{}:", p.name());
        self.tasks.iter().any(|t| {
            t.open
                && t.customer.as_deref() == Some(customer)
                && t.source_kind.as_deref() == Some("nura")
                && t.source_ref.as_deref().is_some_and(|r| r.starts_with(&start))
        })
    }
}

// MARK: days

/// The working days a plan can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    /// The first working day on or after today.
    pub first: NaiveDate,
    /// The last day of the horizon.
    pub end: NaiveDate,
    pub workdays: Vec<NaiveDate>,
}

fn is_workday(day: NaiveDate, days: &[u32]) -> bool {
    days.contains(&day.weekday().number_from_monday())
}

/// The first working day on or after a day, within four weeks.
fn workday_from(day: NaiveDate, days: &[u32]) -> Option<NaiveDate> {
    (0..28).map(|n| day + Days::new(n)).find(|d| is_workday(*d, days))
}

/// The plan's days for a horizon. `this_week` runs through the Sunday of the first working day's week, so on
/// a Saturday it is next week.
pub fn calendar(today: NaiveDate, horizon: Horizon, days: &[u32]) -> Calendar {
    let first = workday_from(today, days).unwrap_or(today);
    let end = match horizon {
        Horizon::ThisWeek => first + Days::new(u64::from(6 - first.weekday().num_days_from_monday())),
        Horizon::Next7Days => today + Days::new(6),
        Horizon::Next14Days => today + Days::new(13),
    };
    let workdays = today.iter_days().take_while(|d| *d <= end).filter(|d| is_workday(*d, days)).collect();
    Calendar { first, end, workdays }
}

/// The ISO week a plan built on `today` is for: the week of its first working day.
pub fn plan_week(today: NaiveDate, days: &[u32]) -> String {
    week_of(workday_from(today, days).unwrap_or(today))
}

/// A day as the sheet writes it in a reason or title, such as "November 28".
fn spoken(day: NaiveDate) -> String {
    day.format("%B %-d").to_string()
}

fn month_name(month: YearMonth) -> String {
    NaiveDate::from_ymd_opt(month.year().into(), month.month().into(), 1)
        .map(|d| d.format("%B %Y").to_string())
        .unwrap_or_default()
}

fn channel_name(c: Channel) -> &'static str {
    match c {
        Channel::Call => "call",
        Channel::Text => "text",
        Channel::Email => "email",
        Channel::Mail => "mail",
    }
}

// MARK: building the plan

/// Why someone the playbooks matched gets no task. Shown in the sheet as plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    DoNotContact,
    Denied,
    Channel,
    Unknown,
    Unverified,
    FormerMember,
    Oep,
    NoFreeDay,
    Duplicate,
    /// Check before contacting: no call permission recorded for this attendee.
    NoCallPermission,
    /// Check before contacting: possibly in their new-enrollee OEP.
    NewEnrollee,
    /// Check before contacting: a policy ended with no end date.
    EndUnknown,
    /// Check before contacting: a policy's dates conflict.
    ConflictingDates,
    /// The row isn't in the plan any more.
    Gone,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Why::DoNotContact => "Do not contact",
            Why::Denied => "Permission denied or refused",
            Why::Channel => "No permission for this channel",
            Why::Unknown => "Permission unknown",
            Why::Unverified => "Permission unverified",
            Why::FormerMember => "Former member: needs permission for this channel",
            Why::Oep => "May have changed plans in the AEP; it's the open enrollment period",
            Why::NoFreeDay => "no free day in this plan",
            Why::Duplicate => "Already added",
            Why::NoCallPermission => "No call permission recorded for this attendee",
            Why::NewEnrollee => "May be in their first 3 months on Medicare Advantage",
            Why::EndUnknown => "A policy ended with no end date",
            Why::ConflictingDates => "A policy's dates conflict",
            Why::Gone => "No longer in this plan",
        }
    }

    /// Whether it belongs on the "Check before contacting" list.
    pub fn check_first(self) -> bool {
        matches!(self, Why::NoCallPermission | Why::NewEnrollee | Why::EndUnknown | Why::ConflictingDates)
    }

    /// Whether the user may record that the person asked for this contact. Not for "Check before
    /// contacting": those wait until the user opens the record and resolves it (spec §7.5).
    fn can_ask(self) -> bool {
        matches!(self, Why::Channel | Why::Unknown | Why::Unverified | Why::Oep)
    }
}

fn why_hold(hold: Hold) -> Why {
    match hold {
        Hold::DoNotContact => Why::DoNotContact,
        Hold::Denied | Hold::Refused => Why::Denied,
        Hold::Channel => Why::Channel,
        Hold::Unknown => Why::Unknown,
        Hold::Unverified => Why::Unverified,
        Hold::FormerMember => Why::FormerMember,
        Hold::NoCallPermission => Why::NoCallPermission,
    }
}

fn why_oep(why: OepWhy) -> Why {
    match why {
        OepWhy::AepSale | OepWhy::AepSwitch => Why::Oep,
        OepWhy::NewEnrollee => Why::NewEnrollee,
        OepWhy::EndUnknown => Why::EndUnknown,
        OepWhy::ConflictingDates => Why::ConflictingDates,
    }
}

/// A person or attendee a playbook picked, before the checks.
struct Pick {
    playbook: Playbook,
    customer: Option<String>,
    attendee: Option<String>,
    event: Option<String>,
    policy: Option<String>,
    /// The latest day the task may be due.
    latest: NaiveDate,
    reason: String,
    values: BTreeMap<&'static str, String>,
    /// Only these channels, such as call and text for a former member with permission dated after the end.
    channels: Option<Vec<Channel>>,
    /// The playbook skips them when no channel is allowed and permission is unknown, as `turning_65` does.
    skip_unknown: bool,
}

impl Pick {
    fn person(p: Playbook, customer: &str, latest: NaiveDate, reason: String) -> Self {
        Pick {
            playbook: p,
            customer: Some(customer.to_owned()),
            attendee: None,
            event: None,
            policy: None,
            latest,
            reason,
            values: BTreeMap::new(),
            channels: None,
            skip_unknown: false,
        }
    }

    fn with(mut self, key: &'static str, value: String) -> Self {
        self.values.insert(key, value);
        self
    }

    /// Whose task it is: the customer, or the attendee when there is none.
    fn subject(&self) -> &str {
        self.customer.as_deref().or(self.attendee.as_deref()).unwrap_or_default()
    }
}

/// The namespace of plan task ids.
const NAMESPACE: uuid::Uuid = uuid::Uuid::from_u128(0x6a0e_51c2_93d4_4b7e_a1f0_2c58_d3e9_7b41);

/// The id of a plan task: every device works out the same one for (ISO week, playbook, person).
pub fn task_id(week: &str, playbook: Playbook, subject: &str) -> String {
    uuid::Uuid::new_v5(&NAMESPACE, format!("{week}\u{1f}{}\u{1f}{subject}", playbook.name()).as_bytes())
        .to_string()
}

/// The source ref of a plan task.
pub fn source_ref(playbook: Playbook, week: &str) -> String {
    format!("{}:{week}", playbook.name())
}

/// One task the plan proposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    /// The task's id, and the row's key in the sheet.
    pub key: String,
    pub playbook: Playbook,
    pub customer: Option<String>,
    pub attendee: Option<String>,
    pub event: Option<String>,
    pub policy: Option<String>,
    pub due: NaiveDate,
    pub channel: Option<Channel>,
    pub basis: Option<Basis>,
    pub reason: String,
    values: BTreeMap<&'static str, String>,
}

impl Proposed {
    pub fn purpose(&self) -> &'static str {
        purpose(self.playbook)
    }

    pub fn priority(&self) -> Priority {
        priority(self.playbook)
    }
}

/// Someone the playbooks matched who gets no task, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub key: String,
    pub playbook: Playbook,
    pub customer: Option<String>,
    pub attendee: Option<String>,
    pub why: Why,
}

/// A week's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub week: String,
    pub tasks: Vec<Proposed>,
    pub held: Vec<Held>,
    /// Open Nura tasks from earlier weeks, by id.
    pub still_open: Vec<String>,
}

/// What a plan is built with.
pub struct Options<'a> {
    pub today: NaiveDate,
    pub horizon: Horizon,
    pub daily_cap: u32,
    pub days: &'a [u32],
    /// The playbooks to run, in table order.
    pub playbooks: Vec<Playbook>,
    /// Keys the user marked as contact the beneficiary asked for.
    pub asked: &'a BTreeSet<String>,
}

fn add_months(day: NaiveDate, n: u32) -> NaiveDate {
    day.checked_add_months(Months::new(n)).unwrap_or(day)
}

/// The next time a birthday comes round on or after `today`. 29 February falls on 28 February.
fn next_birthday(birth: NaiveDate, today: NaiveDate) -> Option<NaiveDate> {
    let on = |year: i32| {
        NaiveDate::from_ymd_opt(year, birth.month(), birth.day())
            .or_else(|| NaiveDate::from_ymd_opt(year, birth.month(), birth.day() - 1))
    };
    let this = on(today.year())?;
    if this >= today { Some(this) } else { on(today.year() + 1) }
}

/// Who each playbook picks, before contact rules.
fn picks(world: &World, p: Playbook, today: NaiveDate, cal: &Calendar, days: &[u32]) -> Vec<Pick> {
    use Playbook::*;
    let next_workday = workday_from(today + Days::new(1), days).unwrap_or(today);
    let lead = |s: &str| matches!(s, "lead" | "prospect");
    let mut out = vec![];
    let people = world.people.iter();
    match p {
        NewLeadFollowUp => {
            for (id, person) in people {
                let Some(added) = person
                    .added
                    .filter(|a| lead(&person.status) && *a >= today - Days::new(7) && *a <= today)
                else {
                    continue;
                };
                if world.contacted.get(id).is_some_and(|c| *c >= added) {
                    continue;
                }
                out.push(Pick::person(p, id, next_workday, format!("New lead from {}", spoken(added))));
            }
        }
        NewLeadPermission => {
            for (id, person) in people {
                let Some(contact) = &person.contact else { continue };
                if !matches!(contact.permission(), "unknown" | "unverified")
                    || !person.address
                    || !lead(&person.status)
                {
                    continue;
                }
                let recent = person.added.is_some_and(|a| a >= today - Days::new(14) && a <= today);
                let turning = person
                    .birth
                    .and_then(iep_start)
                    .is_some_and(|s| s >= today && s <= today + Days::new(90));
                if !recent && !turning {
                    continue;
                }
                let reason = match (recent, person.added) {
                    (true, Some(added)) => {
                        format!("Added {}, permission {}", spoken(added), contact.permission())
                    }
                    _ => format!("Turning 65 soon, permission {}", contact.permission()),
                };
                out.push(Pick::person(p, id, today + Days::new(3), reason));
            }
        }
        SoaBeforeAppointment => {
            let mut appointments: BTreeMap<String, NaiveDate> = BTreeMap::new();
            let mut note = |who: &str, on: NaiveDate| {
                let at = appointments.entry(who.to_owned()).or_insert(on);
                *at = (*at).min(on);
            };
            let soon = |d: NaiveDate| d >= today && d <= today + Days::new(7);
            for t in &world.tasks {
                // The plan's own tasks aren't appointments the agent set.
                if t.open
                    && matches!(t.purpose.as_str(), "outreach" | "follow_up")
                    && t.source_kind.as_deref() != Some("nura")
                    && let (Some(who), Some(due)) = (&t.customer, t.due)
                    && soon(due)
                {
                    note(who, due);
                }
            }
            for a in &world.attendees {
                let Some(e) = world.events.get(&a.event) else { continue };
                if e.kind == "meeting"
                    && e.status != "cancelled"
                    && let (Some(who), Some(on)) = (&a.customer, e.date)
                    && soon(on)
                {
                    note(who, on);
                }
            }
            for (who, on) in appointments {
                let Some(person) = world.people.get(&who) else { continue };
                if covered(world.proofs.get(&who).map_or(&[][..], Vec::as_slice), &person.interests, on) {
                    continue;
                }
                let latest = on.pred_opt().unwrap_or(on);
                out.push(
                    Pick::person(
                        p,
                        &who,
                        latest,
                        format!("Appointment on {}, no Scope of Appointment covers it", spoken(on)),
                    )
                    .with("date", spoken(on)),
                );
            }
        }
        Turning65 => {
            for (id, person) in people {
                if !lead(&person.status) {
                    continue;
                }
                let Some(birth) = person.birth else { continue };
                let Some(start) = iep_start(birth).filter(|s| *s >= today && *s <= today + Days::new(90))
                else {
                    continue;
                };
                let month = compliance::eligibility_month(birth).map(month_name).unwrap_or_default();
                let latest = start - Days::new(60);
                let mut pick = Pick::person(
                    p,
                    id,
                    latest,
                    format!("Initial Enrollment Period starts {}", month_name_of(start)),
                )
                .with("month", month);
                pick.skip_unknown = true;
                out.push(pick);
            }
        }
        StalledProspect => {
            let month_ago = today - Days::new(30);
            for (id, person) in people {
                if person.status != "prospect" || person.added.is_some_and(|a| a > month_ago) {
                    continue;
                }
                let last = world.contacted.get(id);
                if last.is_some_and(|c| *c > month_ago) {
                    continue;
                }
                let reason = match last {
                    Some(c) => format!("No contact since {}", spoken(*c)),
                    None => "No contact on record".to_owned(),
                };
                out.push(Pick::person(p, id, cal.end, reason));
            }
        }
        EventFollowUp => {
            for a in &world.attendees {
                let Some(e) = world.events.get(&a.event) else { continue };
                let Some(on) = e.date.filter(|d| *d <= today && *d >= today - Days::new(7)) else { continue };
                if e.kind == "meeting" || e.status == "cancelled" || a.attended == Some(0) {
                    continue;
                }
                let reason = format!("At your event on {}", spoken(on));
                match &a.customer {
                    Some(who) => {
                        if !world.people.get(who).is_some_and(|x| lead(&x.status)) {
                            continue;
                        }
                        let mut pick = Pick::person(p, who, next_workday, reason);
                        pick.event = Some(a.event.clone());
                        out.push(pick);
                    }
                    None => out.push(Pick {
                        playbook: p,
                        customer: None,
                        attendee: Some(a.id.clone()),
                        event: Some(a.event.clone()),
                        policy: None,
                        latest: next_workday,
                        reason,
                        values: BTreeMap::new(),
                        channels: None,
                        skip_unknown: false,
                    }),
                }
            }
        }
        PendingApplication => {
            for pol in &world.policies {
                let Some(sale) = pol.sale.filter(|s| pol.status == "pending" && *s <= today - Days::new(14))
                else {
                    continue;
                };
                let mut pick =
                    Pick::person(p, &pol.customer, cal.end, format!("Pending since {}", spoken(sale))).with(
                        "carrier",
                        if pol.carrier.is_empty() { "the carrier".to_owned() } else { pol.carrier.clone() },
                    );
                pick.policy = Some(pol.id.clone());
                out.push(pick);
            }
        }
        Welcome => {
            for pol in &world.policies {
                let Some(on) = pol.effective.filter(|e| {
                    matches!(pol.status.as_str(), "active" | "pending")
                        && *e >= today - Days::new(7)
                        && *e <= today + Days::new(14)
                }) else {
                    continue;
                };
                let mut pick = Pick::person(
                    p,
                    &pol.customer,
                    on + Days::new(7),
                    format!("Policy effective {}", spoken(on)),
                );
                pick.policy = Some(pol.id.clone());
                out.push(pick);
            }
        }
        NewClient30Days => {
            for pol in &world.policies {
                let Some(on) = pol.effective.filter(|e| {
                    pol.status == "active" && *e >= today - Days::new(35) && *e <= today - Days::new(25)
                }) else {
                    continue;
                };
                let mut pick =
                    Pick::person(p, &pol.customer, cal.end, format!("Policy effective {}", spoken(on)));
                pick.policy = Some(pol.id.clone());
                out.push(pick);
            }
        }
        RenewalReview => {
            // Not before October 1 (42 CFR 422.2263(a)), and due by the end of the AEP.
            let (from, to) =
                (NaiveDate::from_ymd_opt(today.year(), 10, 1), NaiveDate::from_ymd_opt(today.year(), 12, 7));
            let (Some(from), Some(to)) = (from, to) else { return out };
            if today < from || today > to {
                return out;
            }
            let next = (today.year() + 1).to_string();
            for pol in world.policies.iter().filter(|pol| world.leaves.contains(&pol.id)) {
                if !world.people.get(&pol.customer).is_some_and(|x| x.status == "client") {
                    continue;
                }
                let mut pick =
                    Pick::person(p, &pol.customer, to, format!("Their plan isn't in {next} CMS data"))
                        .with("plan_year", next.clone());
                pick.policy = Some(pol.id.clone());
                out.push(pick);
            }
        }
        RetentionCheckIn => {
            let since = today - Days::new(180);
            for (id, person) in people {
                if person.status != "client" {
                    continue;
                }
                let last = world.contacted.get(id);
                if last.is_some_and(|c| *c > since) {
                    continue;
                }
                let reason = match last {
                    Some(c) => format!("No contact since {}", spoken(*c)),
                    None => "No contact on record".to_owned(),
                };
                out.push(Pick::person(p, id, cal.end, reason));
            }
        }
        LapseFollowUp => {
            for pol in &world.policies {
                let Some(end) = pol.end.filter(|e| {
                    matches!(pol.status.as_str(), "cancelled" | "ended")
                        && *e >= today - Days::new(30)
                        && *e <= today
                }) else {
                    continue;
                };
                let replaced = world.policies.iter().any(|o| {
                    o.customer == pol.customer
                        && o.id != pol.id
                        && matches!(o.status.as_str(), "active" | "pending")
                });
                if replaced {
                    continue;
                }
                let Some(contact) = world.people.get(&pol.customer).and_then(|x| x.contact.as_ref()) else {
                    continue;
                };
                // A call or text only with permission dated after the policy ended.
                let after = contact.permission_date.is_some_and(|d| d > end);
                let channels = if after { BEST.to_vec() } else { vec![Channel::Email, Channel::Mail] };
                let mut pick =
                    Pick::person(p, &pol.customer, cal.end, format!("Policy ended {}", spoken(end)));
                pick.policy = Some(pol.id.clone());
                pick.channels = Some(channels);
                out.push(pick);
            }
        }
        BirthdayCard => {
            for (id, person) in people {
                if person.status != "client" {
                    continue;
                }
                let Some(on) =
                    person.birth.and_then(|b| next_birthday(b, today)).filter(|d| *d <= today + Days::new(7))
                else {
                    continue;
                };
                out.push(Pick::person(p, id, on - Days::new(3), format!("Birthday on {}", spoken(on))));
            }
        }
        DataCleanup => {
            for (id, person) in people {
                let undocumented = world.proofs.get(id).is_some_and(|all| all.iter().any(|x| !x.document));
                let issue = if person.review {
                    "check the fields marked for review"
                } else if undocumented {
                    "add the signed Scope of Appointment"
                } else if !person.county {
                    "add their county"
                } else {
                    continue;
                };
                out.push(
                    Pick::person(p, id, cal.end, format!("The record needs to {issue}"))
                        .with("issue", issue.to_owned()),
                );
            }
        }
    }
    // One task per person per playbook, the most urgent first.
    out.sort_by(|a, b| (a.subject(), a.latest).cmp(&(b.subject(), b.latest)));
    out.dedup_by(|b, a| a.subject() == b.subject());
    out
}

fn month_name_of(day: NaiveDate) -> String {
    day.format("%B %Y").to_string()
}

/// The first day of the Initial Enrollment Period for a birth date.
fn iep_start(birth: NaiveDate) -> Option<NaiveDate> {
    let (first, _) = compliance::iep(birth)?;
    NaiveDate::from_ymd_opt(first.year().into(), first.month().into(), 1)
}

/// Whether a Scope of Appointment covers an appointment: a known date still within 12 months on the
/// appointment day, and every interest category among its plan types (any category when there are none).
fn covered(proofs: &[Proof], interests: &[Cat], on: NaiveDate) -> bool {
    proofs.iter().any(|proof| {
        let Some(signed) = proof.date else { return false };
        let valid = signed <= on && add_months(signed, 12) >= on;
        valid && (interests.is_empty() || interests.iter().all(|c| proof.cats.contains(c)))
    })
}

/// Where one pick goes after the contact rules: a channel, or a reason to hold them.
fn gate(world: &World, pick: &Pick, basis: Option<Basis>) -> std::result::Result<Option<Channel>, Why> {
    let r = rules(pick.playbook);
    let Some(intent) = r.gate else { return Ok(None) };
    let Some(customer) = &pick.customer else { return Ok(None) };
    let Some(contact) = world.people.get(customer).and_then(|p| p.contact.as_ref()) else {
        return Err(Why::Gone);
    };
    let channels: Vec<Channel> = pick.channels.clone().unwrap_or_else(|| r.channels.to_vec());
    if channels.is_empty() {
        let card = (pick.playbook == Playbook::BirthdayCard).then_some(Channel::Mail);
        return match contact_gate(contact, intent, None, basis) {
            Gate::Allowed => Ok(card),
            Gate::Blocked(h) | Gate::Review(h) => Err(why_hold(h)),
        };
    }
    let mut first = None;
    for channel in channels {
        match contact_gate(contact, intent, Some(channel), basis) {
            Gate::Allowed => return Ok(Some(channel)),
            Gate::Blocked(h) | Gate::Review(h) => {
                first.get_or_insert(why_hold(h));
            }
        }
    }
    Err(first.unwrap_or(Why::Channel))
}

/// Builds a week's plan from the book.
pub fn build(world: &World, o: &Options) -> Plan {
    let cal = calendar(o.today, o.horizon, o.days);
    let week = plan_week(o.today, o.days);
    let mut tasks = vec![];
    let mut held = vec![];
    // Every pick that passes the contact rules, the most important first.
    let mut ready = vec![];
    for p in &o.playbooks {
        for pick in picks(world, *p, o.today, &cal, o.days) {
            if let Some(customer) = &pick.customer
                && world.has_open(customer, pick.playbook)
            {
                continue;
            }
            let key = task_id(&week, pick.playbook, pick.subject());
            // This week's task is already there, open or done.
            if world.tasks.iter().any(|t| t.id == key) {
                continue;
            }
            let basis = o.asked.contains(&key).then_some(Basis::BeneficiaryRequested);
            // A recorded basis never takes someone off "Check before contacting".
            let checked = match gate(world, &pick, None) {
                Err(why) if why.check_first() => Err(why),
                plain if basis.is_none() => plain,
                _ => gate(world, &pick, basis),
            };
            match checked {
                Ok(channel) => ready.push((pick, key, channel, basis)),
                Err(Why::Unknown | Why::Unverified) if pick.skip_unknown && basis.is_none() => {}
                Err(why) => held.push(Held {
                    key,
                    playbook: pick.playbook,
                    customer: pick.customer.clone(),
                    attendee: pick.attendee.clone(),
                    why,
                }),
            }
        }
    }
    ready.sort_by(|(a, ka, ..), (b, kb, ..)| {
        let index = |p: Playbook| Playbook::ALL.iter().position(|x| *x == p);
        (priority(a.playbook), a.latest, index(a.playbook), ka).cmp(&(
            priority(b.playbook),
            b.latest,
            index(b.playbook),
            kb,
        ))
    });
    // Each day's load, counting this week's plan tasks that are already open.
    let mut load: BTreeMap<NaiveDate, u32> = BTreeMap::new();
    let mut cleanup: BTreeMap<NaiveDate, u32> = BTreeMap::new();
    let this_week = format!(":{week}");
    for t in world.tasks.iter().filter(|t| t.open && t.source_kind.as_deref() == Some("nura")) {
        if let (Some(r), Some(due)) = (&t.source_ref, t.due)
            && r.ends_with(&this_week)
        {
            *load.entry(due).or_default() += 1;
            if r.starts_with("data_cleanup:") {
                *cleanup.entry(due).or_default() += 1;
            }
        }
    }
    for (pick, key, channel, basis) in ready {
        // A latest day that has passed moves to the first working day; the horizon's end caps it.
        let latest = pick.latest.max(cal.first).min(cal.end);
        let is_cleanup = pick.playbook == Playbook::DataCleanup;
        let free = cal.workdays.iter().copied().filter(|d| *d <= latest).find(|d| {
            load.get(d).copied().unwrap_or(0) < o.daily_cap
                && (!is_cleanup || cleanup.get(d).copied().unwrap_or(0) < CLEANUP_PER_DAY)
        });
        let hold = |why| Held {
            key: key.clone(),
            playbook: pick.playbook,
            customer: pick.customer.clone(),
            attendee: pick.attendee.clone(),
            why,
        };
        let Some(due) = free else {
            held.push(hold(Why::NoFreeDay));
            continue;
        };
        // `oep_guard` for the task's due day and intent.
        if let (Some(intent), Some(customer)) = (rules(pick.playbook).oep, &pick.customer) {
            let coverage = world.coverage(customer);
            // An uncertain case stays on "Check before contacting" whatever basis was recorded.
            let verdict = match oep_guard(due, intent, None, &coverage) {
                Oep::CheckFirst(w) => Oep::CheckFirst(w),
                plain if basis.is_none() => plain,
                _ => oep_guard(due, intent, basis, &coverage),
            };
            match verdict {
                Oep::Pass => {}
                Oep::Removed(w) | Oep::CheckFirst(w) => {
                    held.push(hold(why_oep(w)));
                    continue;
                }
            }
        }
        *load.entry(due).or_default() += 1;
        if is_cleanup {
            *cleanup.entry(due).or_default() += 1;
        }
        let reason = match channel {
            Some(c) if rules(pick.playbook).gate.is_some_and(|i| i != Intent::Service) => {
                format!("{}, permission to {}", pick.reason, channel_name(c))
            }
            _ => pick.reason.clone(),
        };
        tasks.push(Proposed {
            key,
            playbook: pick.playbook,
            customer: pick.customer,
            attendee: pick.attendee,
            event: pick.event,
            policy: pick.policy,
            due,
            channel,
            basis,
            reason,
            values: pick.values,
        });
    }
    let mut still_open: Vec<(Option<NaiveDate>, String)> = world
        .tasks
        .iter()
        .filter(|t| t.open && t.source_kind.as_deref() == Some("nura"))
        .filter(|t| t.source_ref.as_deref().is_some_and(|r| !r.ends_with(&this_week)))
        .map(|t| (t.due, t.id.clone()))
        .collect();
    still_open.sort();
    tasks.sort_by(|a, b| (a.due, priority(a.playbook), &a.key).cmp(&(b.due, priority(b.playbook), &b.key)));
    Plan { week, tasks, held, still_open: still_open.into_iter().map(|(_, id)| id).collect() }
}

/// The plan as the settings and a spec give it, on live data.
pub fn live(db: &Connection, today: NaiveDate, spec: &Spec, asked: &BTreeSet<String>) -> Result<Plan> {
    let s = Settings::read(db)?;
    let copy = Snapshot::live(db, project::BOOK)?;
    let world = World::read(db, &copy, today)?;
    let playbooks = Playbook::ALL
        .into_iter()
        .filter(|p| !s.off.contains(p) && (spec.focus.is_empty() || spec.focus.contains(p)))
        .collect();
    let o = Options {
        today,
        horizon: spec.horizon,
        daily_cap: spec.daily_cap.filter(|n| (1..=30).contains(n)).unwrap_or(s.daily_cap),
        days: &s.days,
        playbooks,
        asked,
    };
    Ok(build(&world, &o))
}

// MARK: titles and notes, on the device

/// Fills `{key}` placeholders in one pass, so a value holding braces is never filled again.
fn fill(template: &str, values: &BTreeMap<&str, String>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) if values.contains_key(&after[..close]) => {
                out.push_str(&values[&after[..close]]);
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn label(db: &Connection, kind: &str, id: Option<&str>) -> Result<Option<String>> {
    let Some(id) = id else { return Ok(None) };
    Ok(assistant::labels(db, kind, &[id.to_owned()])?.into_iter().next().map(|(_, l)| l))
}

/// A task's title, with the person's and event's names filled in on the device. Nothing here goes out.
pub fn title(db: &Connection, t: &Proposed) -> Result<String> {
    let mut values = t.values.clone();
    values.insert("name", label(db, "customer", t.customer.as_deref())?.unwrap_or_default());
    values.insert("event", label(db, "event", t.event.as_deref())?.unwrap_or_else(|| "the event".to_owned()));
    values.insert("attendee", label(db, "attendee", t.attendee.as_deref())?.unwrap_or_default());
    let template = if t.customer.is_none() { ADD_ATTENDEE } else { template(t.playbook) };
    Ok(fill(template, &values))
}

/// A task's notes: the fixed call notes for a sales call, and the basis the user recorded.
pub fn notes(t: &Proposed, today: NaiveDate) -> Option<String> {
    let mut lines = vec![];
    if t.channel == Some(Channel::Call) && SALES.contains(&t.playbook) {
        lines.push(call_notes(today));
    }
    if t.basis == Some(Basis::BeneficiaryRequested) {
        lines.push(ASKED_NOTE);
    }
    (!lines.is_empty()).then(|| lines.join("\n\n"))
}

/// Whether the plan has call or text tasks from a plan-business playbook, which brings the opt-out reminder.
pub fn needs_opt_out_reminder(tasks: &[Proposed]) -> bool {
    tasks.iter().any(|t| {
        PLAN_BUSINESS_PLAYBOOKS.contains(&t.playbook)
            && matches!(t.channel, Some(Channel::Call | Channel::Text))
    })
}

// MARK: state

/// Where a week's plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Proposed,
    Applied,
    Dismissed,
}

/// A week's state. An approval wins over a dismissal, and a dismissal over a proposal. A week is applied
/// while its row names an approval's batch or any task from its plan is live: tasks sync under ids every
/// device works out the same, so a dismissal on one device and an approval on another end applied, in
/// either order. An undo takes back both the batch and its tasks. A week with no row is proposed: only a
/// dismissal or an approval writes the row, so no device writes `proposed` over a dismissal it hasn't seen.
pub fn state(db: &Connection, week: &str) -> Result<State> {
    let row = assistant::plan_row(db, week)?;
    if row.as_ref().is_some_and(|r| r.applied_batch.is_some()) || assistant::plan_has_tasks(db, week)? {
        return Ok(State::Applied);
    }
    Ok(match row {
        Some(r) if r.state == "dismissed" => State::Dismissed,
        _ => State::Proposed,
    })
}

fn snapshot_of(today: NaiveDate) -> String {
    format!("w{}", agg::week_cut(today))
}

/// Dismisses this week's plan on every device.
pub fn dismiss(db: &mut Connection, today: NaiveDate) -> Result<()> {
    let s = Settings::read(db)?;
    let week = plan_week(today, &s.days);
    let batch = Batch::begin(db, "Dismiss Nura's plan")?;
    assistant::set_plan(&batch, &week, &snapshot_of(today), &row! { "state" => "dismissed" })?;
    batch.commit(None).map(drop)
}

// MARK: apply

/// What approval did: the batch to undo, how many tasks it made and who was left out, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub batch: Option<String>,
    pub created: usize,
    pub left_out: Vec<(String, Why)>,
}

/// Writes the checked rows in one batch labelled "Nura's plan", after building the plan again on live
/// data: each row runs `contact_gate`, `oep_guard` for its due day, and the duplicate check again. A row
/// that fails is left out with its reason. `step` runs before each row; an error there, or a lock, writes
/// nothing.
pub fn apply_with(
    db: &mut Connection,
    today: NaiveDate,
    spec: &Spec,
    checked: &[String],
    asked: &BTreeSet<String>,
    alive: &dyn Fn() -> bool,
    step: &dyn Fn(usize) -> Result<()>,
) -> Result<Applied> {
    if !alive() {
        return Err(AppError::Locked);
    }
    let plan = live(db, today, spec, asked)?;
    let mut out = Applied::default();
    let batch = Batch::begin(db, "Nura's plan")?;
    let wanted: BTreeSet<&String> = checked.iter().collect();
    for (n, key) in wanted.into_iter().enumerate() {
        step(n)?;
        let Some(t) = plan.tasks.iter().find(|t| &t.key == key) else {
            let why = plan.held.iter().find(|h| &h.key == key).map_or(Why::Gone, |h| h.why);
            out.left_out.push((key.clone(), why));
            continue;
        };
        let at = source_ref(t.playbook, &plan.week);
        if let Some(customer) = &t.customer
            && tasks::has_open(&batch.tx, customer, "nura", &at, t.purpose())?
        {
            out.left_out.push((key.clone(), Why::Duplicate));
            continue;
        }
        let task = row! {
            "title" => title(&batch.tx, t)?, "due_date" => t.due.to_string(), "purpose" => t.purpose(),
            "priority" => t.priority().name(), "is_follow_up" => i64::from(t.purpose() == "follow_up"),
            "customer_id" => t.customer.clone(), "event_id" => t.event.clone(), "policy_id" => t.policy.clone(),
            "notes" => notes(t, today),
        };
        if tasks::create_as(&batch, key, task, Some(("nura", &at)))? {
            out.created += 1;
        } else {
            out.left_out.push((key.clone(), Why::Duplicate));
        }
    }
    if out.created == 0 {
        return Ok(out);
    }
    assistant::set_plan(
        &batch,
        &plan.week,
        &snapshot_of(today),
        &row! { "state" => "applied", "applied_batch" => batch.id.clone() },
    )?;
    if !alive() {
        return Err(AppError::Locked);
    }
    out.batch = Some(batch.commit(None)?.batch);
    Ok(out)
}

pub fn apply(
    db: &mut Connection,
    today: NaiveDate,
    spec: &Spec,
    checked: &[String],
    asked: &BTreeSet<String>,
) -> Result<Applied> {
    apply_with(db, today, spec, checked, asked, &|| true, &|_| Ok(()))
}

// MARK: plan_tasks

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanArgs {
    horizon: Option<Horizon>,
    focus: Option<Vec<Playbook>>,
    daily_cap: Option<u32>,
}

/// One playbook's counts, as released cells.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ByPlaybook {
    pub playbook: Playbook,
    pub tasks: Cell<u64>,
    pub left_out: Cell<u64>,
}

/// The fixed weekly summary the model gets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub proposal: Handle,
    pub by_playbook: Vec<ByPlaybook>,
    pub total: Cell<u64>,
}

wire_types!(Priority, Horizon, ByPlaybook, Summary);

/// The counts of a plan built on the pinned Monday copy with the defaults, per playbook: tasks and people
/// left out, each with the distinct people behind it.
/// A playbook's tasks and the people behind them, then the people left out and the people behind them.
type Counts = (Playbook, u64, u64, u64, u64);
/// A value and the distinct people behind it.
type Total = (u64, u64);

fn counts(plan: &Plan) -> (Vec<Counts>, Total, Total) {
    let mut rows = vec![];
    let (mut all_tasks, mut all_out) = (BTreeSet::new(), BTreeSet::new());
    let (mut n_tasks, mut n_out) = (0, 0);
    for p in Playbook::ALL {
        let t: BTreeSet<&str> = plan
            .tasks
            .iter()
            .filter(|t| t.playbook == p)
            .map(|t| t.customer.as_deref().or(t.attendee.as_deref()).unwrap_or_default())
            .collect();
        let o: BTreeSet<&str> = plan
            .held
            .iter()
            .filter(|h| h.playbook == p)
            .map(|h| h.customer.as_deref().or(h.attendee.as_deref()).unwrap_or_default())
            .collect();
        let tn = plan.tasks.iter().filter(|t| t.playbook == p).count() as u64;
        let on = plan.held.iter().filter(|h| h.playbook == p).count() as u64;
        n_tasks += tn;
        n_out += on;
        all_tasks.extend(t.iter().map(|s| s.to_string()));
        all_out.extend(o.iter().map(|s| s.to_string()));
        rows.push((p, tn, t.len() as u64, on, o.len() as u64));
    }
    (rows, (n_tasks, all_tasks.len() as u64), (n_out, all_out.len() as u64))
}

fn plan_tasks(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<PlanArgs>(input) else { return refuse(Code::InvalidInput) };
    if a.daily_cap.is_some_and(|n| !(1..=30).contains(&n)) || a.focus.as_ref().is_some_and(|f| f.len() > 14) {
        return refuse(Code::InvalidInput);
    }
    let year = u16::try_from(ctx.today.year()).unwrap_or_default();
    let Some(month) = YearMonth::new(year, u8::try_from(ctx.today.month()).unwrap_or_default()) else {
        return refuse(Code::InvalidInput);
    };
    let as_of = Period::Month(month);
    // The model's arguments shape only the review sheet.
    let spec = Spec {
        horizon: a.horizon.unwrap_or_default(),
        focus: a.focus.unwrap_or_default().into_iter().collect::<BTreeSet<_>>().into_iter().collect(),
        daily_cap: a.daily_cap,
    };
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let Some(copy) = agg::read(ctx.db(), &pin, Link::Person)? else {
        return Ok(ctx.envelope::<Option<Summary>>(Outcome::Stale, as_of, None));
    };
    let s = Settings::read(ctx.db())?;
    let world = World::read(ctx.db(), &copy, ctx.today)?;
    let none = BTreeSet::new();
    let o = Options {
        today: ctx.today,
        horizon: Horizon::default(),
        daily_cap: s.daily_cap,
        days: &s.days,
        playbooks: Playbook::ALL.into_iter().filter(|p| !s.off.contains(p)).collect(),
        asked: &none,
    };
    let plan = build(&world, &o);
    let (rows, total_tasks, total_out) = counts(&plan);
    let base = world.people.len() as u64;
    let mut ledger = Ledger::load(ctx.db(), assistant::Ledger::Conversation(&ctx.conversation))?;
    let ask = |measure: &str| Ask {
        tool: "plan_tasks".into(),
        measure: measure.into(),
        path: String::new(),
        scope: "book".into(),
        part: "value".into(),
        unit: Unit::People,
        snapshot: pin.id.clone(),
        by: vec![Axis::Playbook],
        filters: vec![],
        terms: vec![],
        when: When::Period(as_of),
        link: Link::Person,
        base,
        withheld: false,
        person_scoped: false,
        has_person: ctx.flags.has_person,
    };
    let data = |pick: fn(&Counts) -> Total, total: Total| Data {
        cells: rows
            .iter()
            .map(|r| {
                let (v, p) = pick(r);
                Exact::new(vec![Dim::Playbook(r.0)], v, p)
            })
            .collect(),
        unknown: None,
        total: Exact::new(vec![], total.0, total.1),
    };
    let tasks_data = data(|r| (r.1, r.2), total_tasks);
    let out_data = data(|r| (r.3, r.4), total_out);
    let parent = |total: u64| move |rest: &[String]| if rest.is_empty() { total } else { u64::MAX };
    let released =
        agg::release(&mut ledger, &ask("tasks"), &tasks_data, parent(total_tasks.1)).and_then(|t| {
            agg::release(&mut ledger, &ask("left_out"), &out_data, parent(total_out.1)).map(|o| (t, o))
        });
    let (tasks, out) = match released {
        Ok(both) => both,
        Err(rejected) => return refuse(Code::from(rejected)),
    };
    ledger.save(ctx.batch, assistant::Ledger::Conversation(&ctx.conversation))?;
    // Both releases list every playbook, in the order of `Playbook::ALL`.
    let by_playbook = Playbook::ALL
        .into_iter()
        .zip(tasks.data.cells.iter().zip(&out.data.cells))
        .map(|(p, (t, o))| ByPlaybook { playbook: p, tasks: t.value, left_out: o.value })
        .collect();
    let spec = serde_json::to_value(&spec).map_err(|_| AppError::Storage)?;
    let proposal = ctx.mint(Prefix::Proposal, Target::Proposal(spec))?;
    let status = if tasks.status == Outcome::Ok && out.status == Outcome::Ok {
        Outcome::Ok
    } else {
        Outcome::Suppressed
    };
    Ok(ctx.envelope(status, as_of, Some(Summary { proposal, by_playbook, total: tasks.data.total })))
}

fn playbook_names() -> Vec<&'static str> {
    Playbook::ALL.iter().map(|p| p.name()).collect()
}

fn plan_output() -> Value {
    let row = s::record(&[
        ("playbook", s::one_of(&playbook_names())),
        ("tasks", s::cell()),
        ("left_out", s::cell()),
    ]);
    s::envelope(s::record(&[
        ("proposal", s::handle("pr")),
        ("by_playbook", s::array(row, 14)),
        ("total", s::cell()),
    ]))
}

pub const PLAN_TASKS: Tool = Tool {
    name: "plan_tasks",
    phase: 2,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: || {
        s::object(
            &[
                ("horizon", s::one_of(&["this_week", "next_7_days", "next_14_days"])),
                // Playbook names are checked in Rust, so the schema stays small in every request; the model
                // reads them from a result.
                (
                    "focus",
                    json!({ "type": "array", "items": s::pattern("^[a-z0-9_]{3,24}$"), "maxItems": 14 }),
                ),
                ("daily_cap", s::integer(1, 30)),
            ],
            &[],
        )
    },
    output: plan_output,
    run: plan_tasks,
};

// MARK: the sheet, the card and the commands

/// One row of the review sheet, with the real name and title read on the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetRow {
    pub key: String,
    pub playbook: Playbook,
    pub customer: Option<String>,
    pub title: String,
    pub due: String,
    pub channel: Option<Channel>,
    pub reason: String,
}

/// Someone on the "Check before contacting" or left-out lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetHeld {
    pub key: String,
    pub playbook: Playbook,
    pub customer: Option<String>,
    pub name: String,
    pub reason: &'static str,
    /// The user may record that the person asked for this contact.
    pub can_ask: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetOpen {
    pub id: String,
    pub title: String,
}

/// The review sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sheet {
    pub week: String,
    pub state: State,
    pub spec: Spec,
    pub rows: Vec<SheetRow>,
    pub check_first: Vec<SheetHeld>,
    pub left_out: Vec<SheetHeld>,
    pub still_open: Vec<SheetOpen>,
    pub reminder: Option<&'static str>,
    /// The first working day, where "Move to" puts the tasks still open from before.
    pub first_day: String,
}

fn held_row(db: &Connection, h: &Held) -> Result<SheetHeld> {
    let name = match (&h.customer, &h.attendee) {
        (Some(c), _) => label(db, "customer", Some(c))?,
        (None, Some(a)) => label(db, "attendee", Some(a))?,
        _ => None,
    };
    Ok(SheetHeld {
        key: h.key.clone(),
        playbook: h.playbook,
        customer: h.customer.clone(),
        name: name.unwrap_or_default(),
        reason: h.why.text(),
        can_ask: h.why.can_ask() && h.customer.is_some(),
    })
}

/// The review sheet on live data, for a spec.
pub fn sheet(db: &Connection, today: NaiveDate, spec: &Spec, asked: &BTreeSet<String>) -> Result<Sheet> {
    let plan = live(db, today, spec, asked)?;
    let s = Settings::read(db)?;
    let mut rows = vec![];
    for t in &plan.tasks {
        rows.push(SheetRow {
            key: t.key.clone(),
            playbook: t.playbook,
            customer: t.customer.clone(),
            title: title(db, t)?,
            due: t.due.to_string(),
            channel: t.channel,
            reason: t.reason.clone(),
        });
    }
    let (mut check_first, mut left_out) = (vec![], vec![]);
    for h in &plan.held {
        let row = held_row(db, h)?;
        if h.why.check_first() { check_first.push(row) } else { left_out.push(row) }
    }
    let still_open = assistant::labels(db, "task", &plan.still_open)?
        .into_iter()
        .map(|(id, title)| SheetOpen { id, title })
        .collect();
    Ok(Sheet {
        state: state(db, &plan.week)?,
        week: plan.week,
        spec: spec.clone(),
        reminder: needs_opt_out_reminder(&plan.tasks).then_some(OPT_OUT_REMINDER),
        rows,
        check_first,
        left_out,
        still_open,
        first_day: calendar(today, spec.horizon, &s.days).first.to_string(),
    })
}

/// The Today card: shown while this week's plan is proposed and has tasks to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Card {
    pub show: bool,
    pub count: usize,
}

pub fn card(db: &Connection, today: NaiveDate) -> Result<Card> {
    let s = Settings::read(db)?;
    if !s.on || state(db, &plan_week(today, &s.days))? != State::Proposed {
        return Ok(Card { show: false, count: 0 });
    }
    let count = live(db, today, &Spec::default(), &BTreeSet::new())?.tasks.len();
    Ok(Card { show: count > 0, count })
}

/// The "Review N tasks" button a `pr_` handle renders: N counted on the device for the model's spec.
pub fn review(db: &Connection, today: NaiveDate, spec: &Value) -> Result<Option<(String, String)>> {
    let Ok(spec) = serde_json::from_value::<Spec>(spec.clone()) else { return Ok(None) };
    let n = live(db, today, &spec, &BTreeSet::new())?.tasks.len();
    let label = if n == 1 { "Review 1 task".to_owned() } else { format!("Review {n} tasks") };
    Ok(Some((label, href(&spec))))
}

/// Where the review sheet opens for a spec: Today, with the spec in the query.
pub fn href(spec: &Spec) -> String {
    let horizon = serde_json::to_value(spec.horizon)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    let mut out = format!("/?plan={horizon}");
    if !spec.focus.is_empty() {
        out.push_str("&focus=");
        out.push_str(&spec.focus.iter().map(|p| p.name()).collect::<Vec<_>>().join(","));
    }
    if let Some(cap) = spec.daily_cap {
        out.push_str(&format!("&cap={cap}"));
    }
    out
}

/// What the page sends: the sheet's spec and the keys the user marked as asked-for contact.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetAsk {
    #[serde(default)]
    pub spec: Spec,
    #[serde(default)]
    pub asked: Vec<String>,
}

#[tauri::command]
pub async fn ai_plan_sheet(shared: App<'_>, ask: SheetAsk) -> Result<Sheet> {
    read(&shared, move |db| {
        let asked = ask.asked.into_iter().collect();
        sheet(db, crate::records::today(), &ask.spec, &asked)
    })
    .await
}

#[tauri::command]
pub async fn ai_plan_apply(shared: App<'_>, ask: SheetAsk, checked: Vec<String>) -> Result<Applied> {
    write(&shared, move |db| {
        let asked = ask.asked.into_iter().collect();
        apply(db, crate::records::today(), &ask.spec, &checked, &asked)
    })
    .await
}

#[tauri::command]
pub async fn ai_plan_dismiss(shared: App<'_>) -> Result<()> {
    write(&shared, |db| dismiss(db, crate::records::today())).await
}

#[tauri::command]
pub async fn ai_plan_card(shared: App<'_>) -> Result<Card> {
    read(&shared, |db| card(db, crate::records::today())).await
}

#[tauri::command]
pub async fn ai_plan_settings(shared: App<'_>) -> Result<Settings> {
    read(&shared, Settings::read).await
}

#[tauri::command]
pub async fn ai_plan_settings_set(shared: App<'_>, settings: Settings) -> Result<()> {
    write(&shared, move |db| settings.write(db)).await
}

#[cfg(test)]
pub(crate) mod tests;
