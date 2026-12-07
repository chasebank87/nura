//! `ai_render_token`: fills in a token the model wrote, on the device (`tools.md` §3). It lives outside
//! `src/ai/` so it can read record values, and `privacy::ai_never_imports_the_renderer` keeps `src/ai/`
//! from calling it, so a rendered value can't reach a request body.
//!
//! - **Grammar.** `⟦h⟧` is a record's label and `⟦h.field⟧` one of its fields (§4.1). One hop of the
//!   relation table may come first (§3.2): `⟦pol_x.customer.phone⟧`; chains are refused. `⟦s_x.count⟧`,
//!   `⟦s_x#n.field⟧`, `⟦s_x.each.field⟧` and `⟦s_x.only.field⟧` read a set in its stored order. `⟦f_x⟧` and
//!   `⟦src_x⟧` go to `ai::figures`. Anything else renders "Nura can't show that", which tells the model
//!   nothing.
//! - **Every read is fresh.** The record is read again each time; a handle is not authorization. A
//!   record in Trash or missing on this device says so on screen only.
//! - **Never renderable** (§4.2): full SSN and Medicare numbers, the allowance, file contents, change
//!   images, scan text and sync payloads have no field here. Masked IDs come from `last4` only; the
//!   renderer never opens a sealed field.
//! - **Untrusted context.** While the conversation's context holds untrusted public text, sensitive
//!   fields wait for a tap.
//! - **Copy provenance.** Each value says which record and field it came from and its class, so the page
//!   can mark a copy of it (§3.4 rule 6).
//!
//! The page puts each value in a plain text node: never parsed as Markdown, never scanned for tokens.

use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{assistant, counties, rows};
use crate::{
    ai::{
        figures::{self, CANT_SHOW, Chip, Results, Shown},
        handles::{HandleError, HandleMap, Set, Target},
        tools::{app, kinds},
        wire::{Prefix, RowRef},
    },
    app::{App, blocking, read},
    error::Result,
};

/// Where a rendered value came from, so a copy of it carries a marker (`tools.md` §3.4 rule 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Provenance {
    /// The record's table: `customer`, `policy`, `task` and so on.
    pub kind: &'static str,
    pub record: String,
    pub field: String,
    /// `identifier` for a name, phone, email, address, member ID or policy number; `free_text` for notes,
    /// titles, descriptions and names of things; `other` for the rest.
    pub class: &'static str,
}

/// One value in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Piece {
    pub text: String,
    pub source: Option<Provenance>,
}

/// What a token renders as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rendered {
    /// A record's value, as plain text.
    Value {
        text: String,
        source: Option<Provenance>,
    },
    /// A masked ID: the last four, or "Not on file", and a button that opens the profile to reveal it.
    Masked {
        text: String,
        reveal: &'static str,
        href: String,
    },
    /// Values for each member of a set, at most 10, then "and N more" as a link to the list.
    List {
        items: Vec<Piece>,
        more: Option<String>,
        set: String,
    },
    /// "N records, see list", as a link to the list.
    SetLink {
        text: String,
        set: String,
    },
    /// A sensitive value that waits for a tap, while the context holds untrusted text.
    Tap {
        text: &'static str,
    },
    Figure {
        figure: Shown,
    },
    Source {
        chip: Chip,
    },
    /// The record is in Trash on this device.
    InTrash {
        text: &'static str,
    },
    /// The record isn't on this device.
    Missing {
        text: &'static str,
    },
    /// Device state that another device asked for (`tools.md` §3.6).
    Elsewhere {
        text: &'static str,
    },
    /// An unknown handle, kind, hop or field, or a field that is never shown.
    Refused {
        text: &'static str,
    },
    /// A sales-plan proposal: "Review N tasks", with N counted on the device, and where the sheet opens.
    Review {
        text: String,
        href: String,
    },
    /// A plan comparison card, by its `ai_comparison` id. The page asks `ai_comparison_card`.
    Comparison {
        id: String,
    },
}

pub const IN_TRASH: &str = "In Trash";
pub const ELSEWHERE: &str = "Shown on the device that asked";
pub const MISSING: &str = "Not on this device";
pub const TAP: &str = "Tap to show";
pub const REVEAL: &str = "Open profile to reveal";
pub const NOT_ON_FILE: &str = "Not on file";
/// How many values `.each` shows before "and N more".
pub const EACH: usize = 10;

fn refused() -> Rendered {
    Rendered::Refused { text: CANT_SHOW }
}

/// A record the renderer can read: a table and an id, or a value of the agent's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rec {
    Customer,
    Policy,
    Task,
    Activity,
    Plan,
    PlanType,
    ActivityType,
    Event,
    Folder,
    Document,
    Carrier,
    Venue,
    Zip,
    TaskGroup,
    /// A Scope of Appointment row, reached only through `⟦p_x.soa⟧`.
    Soa,
    /// An event's newest outcome, reached only through `⟦e_x.outcome⟧`. Its id is the event's.
    Outcome,
}

impl Rec {
    pub fn of(prefix: Prefix) -> Option<Rec> {
        Some(match prefix {
            Prefix::Person => Rec::Customer,
            Prefix::Policy => Rec::Policy,
            Prefix::Task => Rec::Task,
            Prefix::Activity => Rec::Activity,
            Prefix::Plan => Rec::Plan,
            Prefix::PlanType => Rec::PlanType,
            Prefix::ActivityType => Rec::ActivityType,
            Prefix::Event => Rec::Event,
            Prefix::Folder => Rec::Folder,
            Prefix::Document => Rec::Document,
            Prefix::CarrierLabel => Rec::Carrier,
            Prefix::Venue => Rec::Venue,
            Prefix::Zip => Rec::Zip,
            Prefix::TaskGroup => Rec::TaskGroup,
            _ => return None,
        })
    }

    /// The record's table, when it has its own row.
    pub fn table(self) -> Option<&'static str> {
        Some(match self {
            Rec::Customer => "customer",
            Rec::Policy => "policy",
            Rec::Task => "task",
            Rec::Activity => "activity",
            Rec::Plan => "plan",
            Rec::PlanType => "plan_type",
            Rec::ActivityType => "activity_type",
            Rec::Event => "event",
            Rec::Folder => "folder",
            Rec::Document => "document",
            Rec::Soa => "appointment_proof",
            _ => return None,
        })
    }

    /// The page a button opens for the record, when it has one.
    pub fn href(self, id: &str) -> Option<String> {
        let path = match self {
            Rec::Customer => "/customers/",
            Rec::Policy => "/policies/",
            Rec::Task => "/tasks/",
            Rec::Activity => "/activities/",
            Rec::Plan => "/plans/",
            Rec::Event => "/events/",
            Rec::Document => "/documents/",
            _ => return None,
        };
        Some(format!("{path}{id}"))
    }
}

/// The fields a token may show for each kind (`tools.md` §4.1). Anything else is refused.
pub fn fields(rec: Rec) -> &'static [&'static str] {
    match rec {
        Rec::Customer => &[
            "name",
            "first_name",
            "last_name",
            "phone",
            "email",
            "address",
            "zip",
            "county",
            "state",
            "birth_date",
            "age",
            "next_birthday",
            "age_on_birthday",
            "turns_65_on",
            "member_id",
            "join_date",
            "created_at",
            "current_coverage",
            "notes",
            "interests",
            "status",
            "status_pinned",
            "was_client",
            "had_in_force",
            "permission",
            "permission_date",
            "permission_source",
            "permission_refused",
            "channels",
            "do_not_contact",
            "next_follow_up",
            "last_contact_date",
            "review_flags",
            "ssn_masked",
            "medicare_id_masked",
        ],
        Rec::Policy => &[
            "plan_name",
            "carrier",
            "plan_type",
            "cms_id",
            "plan_year",
            "policy_number",
            "sale_date",
            "effective_date",
            "end_date",
            "status",
            "ever_active",
            "commission",
            "notes",
            "unmatched_reason",
            "review_flags",
            "created_at",
        ],
        Rec::Plan => &[
            "name",
            "carrier",
            "type",
            "year",
            "cms_id",
            "premium",
            "coverage",
            "description",
            "document_url",
            "retired_on",
            "retired_reason",
            "default_commission",
            "default_residual",
            "review_flags",
        ],
        Rec::PlanType => &["name", "description", "category", "stand_in_commission", "stand_in_residual"],
        Rec::ActivityType => &["name", "description", "icon", "color", "active"],
        Rec::Event => &[
            "name",
            "kind",
            "status",
            "date",
            "start_time",
            "end_time",
            "location",
            "description",
            "notes",
            "registration",
            "registered",
            "attended",
            "seats_left",
            "capacity",
            "cost_marketing",
            "cost_booth",
            "cost_giveaway",
            "cost_other",
            "total_cost",
            "reminder_at",
        ],
        Rec::Task => &[
            "title",
            "notes",
            "state",
            "priority",
            "purpose",
            "is_follow_up",
            "due",
            "due_time",
            "created_at",
            "completed_at",
            "reminder_at",
            "source",
        ],
        Rec::Activity => &["date", "time", "type", "notes"],
        Rec::Document => &["name", "description", "category", "added_at"],
        Rec::Folder => &["name"],
        Rec::TaskGroup => &["title", "source", "purpose"],
        Rec::Soa => &["date", "plan_types"],
        Rec::Outcome => &["prospects", "leads", "clients", "attended", "rating", "notes", "follow_up_notes"],
        Rec::Carrier | Rec::Venue | Rec::Zip => &[],
    }
}

/// Fields that wait for a tap in an untrusted context (`tools.md` §3.4 rule 9).
const SENSITIVE: &[&str] = &[
    "phone",
    "email",
    "address",
    "zip",
    "birth_date",
    "age",
    "next_birthday",
    "age_on_birthday",
    "turns_65_on",
    "member_id",
    "notes",
    "current_coverage",
    "coverage",
    "policy_number",
    "commission",
    "premium",
    "default_commission",
    "default_residual",
    "stand_in_commission",
    "stand_in_residual",
    "cost_marketing",
    "cost_booth",
    "cost_giveaway",
    "cost_other",
    "total_cost",
    "ssn_masked",
    "medicare_id_masked",
    "follow_up_notes",
    "description",
];

/// Fields that hold money, in cents.
const MONEY: &[&str] = &[
    "commission",
    "premium",
    "default_commission",
    "default_residual",
    "stand_in_commission",
    "stand_in_residual",
    "cost_marketing",
    "cost_booth",
    "cost_giveaway",
    "cost_other",
    "total_cost",
];

/// The class of a field for copy provenance.
fn class_of(rec: Rec, field: &str) -> &'static str {
    match (rec, field) {
        (
            Rec::Customer,
            "name" | "first_name" | "last_name" | "phone" | "email" | "address" | "member_id",
        ) => "identifier",
        (Rec::Policy, "policy_number") => "identifier",
        (
            _,
            "notes" | "current_coverage" | "coverage" | "description" | "unmatched_reason" | "retired_reason"
            | "follow_up_notes" | "title" | "location",
        ) => "free_text",
        (Rec::Event | Rec::Document | Rec::Folder | Rec::Plan, "name") => "free_text",
        _ => "other",
    }
}

/// Whether the conversation's context holds untrusted public text: a stored result with `"untrusted":
/// true` goes back to the model in every later request.
pub fn untrusted(db: &Connection, conversation: &str) -> Result<bool> {
    Ok(Results::of(db, conversation)?.holds_untrusted())
}

/// Whether a record is in Trash, or gone, on this device.
fn gone(db: &Connection, table: &str, id: &str) -> Result<Rendered> {
    let sql = format!("SELECT deleted_at FROM {} WHERE id = ?1", super::known(table)?);
    let found = rows(db, &sql, [id])?;
    Ok(match found.first() {
        Some(row) if !row["deleted_at"].is_null() => Rendered::InTrash { text: IN_TRASH },
        _ => Rendered::Missing { text: MISSING },
    })
}

fn row_of(db: &Connection, table: &str, id: &str) -> Result<Option<crate::records::Row>> {
    let sql = format!("SELECT * FROM {} WHERE id = ?1 AND deleted_at IS NULL", super::known(table)?);
    Ok(rows(db, &sql, [id])?.into_iter().next())
}

fn one(db: &Connection, sql: &str, id: &str) -> Result<Option<crate::records::Row>> {
    Ok(rows(db, sql, [id])?.into_iter().next())
}

/// A cents amount as dollars.
fn dollars(cents: i64) -> String {
    figures::format_value(&Value::from(cents as f64 / 100.0), "dollars")
}

fn plain(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(t) if t.is_empty() => None,
        Value::String(t) => Some(t.clone()),
        Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.to_owned()),
        other => Some(other.to_string()),
    }
}

fn yes_no(value: &Value) -> String {
    if value == 1 || value == true { "Yes" } else { "No" }.to_owned()
}

fn words(text: &str) -> String {
    let t = text.replace('_', " ");
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn age_on(birth: NaiveDate, day: NaiveDate) -> u32 {
    day.years_since(birth).unwrap_or(0)
}

fn next_birthday(birth: NaiveDate, day: NaiveDate) -> Option<NaiveDate> {
    (0..=366)
        .map(|n| day + chrono::Days::new(n))
        .find(|d| d.month() == birth.month() && d.day() == birth.day())
}

/// A record's label: its name, title or the value it stands for.
fn label(db: &Connection, rec: Rec, id: &str) -> Result<Option<(String, &'static str)>> {
    let text = |row: Option<crate::records::Row>, column: &str| row.and_then(|r| plain(&r[column]));
    Ok(match rec {
        Rec::Customer => text(row_of(db, "customer", id)?, "name").map(|t| (t, "name")),
        Rec::Policy => text(row_of(db, "policy", id)?, "plan_name").map(|t| (t, "plan_name")),
        Rec::Plan | Rec::PlanType | Rec::ActivityType | Rec::Event | Rec::Folder | Rec::Document => {
            text(row_of(db, rec.table().unwrap_or("customer"), id)?, "name").map(|t| (t, "name"))
        }
        Rec::Task => text(row_of(db, "task", id)?, "title").map(|t| (t, "title")),
        Rec::Activity => {
            let row = one(
                db,
                "SELECT t.name || ', ' || a.date AS label FROM activity a JOIN activity_type t ON t.id = a.type_id
                 WHERE a.id = ?1 AND a.deleted_at IS NULL",
                id,
            )?;
            text(row, "label").map(|t| (t, "label"))
        }
        Rec::Carrier | Rec::Zip => Some((id.to_owned(), "label")),
        Rec::Venue => {
            let all =
                rows(db, "SELECT location FROM event WHERE location IS NOT NULL AND deleted_at IS NULL", [])?;
            all.iter()
                .filter_map(|r| r["location"].as_str())
                .find(|l| kinds::venue_key(l) == id)
                .map(|l| (l.to_owned(), "location"))
        }
        Rec::TaskGroup => group_tasks(db, id)?.first().and_then(|t| plain(&t["title"])).map(|t| (t, "title")),
        Rec::Soa => text(row_of(db, "appointment_proof", id)?, "date")
            .map(|d| (format!("Scope of Appointment, {d}"), "date")),
        Rec::Outcome => newest_outcome(db, id)?.map(|_| ("Outcome".to_owned(), "label")),
    })
}

/// The open and closed tasks of a task group, by its key.
fn group_tasks(db: &Connection, key: &str) -> Result<Vec<crate::records::Row>> {
    let all = rows(
        db,
        "SELECT id, title, source_kind, source_ref, purpose FROM task WHERE source_kind IS NOT NULL AND deleted_at IS NULL",
        [],
    )?;
    Ok(all
        .into_iter()
        .filter(|t| {
            let text = |c: &str| t[c].as_str().unwrap_or_default().to_owned();
            kinds::group_key(&text("source_kind"), &text("source_ref"), &text("purpose")) == key
        })
        .collect())
}

fn newest_outcome(db: &Connection, event: &str) -> Result<Option<crate::records::Row>> {
    one(
        db,
        "SELECT * FROM event_outcome WHERE event_id = ?1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1",
        event,
    )
}

/// One field of one record. `None` for a field the kind doesn't have or never shows.
fn field(db: &Connection, rec: Rec, id: &str, name: &str) -> Result<Option<Rendered>> {
    if !fields(rec).contains(&name) {
        return Ok(None);
    }
    let source = |text: String| Rendered::Value {
        text,
        source: Some(Provenance {
            kind: rec.table().unwrap_or("value"),
            record: id.to_owned(),
            field: name.to_owned(),
            class: class_of(rec, name),
        }),
    };
    let day = super::today();
    let table = match rec {
        Rec::Outcome => None,
        other => other.table(),
    };
    let row = match (rec, table) {
        (Rec::Outcome, _) => newest_outcome(db, id)?,
        (_, Some(t)) => row_of(db, t, id)?,
        _ => None,
    };
    let Some(row) = row else { return Ok(Some(Rendered::Value { text: String::new(), source: None })) };
    let get = |c: &str| row.get(c).cloned().unwrap_or(Value::Null);
    let text = match (rec, name) {
        (_, n) if MONEY.contains(&n) && n != "total_cost" => get(n).as_i64().map(dollars),
        (Rec::Event, "total_cost") => {
            let all: i64 = ["cost_marketing", "cost_booth", "cost_giveaway", "cost_other"]
                .iter()
                .filter_map(|c| get(c).as_i64())
                .sum();
            Some(dollars(all))
        }
        (Rec::Customer, "first_name" | "last_name") => {
            plain(&get(name)).or_else(|| {
                let full = get("name").as_str().unwrap_or_default().to_owned();
                let mut parts = full.split_whitespace();
                match name {
                    "first_name" => parts.next().map(str::to_owned),
                    _ => parts.last().map(str::to_owned),
                }
            })
        }
        (Rec::Customer, "county") => get("county_fips").as_str().and_then(counties::find).map(|(c, _)| c.to_owned()),
        (Rec::Customer, "state") => get("county_fips").as_str().and_then(counties::find).map(|(_, s)| s.to_owned()),
        (Rec::Customer, "age" | "next_birthday" | "age_on_birthday" | "turns_65_on") => {
            let Some(birth) = get("birth_date").as_str().and_then(super::parse_date) else { return Ok(Some(source(String::new()))) };
            match name {
                "age" => Some(age_on(birth, day).to_string()),
                "next_birthday" => next_birthday(birth, day).map(|d| d.to_string()),
                "age_on_birthday" => next_birthday(birth, day).map(|d| age_on(birth, d).to_string()),
                _ => birth.with_year(birth.year() + 65).map(|d| d.to_string()),
            }
        }
        (Rec::Customer, "channels") => {
            let list: Vec<String> = serde_json::from_value(get("permission_channels")).ok()
                .or_else(|| get("permission_channels").as_str().and_then(|t| serde_json::from_str(t).ok()))
                .unwrap_or_default();
            Some(list.iter().map(|c| words(c)).collect::<Vec<_>>().join(", "))
        }
        (Rec::Customer, "interests") => {
            let names = rows(
                db,
                "SELECT t.name FROM customer_interest i JOIN plan_type t ON t.id = i.plan_type_id
                 WHERE i.customer_id = ?1 AND i.deleted_at IS NULL ORDER BY t.name",
                [id],
            )?;
            Some(names.iter().filter_map(|r| r["name"].as_str()).collect::<Vec<_>>().join(", "))
        }
        (Rec::Customer, "last_contact_date") => one(
            db,
            "SELECT max(date) AS d FROM activity WHERE customer_id = ?1 AND deleted_at IS NULL",
            id,
        )?
        .and_then(|r| plain(&r["d"])),
        (Rec::Customer, "next_follow_up") => one(
            db,
            "SELECT min(due_date) AS d FROM task WHERE customer_id = ?1 AND state = 'open' AND is_follow_up = 1
             AND deleted_at IS NULL",
            id,
        )?
        .and_then(|r| plain(&r["d"])),
        (Rec::Customer, "ssn_masked" | "medicare_id_masked") => {
            // Only the last four, from the plain column; the sealed value is never opened here.
            let which = if name == "ssn_masked" { "ssn" } else { "medicare_id" };
            let found = rows(db, "SELECT last4 FROM protected WHERE customer_id = ?1 AND field = ?2", [id, which])?;
            let text = match found.first().and_then(|r| r["last4"].as_str()) {
                Some(last4) if name == "ssn_masked" => format!("•••-••-{last4}"),
                Some(last4) => format!("•••••••{last4}"),
                None => NOT_ON_FILE.to_owned(),
            };
            let href = rec.href(id).unwrap_or_default();
            return Ok(Some(Rendered::Masked { text, reveal: REVEAL, href }));
        }
        (Rec::Customer | Rec::Policy | Rec::Plan, "review_flags") => {
            let marks: Vec<String> = get("review").as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
            Some(marks.iter().map(|m| words(m)).collect::<Vec<_>>().join(", "))
        }
        (Rec::Customer, "was_client" | "had_in_force" | "do_not_contact" | "status_pinned" | "permission_refused")
        | (Rec::Policy, "ever_active")
        | (Rec::Task, "is_follow_up")
        | (Rec::ActivityType, "active") => Some(yes_no(&get(name))),
        (Rec::Customer | Rec::Policy | Rec::Task, "created_at") | (Rec::Task, "completed_at") => get(name)
            .as_i64()
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
            .map(|at| at.with_timezone(&chrono::Local).date_naive().to_string()),
        (Rec::Customer | Rec::Policy | Rec::Task | Rec::Event | Rec::Plan, "status" | "state" | "priority" | "purpose" | "kind" | "permission") => {
            get(name).as_str().map(words)
        }
        (Rec::Plan, "type") => one(db, "SELECT t.name FROM plan p JOIN plan_type t ON t.id = p.plan_type_id WHERE p.id = ?1", id)?
            .and_then(|r| plain(&r["name"])),
        (Rec::Plan, "year") => plain(&get("plan_year")),
        (Rec::Plan, "cms_id") => {
            let parts: Vec<String> = ["cms_contract", "cms_plan", "cms_segment"].iter().filter_map(|c| plain(&get(c))).collect();
            (!parts.is_empty()).then(|| parts.join("-"))
        }
        (Rec::PlanType, "category") => {
            let name = get("name").as_str().unwrap_or_default().to_owned();
            Some(kinds::plan_category_word(&name).to_uppercase())
        }
        (Rec::Event, "registration") => Some(yes_no(&get("registration"))),
        (Rec::Event, "registered" | "attended" | "seats_left") => {
            let counts = one(
                db,
                "SELECT sum(registered) AS registered, sum(CASE WHEN attended = 1 THEN 1 ELSE 0 END) AS attended
                 FROM event_attendee WHERE event_id = ?1 AND deleted_at IS NULL",
                id,
            )?;
            let n = |c: &str| counts.as_ref().and_then(|r| r[c].as_i64()).unwrap_or(0);
            match name {
                "seats_left" => get("capacity").as_i64().map(|cap| (cap - n("registered")).max(0).to_string()),
                other => Some(n(other).to_string()),
            }
        }
        (Rec::Event | Rec::Task, "reminder_at") => {
            let kind = if rec == Rec::Event { "event" } else { "task" };
            crate::reminders::next_for(db, kind, id)?.map(|at| at.format("%Y-%m-%d %H:%M").to_string())
        }
        (Rec::Task, "due") => plain(&get("due_date")),
        (Rec::Task, "source") => get("source_kind").as_str().map(words),
        (Rec::Activity, "type") => one(db, "SELECT t.name FROM activity a JOIN activity_type t ON t.id = a.type_id WHERE a.id = ?1", id)?
            .and_then(|r| plain(&r["name"])),
        (Rec::Document, "added_at") => get("created_at")
            .as_i64()
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
            .map(|at| at.with_timezone(&chrono::Local).date_naive().to_string()),
        (Rec::TaskGroup, f) => {
            let tasks = group_tasks(db, id)?;
            tasks.first().and_then(|t| match f {
                "title" => plain(&t["title"]),
                "source" => t["source_kind"].as_str().map(words),
                _ => t["purpose"].as_str().map(words),
            })
        }
        (Rec::Soa, "plan_types") => {
            let ids: Vec<String> = get("plan_type_ids").as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
            let mut names = vec![];
            for t in ids {
                names.extend(one(db, "SELECT name FROM plan_type WHERE id = ?1", &t)?.and_then(|r| plain(&r["name"])));
            }
            Some(names.join(", "))
        }
        (_, n) => plain(&get(n)),
    };
    Ok(Some(source(text.unwrap_or_default())))
}

/// The records one hop away (`tools.md` §3.2). `None` for a hop the kind doesn't have.
fn hop(db: &Connection, rec: Rec, id: &str, name: &str) -> Result<Option<(Rec, Vec<String>)>> {
    let ids = |sql: &str| -> Result<Vec<String>> {
        Ok(rows(db, sql, [id])?.into_iter().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect())
    };
    let column = |table: &str, column: &str| -> Result<Vec<String>> {
        Ok(row_of(db, table, id)?.and_then(|r| r[column].as_str().map(str::to_owned)).into_iter().collect())
    };
    Ok(Some(match (rec, name) {
        (Rec::Customer, "policies") => (
            Rec::Policy,
            ids("SELECT id FROM policy WHERE customer_id = ?1 AND deleted_at IS NULL
                 ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'pending' THEN 1 ELSE 2 END, effective_date DESC")?,
        ),
        (Rec::Customer, "last_activity") => (
            Rec::Activity,
            ids("SELECT id FROM activity WHERE customer_id = ?1 AND deleted_at IS NULL
                 ORDER BY date DESC, coalesce(time, '') DESC LIMIT 1")?,
        ),
        (Rec::Customer, "next_task") => (
            Rec::Task,
            ids("SELECT id FROM task WHERE customer_id = ?1 AND state = 'open' AND deleted_at IS NULL
                 ORDER BY due_date, coalesce(due_time, '') LIMIT 1")?,
        ),
        (Rec::Customer, "soa") => (
            Rec::Soa,
            ids("SELECT id FROM appointment_proof WHERE customer_id = ?1 AND deleted_at IS NULL
                 ORDER BY date DESC LIMIT 1")?,
        ),
        (Rec::Policy, "customer") => (Rec::Customer, column("policy", "customer_id")?),
        (Rec::Policy, "plan") => (Rec::Plan, column("policy", "plan_id")?),
        (Rec::Policy, "primary_event") => (
            Rec::Event,
            ids("SELECT event_id AS id FROM event_policy WHERE policy_id = ?1 AND is_primary = 1 AND deleted_at IS NULL")?,
        ),
        (Rec::Task | Rec::Activity, "customer") => (Rec::Customer, column(rec.table().unwrap_or("task"), "customer_id")?),
        (Rec::Task | Rec::Activity, "event") => (Rec::Event, column(rec.table().unwrap_or("task"), "event_id")?),
        (Rec::Task | Rec::Activity, "policy") => (Rec::Policy, column(rec.table().unwrap_or("task"), "policy_id")?),
        (Rec::Task, "from_activity") => (
            Rec::Activity,
            ids("SELECT source_ref AS id FROM task WHERE id = ?1 AND source_kind = 'activity'")?,
        ),
        (Rec::Activity, "follow_up") => (
            Rec::Task,
            ids("SELECT id FROM task WHERE source_kind = 'activity' AND source_ref = ?1 AND deleted_at IS NULL LIMIT 1")?,
        ),
        (Rec::Event, "outcome") => (Rec::Outcome, vec![id.to_owned()]),
        (Rec::Soa, "document") => (Rec::Document, column("appointment_proof", "document_id")?),
        (Rec::Document, "folder") => (Rec::Folder, column("document", "folder_id")?),
        _ => return Ok(None),
    }))
}

/// The value of a field or label on one record, with Trash and gone said on screen only.
fn shown(db: &Connection, rec: Rec, id: &str, name: Option<&str>, untrusted: bool) -> Result<Rendered> {
    if let Some(table) = rec.table().filter(|_| rec != Rec::Outcome)
        && row_of(db, table, id)?.is_none()
    {
        return gone(db, table, id);
    }
    if rec == Rec::Outcome && newest_outcome(db, id)?.is_none() {
        return Ok(Rendered::Missing { text: MISSING });
    }
    match name {
        None => Ok(match label(db, rec, id)? {
            Some((text, column)) => Rendered::Value {
                text,
                source: Some(Provenance {
                    kind: rec.table().unwrap_or("value"),
                    record: id.to_owned(),
                    field: column.to_owned(),
                    class: class_of(rec, column),
                }),
            },
            None => refused(),
        }),
        Some(f) if untrusted && SENSITIVE.contains(&f) => {
            Ok(if fields(rec).contains(&f) { Rendered::Tap { text: TAP } } else { refused() })
        }
        Some(f) => Ok(field(db, rec, id, f)?.unwrap_or_else(refused)),
    }
}

/// Renders one record with the rest of the token: nothing, a field, a hop, or a hop and a field.
fn record(db: &Connection, rec: Rec, id: &str, rest: &[&str], untrusted: bool) -> Result<Rendered> {
    match rest {
        [] => shown(db, rec, id, None, untrusted),
        [name] if fields(rec).contains(name) => shown(db, rec, id, Some(name), untrusted),
        [name] | [name, _] => {
            let Some((to, ids)) = hop(db, rec, id, name)? else { return Ok(refused()) };
            let field = rest.get(1).copied();
            if field.is_some_and(|f| !fields(to).contains(&f)) {
                return Ok(refused());
            }
            if rec == Rec::Customer && *name == "policies" {
                let mut items = vec![];
                for p in &ids {
                    if let Some(piece) = piece(db, to, p, field, untrusted)? {
                        items.push(piece);
                    }
                }
                return Ok(list(items, ids.len(), None));
            }
            match ids.first() {
                Some(target) => shown(db, to, target, field, untrusted),
                None => Ok(Rendered::Value { text: "None".into(), source: None }),
            }
        }
        _ => Ok(refused()),
    }
}

/// A record's label, field or one-hop value, for the `show` panel's cells.
pub fn record_value(db: &Connection, rec: Rec, id: &str, rest: &[&str], untrusted: bool) -> Result<Rendered> {
    record(db, rec, id, rest, untrusted)
}

/// Whether a record is in Trash or gone on this device.
pub fn is_gone(db: &Connection, rec: Rec, id: &str) -> Result<bool> {
    Ok(match rec.table() {
        Some(_) if rec == Rec::Outcome => newest_outcome(db, id)?.is_none(),
        Some(table) => row_of(db, table, id)?.is_none(),
        None => false,
    })
}

/// One member's value in a list. `None` for a member that is gone.
fn piece(db: &Connection, rec: Rec, id: &str, field: Option<&str>, untrusted: bool) -> Result<Option<Piece>> {
    Ok(match shown(db, rec, id, field, untrusted)? {
        Rendered::Value { text, source } => Some(Piece { text, source }),
        Rendered::Masked { text, .. } => Some(Piece { text, source: None }),
        Rendered::Tap { text } => Some(Piece { text: text.to_owned(), source: None }),
        Rendered::Refused { text } => Some(Piece { text: text.to_owned(), source: None }),
        _ => None,
    })
}

fn list(items: Vec<Piece>, total: usize, set: Option<String>) -> Rendered {
    let more = (total > EACH).then(|| format!("and {} more", total - EACH));
    Rendered::List { items: items.into_iter().take(EACH).collect(), more, set: set.unwrap_or_default() }
}

/// A set of this conversation, by handle.
fn set_of(db: &Connection, map: &HandleMap, handle: &str) -> Result<Option<Set>> {
    match map.resolve(db, handle, Prefix::Set) {
        Ok(entry) => Ok(match entry.target {
            Target::Set(set) => Some(set),
            _ => None,
        }),
        Err(HandleError::Vault(e)) => Err(e),
        Err(_) => Ok(None),
    }
}

/// A set's members in display order: live for a day-window set, frozen otherwise, then by the stored sort
/// key. A name sort is done here, on the device, since the tool never read names.
pub fn members(db: &Connection, conversation: &str, set: &Set) -> Result<Vec<String>> {
    let mut members = if kinds::day_window(set) {
        kinds::live_members(db, conversation, set)?.unwrap_or_else(|| set.members.clone())
    } else {
        set.members.clone()
    };
    if set.sort.as_deref() == Some("last_name") && set.member_kind == Prefix::Person {
        let mut named: Vec<(String, String)> = vec![];
        for id in members {
            let name = row_of(db, "customer", &id)?
                .map(|r| {
                    let last = r["last_name"].as_str().map(str::to_owned);
                    last.unwrap_or_else(|| {
                        r["name"]
                            .as_str()
                            .unwrap_or_default()
                            .split_whitespace()
                            .last()
                            .unwrap_or_default()
                            .to_owned()
                    })
                })
                .unwrap_or_default();
            named.push((name.to_lowercase(), id));
        }
        named.sort();
        members = named.into_iter().map(|(_, id)| id).collect();
    }
    Ok(members)
}

/// The record kind a set's members are.
fn member_rec(set: &Set) -> Option<Rec> {
    Rec::of(set.member_kind)
}

/// Renders a set token: `.count`, `#n`, `.each` or `.only`, with what follows.
fn set_token(db: &Connection, conversation: &str, parts: &[&str], untrusted: bool) -> Result<Rendered> {
    let map = HandleMap::new(conversation);
    let head = parts[0];
    if head.contains('#') {
        let Some((view, at)) = RowRef::parse(head) else { return Ok(refused()) };
        let Some(set) = set_of(db, &map, &view)? else { return Ok(refused()) };
        let order = members(db, conversation, &set)?;
        let (Some(rec), Some(id)) = (member_rec(&set), order.get(at - 1)) else { return Ok(refused()) };
        return record(db, rec, id, &parts[1..], untrusted);
    }
    let Some(set) = set_of(db, &map, head)? else { return Ok(refused()) };
    let order = members(db, conversation, &set)?;
    match parts.get(1).copied() {
        Some("count") if parts.len() == 2 => {
            let live = match member_rec(&set).and_then(Rec::table) {
                Some(table) => {
                    let mut n = 0;
                    for id in &order {
                        n += usize::from(assistant::is_live(db, table, id)?);
                    }
                    n
                }
                None => order.len(),
            };
            Ok(Rendered::Value { text: live.to_string(), source: None })
        }
        Some(which @ ("each" | "only")) if parts.len() <= 4 => {
            let Some(rec) = member_rec(&set) else { return Ok(refused()) };
            let rest = &parts[2..];
            let mut items = vec![];
            for id in &order {
                let one = record(db, rec, id, rest, untrusted)?;
                match one {
                    Rendered::Value { text, source } => items.push(Piece { text, source }),
                    Rendered::Tap { text } => items.push(Piece { text: text.to_owned(), source: None }),
                    Rendered::Masked { text, .. } => items.push(Piece { text, source: None }),
                    Rendered::Refused { .. } => return Ok(refused()),
                    _ => {}
                }
            }
            if which == "each" {
                let total = items.len();
                return Ok(list(items, total, Some(head.to_owned())));
            }
            Ok(match items.len() {
                0 => Rendered::Value { text: "None".into(), source: None },
                1 => {
                    let Piece { text, source } = items.remove(0);
                    Rendered::Value { text, source }
                }
                n => Rendered::SetLink { text: format!("{n} records, see list"), set: head.to_owned() },
            })
        }
        _ => Ok(refused()),
    }
}

/// Renders one token, written as it appears inside the brackets.
#[cfg(test)]
pub fn render(db: &Connection, conversation: &str, token: &str) -> Result<Rendered> {
    render_with(db, conversation, token, false)
}

/// Renders one token. `reveal` is the user's tap on a value that waits in an untrusted context.
pub fn render_with(db: &Connection, conversation: &str, token: &str, reveal: bool) -> Result<Rendered> {
    let parts: Vec<&str> = token.split('.').collect();
    let head = parts[0];
    let prefix = head.split(['_', '#']).next().unwrap_or_default();
    match prefix {
        "f" if parts.len() == 1 || (parts.len() == 2 && parts[1] == "live") => {
            let results = Results::of(db, conversation)?;
            return Ok(match figures::figure(db, conversation, head, &results)? {
                Some(figure) => Rendered::Figure { figure },
                None => refused(),
            });
        }
        "src" if parts.len() == 1 => {
            return Ok(match figures::source(db, conversation, head)? {
                Some(chip) => Rendered::Source { chip },
                None => refused(),
            });
        }
        _ => {}
    }
    if prefix == "pr" {
        return proposal(db, conversation, &parts);
    }
    if prefix == "cmp" {
        let [head] = parts[..] else { return Ok(refused()) };
        return Ok(match super::render_show::comparison_of(db, &HandleMap::new(conversation), head)? {
            Some(id) => Rendered::Comparison { id },
            None => refused(),
        });
    }
    let untrusted = !reveal && untrusted(db, conversation)?;
    if prefix == "s" {
        return set_token(db, conversation, &parts, untrusted);
    }
    let Some(kind) = Prefix::from_text(prefix).filter(|p| !Prefix::MEMBERS_ONLY.contains(p)) else {
        return Ok(refused());
    };
    let Some(rec) = Rec::of(kind) else { return Ok(refused()) };
    let map = HandleMap::new(conversation);
    let entry = match map.resolve(db, head, kind) {
        Ok(entry) => entry,
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(refused()),
    };
    let id = match &entry.target {
        Target::Record(id) | Target::Value(id) => id.clone(),
        _ => return Ok(refused()),
    };
    record(db, rec, &id, &parts[1..], untrusted)
}

/// `⟦pr_x⟧`: the "Review N tasks" button of a sales-plan proposal (spec §7.5). The model never sees N.
fn proposal(db: &Connection, conversation: &str, parts: &[&str]) -> Result<Rendered> {
    let [head] = parts else { return Ok(refused()) };
    let map = HandleMap::new(conversation);
    let spec = match map.resolve(db, head, Prefix::Proposal) {
        Ok(entry) => match entry.target {
            Target::Proposal(spec) => spec,
            _ => return Ok(refused()),
        },
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(refused()),
    };
    Ok(match crate::ai::plan::review(db, super::today(), &spec)? {
        Some((text, href)) => Rendered::Review { text, href },
        None => refused(),
    })
}

/// `⟦app.topic.field⟧`: this device's state, with no handle (`tools.md` §3.5). It renders on the device
/// whose call asked for that topic, and says so on any other. A topic no call of the conversation asked
/// for renders "Nura can't show that". Only exact values the page already shows come back: times, the
/// folder path, queue sizes and file counts.
pub fn app_token(
    db: &Connection,
    conversation: &str,
    token: &str,
    device: &dyn app::Device,
) -> Result<Rendered> {
    let parts: Vec<&str> = token.split('.').collect();
    let [_, topic, field] = parts[..] else { return Ok(refused()) };
    let Some((tool, named)) = app::asked_by(topic) else { return Ok(refused()) };
    let mut askers: Vec<String> = vec![];
    for m in assistant::messages(db, conversation)?.into_iter().filter(|m| m.role == "tool") {
        for part in m.parts["parts"].as_array().into_iter().flatten() {
            let topic_matches = named.is_none_or(|t| part["result"]["data"]["topic"] == t.name());
            if part["part"] == "result"
                && part["tool"] == tool
                && topic_matches
                && part["result"]["status"] == "ok"
            {
                askers.push(part["device"].as_str().unwrap_or_default().to_owned());
            }
        }
    }
    if askers.is_empty() {
        return Ok(refused());
    }
    if !askers.contains(&super::ai_sent::device(db)?) {
        return Ok(Rendered::Elsewhere { text: ELSEWHERE });
    }
    Ok(match app::display(db, device, topic, field)? {
        Some(text) => Rendered::Value { text, source: None },
        None => refused(),
    })
}

/// Renders one token of a conversation for the chat panel. `reveal` is a tap on a value that waits.
#[tauri::command]
pub async fn ai_render_token(
    shared: App<'_>,
    conversation: String,
    token: String,
    reveal: Option<bool>,
) -> Result<Rendered> {
    if token.starts_with("app.") {
        // The device is read in blocking work, and the disk before the vault is taken.
        return blocking(&shared, move |s, _| {
            let device = app::Live::of(s);
            app::Device::warm(&device, app::Needs::of_token(token.split('.').nth(1).unwrap_or_default()));
            app_token(s.vault().require_open()?, &conversation, &token, &device)
        })
        .await;
    }
    read(&shared, move |db| render_with(db, &conversation, &token, reveal.unwrap_or(false))).await
}

// MARK: show

/// One member of a set, as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub id: String,
    pub label: String,
}

/// A set's frozen members with their names. Members gone or in Trash on this device are left out and
/// counted, so the list says how many it can't show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Members {
    /// `customer`, `policy`, `task` or `event`.
    pub kind: &'static str,
    pub members: Vec<Member>,
    pub gone: usize,
}

/// The record table a set's members are in, for the kinds the panel can list.
fn member_table(kind: Prefix) -> Option<&'static str> {
    Some(match kind {
        Prefix::Person => "customer",
        Prefix::Policy => "policy",
        Prefix::Task => "task",
        Prefix::Event => "event",
        _ => return None,
    })
}

/// The members of an `s_` handle of this conversation, read live, in the set's own order. `None` for a
/// handle that isn't a set here, or a kind the panel can't list yet.
pub fn set_members(db: &Connection, conversation: &str, handle: &str) -> Result<Option<Members>> {
    let map = HandleMap::new(conversation);
    let entry = match map.resolve(db, handle, Prefix::Set) {
        Ok(entry) => entry,
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    let Target::Set(set) = entry.target else { return Ok(None) };
    let Some(kind) = member_table(set.member_kind) else { return Ok(None) };
    let order = members(db, conversation, &set)?;
    let found = assistant::labels(db, kind, &order)?;
    let gone = order.len() - found.len();
    let members = found.into_iter().map(|(id, label)| Member { id, label }).collect();
    Ok(Some(Members { kind, members, gone }))
}

/// One row of a chart: what the group is, and its exact value.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bar {
    pub label: String,
    pub value: f64,
    pub text: String,
}

/// One release in a chart.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Series {
    pub measure: String,
    pub bars: Vec<Bar>,
    pub unknown: Option<Bar>,
    pub total: Option<Bar>,
}

/// A chart's exact figures, labelled for the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartView {
    pub caption: String,
    pub as_of: String,
    pub series: Vec<Series>,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A group's value on one dimension, in words: a county's name, a month, or the value with spaces.
fn dim_label(name: &str, value: &Value) -> String {
    let text = match value {
        Value::String(t) => t.clone(),
        other => other.to_string(),
    };
    match name {
        "county" => counties::find(&text).map_or(text, |(county, state)| format!("{county}, {state}")),
        "month" => {
            let words = text.split_once('-').and_then(|(y, m)| {
                let m: usize = m.parse().ok()?;
                Some(format!("{} {y}", MONTHS.get(m.checked_sub(1)?)?))
            });
            words.unwrap_or(text)
        }
        _ => text.replace('_', " "),
    }
}

fn bar(label: String, value: &Value) -> Option<Bar> {
    let n = value.as_f64()?;
    Some(Bar { label, value: n, text: figures::format_value(value, "count") })
}

/// The exact figures of a `ch_` handle of this conversation. `None` for one that isn't a chart here.
pub fn chart_view(db: &Connection, conversation: &str, handle: &str) -> Result<Option<ChartView>> {
    let map = HandleMap::new(conversation);
    let entry = match map.resolve(db, handle, Prefix::Chart) {
        Ok(entry) => entry,
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    let Target::Chart { figures, as_of } = entry.target else { return Ok(None) };
    Ok(Some(chart_of(&figures, as_of)))
}

/// A chart's exact figures, labelled for the page: a chart in a conversation, or a saved insight's copy.
pub fn chart_of(figures: &Value, as_of: String) -> ChartView {
    let mut series = vec![];
    for release in figures["releases"].as_array().into_iter().flatten() {
        let data = &release["figures"];
        let mut bars = vec![];
        for cell in data["cells"].as_array().into_iter().flatten() {
            let label = cell["at"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .flat_map(|dim| dim.iter().map(|(name, value)| dim_label(name, value)))
                .collect::<Vec<_>>()
                .join(", ");
            bars.extend(bar(if label.is_empty() { "All".into() } else { label }, &cell["value"]));
        }
        series.push(Series {
            measure: release["measure"].as_str().unwrap_or_default().replace('_', " "),
            bars,
            unknown: bar("Unknown".into(), &data["unknown"]),
            total: bar("Total".into(), &data["total"]),
        });
    }
    let caption = figures["caption"].as_str().unwrap_or(crate::ai::agg::CAPTION).to_owned();
    ChartView { caption, as_of, series }
}

/// The copies of the charts a saved insight keeps, labelled for the Insights page. They outlive the
/// conversation they came from.
pub fn insight_charts(db: &Connection, insight: &str) -> Result<Vec<ChartView>> {
    let copies = assistant::insight_charts(db, insight)?;
    Ok(copies
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| chart_of(&c["figures"], c["as_of"].as_str().unwrap_or_default().to_owned()))
        .collect())
}

/// The names of records the redactor offered as a chip or prompt, so the user can pick one. `customer`,
/// `policy`, `task` or `event`. Shown on the device only.
#[tauri::command]
pub async fn ai_labels(shared: App<'_>, kind: String, ids: Vec<String>) -> Result<Vec<Member>> {
    read(&shared, move |db| {
        let found = assistant::labels(db, &kind, &ids)?;
        Ok(found.into_iter().map(|(id, label)| Member { id, label }).collect())
    })
    .await
}

/// The members of a set in the chat panel. Names stay on the device.
#[tauri::command]
pub async fn ai_show_set(shared: App<'_>, conversation: String, handle: String) -> Result<Option<Members>> {
    read(&shared, move |db| set_members(db, &conversation, &handle)).await
}

/// A chart's exact figures in the chat panel, with its table view.
#[tauri::command]
pub async fn ai_insight_charts(shared: App<'_>, insight: String) -> Result<Vec<ChartView>> {
    read(&shared, move |db| insight_charts(db, &insight)).await
}

#[tauri::command]
pub async fn ai_show_chart(
    shared: App<'_>,
    conversation: String,
    handle: String,
) -> Result<Option<ChartView>> {
    read(&shared, move |db| chart_view(db, &conversation, &handle)).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        ai::handles::Minter,
        records::{Batch, assistant},
        row,
        vault::db::memory,
    };

    fn setup() -> (Connection, String, String) {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let who = batch
            .create(
                "customer",
                row! {
                    "first_name" => "Synthetic", "last_name" => "Lopez", "phone" => "555-0142",
                    "email" => "synthetic@example.com", "address" => "1 ⟦p_aaaaaa.phone⟧ Way", "notes" => "Private note",
                },
            )
            .unwrap();
        let talk = assistant::start(&batch, false).unwrap();
        let handle = HandleMap::new(&talk)
            .mint(&batch, Minter::Chip, Prefix::Person, Target::Record(who.clone()))
            .unwrap()
            .to_string();
        batch.commit(None).unwrap();
        (db, talk, handle)
    }

    #[test]
    fn a_person_token_renders_its_name_and_listed_fields() {
        let (db, talk, p) = setup();
        let text = |token: &str| match render(&db, &talk, token).unwrap() {
            Rendered::Value { text, .. } => text,
            other => panic!("{token}: {other:?}"),
        };
        assert_eq!(text(&p), "Synthetic Lopez");
        assert_eq!(text(&format!("{p}.first_name")), "Synthetic");
        assert_eq!(text(&format!("{p}.last_name")), "Lopez");
        assert_eq!(text(&format!("{p}.phone")), "555-0142");
        assert_eq!(text(&format!("{p}.email")), "synthetic@example.com");
        // A value is plain text: a token inside it is just characters.
        assert_eq!(text(&format!("{p}.address")), "1 ⟦p_aaaaaa.phone⟧ Way");
    }

    #[test]
    fn other_fields_kinds_and_handles_render_the_placeholder() {
        let (db, talk, p) = setup();
        let refused = Rendered::Refused { text: CANT_SHOW };
        for token in [
            format!("{p}.ssn"),
            format!("{p}.medicare_id"),
            format!("{p}.policies.allowance"),
            format!("{p}.customer.phone"),
            "p_zzzzzz".into(),
            "p_zzzzzz.phone".into(),
            "pol_zzzzzz".into(),
            "f_zzzzzz".into(),
            "src_zzzzzz".into(),
            "nonsense".into(),
        ] {
            assert_eq!(render(&db, &talk, &token).unwrap(), refused, "{token}");
        }
        // A handle of another conversation is unknown here.
        let mut db = db;
        let batch = Batch::begin(&mut db, "Other").unwrap();
        let other = assistant::start(&batch, false).unwrap();
        batch.commit(None).unwrap();
        assert_eq!(render(&db, &other, &p).unwrap(), refused);
    }

    #[test]
    fn her_number_renders_on_the_device_and_no_request_held_it() {
        use crate::ai::agent::{
            Message, View,
            tests::{Room, scripted},
        };
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        batch
            .create(
                "customer",
                row! { "first_name" => "Synthetic", "last_name" => "Lopez", "phone" => "555-0142" },
            )
            .unwrap();
        batch.commit(None).unwrap();
        let room = Room::new(db);
        let t = scripted(&["phone_answer"]);
        let msg =
            Message { text: "What's Synthetic Lopez's number?".into(), confirm: true, ..Message::default() };
        let (talk, _) = room.ask_with(&t, msg, &|_| {});
        let View { messages, .. } = room.view(&talk);
        let answer = &messages.last().unwrap().blocks;
        let token = answer
            .iter()
            .find_map(|b| match b {
                figures::Block::Paragraph { spans } => spans.iter().find_map(|s| match s {
                    figures::Inline::Token { token, .. } => Some(token.clone()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("the answer keeps the token");
        assert!(token.starts_with("p_") && token.ends_with(".phone"), "{token}");
        let db = room.db.lock().unwrap();
        let Rendered::Value { text, source } = render(&db, &talk, &token).unwrap() else { panic!() };
        assert_eq!(text, "555-0142");
        assert_eq!(source.map(|s| (s.field, s.class)), Some(("phone".to_owned(), "identifier")));
        // The phone was never in a request, nor is it in what the conversation stores.
        let chats = t.chats();
        assert_eq!(chats.len(), 1);
        for body in &chats {
            let text = body.to_string();
            assert!(!text.contains("0142") && !text.contains("Lopez"), "{text}");
        }
        for row in crate::records::ai_sent::list(&db, false, 10, 0).unwrap() {
            let body = crate::records::ai_sent::body(&db, row.id).unwrap().unwrap_or_default();
            assert!(!body.contains("0142"));
        }
        let stored = assistant::messages(&db, &talk).unwrap();
        assert!(stored.iter().all(|m| !m.parts.to_string().contains("0142")));
    }

    #[test]
    fn a_record_in_trash_says_so_and_shows_no_value() {
        let (db, talk, p) = setup();
        db.execute("UPDATE customer SET deleted_at = 1", []).unwrap();
        assert_eq!(render(&db, &talk, &format!("{p}.phone")).unwrap(), Rendered::InTrash { text: IN_TRASH });
        db.execute("DELETE FROM customer", []).unwrap();
        assert_eq!(render(&db, &talk, &p).unwrap(), Rendered::Missing { text: MISSING });
        assert_eq!(json!(Rendered::Missing { text: MISSING }), json!({ "kind": "missing", "text": MISSING }));
    }

    #[test]
    fn a_set_lists_its_frozen_members_by_name_and_a_chart_its_exact_figures() {
        use crate::ai::handles::{Minter, Set};
        let (mut db, talk, _) = setup();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let other =
            batch.create("customer", row! { "first_name" => "Invented", "last_name" => "Adeyemi" }).unwrap();
        let first =
            rows(&batch.tx, "SELECT id FROM customer WHERE last_name = 'Lopez'", []).unwrap()[0]["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let map = HandleMap::new(&talk);
        let set = Set {
            member_kind: Prefix::Person,
            members: vec![other.clone(), first.clone(), "gone-id".into()],
            lineage: vec!["t65_in=within_months:3".into()],
            sort: None,
            withheld: false,
            person_scoped: false,
            scope: None,
        };
        let s = map.mint(&batch, Minter::Tool, Prefix::Set, Target::Set(set)).unwrap().to_string();
        let figures = json!({ "caption": crate::ai::agg::CAPTION, "releases": [{
            "measure": "customers", "part": "count",
            "figures": { "cells": [
                { "at": [{ "county": "39061" }, { "month": "2027-01" }], "value": 4 },
                { "at": [{ "plan_category": "mapd" }], "value": 12 }
            ], "unknown": 1, "total": 17 }
        }]});
        let target = Target::Chart { figures, as_of: "2026-11-30".into() };
        let ch = map.mint(&batch, Minter::Tool, Prefix::Chart, target).unwrap().to_string();
        batch.commit(None).unwrap();

        let listed = set_members(&db, &talk, &s).unwrap().unwrap();
        assert_eq!(listed.kind, "customer");
        let names: Vec<&str> = listed.members.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(names, ["Invented Adeyemi", "Synthetic Lopez"], "in the set's own order");
        assert_eq!(listed.gone, 1);
        assert_eq!(set_members(&db, &talk, "s_zzzzzz").unwrap(), None);
        assert_eq!(set_members(&db, &talk, &ch).unwrap(), None, "a chart isn't a set");

        let chart = chart_view(&db, &talk, &ch).unwrap().unwrap();
        assert_eq!(chart.caption, crate::ai::agg::CAPTION);
        assert_eq!(chart.as_of, "2026-11-30");
        let bars: Vec<(&str, &str)> =
            chart.series[0].bars.iter().map(|b| (b.label.as_str(), b.text.as_str())).collect();
        assert_eq!(bars, [("Hamilton County, OH, January 2027", "4"), ("mapd", "12")]);
        assert_eq!(chart.series[0].total.as_ref().map(|b| b.value), Some(17.0));
        assert_eq!(chart.series[0].unknown.as_ref().map(|b| b.value), Some(1.0));
        assert_eq!(chart_view(&db, &talk, &s).unwrap(), None);
    }
}

/// Ticket 22: every kind, one-hop relations, list tokens, masked IDs, the untrusted view and copy provenance.
#[cfg(test)]
mod display {
    use serde_json::json;

    use super::*;
    use crate::{
        ai::handles::{Minter, Set},
        records::{Batch, assistant, render_show},
        row,
        vault::db::memory,
    };

    struct Vault {
        db: Connection,
        talk: String,
        task: String,
        person: String,
        set: String,
    }

    /// A client with a policy that has an allowance, a task on the policy, a note that holds a token, and
    /// a set of 14 more people.
    fn vault() -> Vault {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let who = batch
            .create(
                "customer",
                row! { "name" => "Synthetic Lopez", "phone" => "555-0142", "notes" => "Call about ⟦p_y2zzzz.ssn_masked⟧ later", "member_id" => "MEMBER7" },
            )
            .unwrap();
        let pol = batch
            .create(
                "policy",
                row! { "customer_id" => who.clone(), "plan_name" => "Synthetic Gold", "plan_type" => "Medicare Advantage", "carrier" => "Example Health", "policy_number" => "PN-1" },
            )
            .unwrap();
        let task = batch
            .create(
                "task",
                row! { "title" => "Synthetic call", "due_date" => "2026-12-01", "policy_id" => pol },
            )
            .unwrap();
        let mut more = vec![];
        for i in 0..14 {
            more.push(
                batch
                    .create(
                        "customer",
                        row! { "name" => format!("Invented P{i:02}"), "phone" => format!("555-02{i:02}") },
                    )
                    .unwrap(),
            );
        }
        let talk = assistant::start(&batch, false).unwrap();
        let map = HandleMap::new(&talk);
        let person = map.mint(&batch, Minter::Chip, Prefix::Person, Target::Record(who)).unwrap().to_string();
        let task = map.mint(&batch, Minter::Chip, Prefix::Task, Target::Record(task)).unwrap().to_string();
        let set = Set {
            member_kind: Prefix::Person,
            members: more,
            lineage: vec!["status=lead".into()],
            sort: None,
            withheld: false,
            person_scoped: false,
            scope: None,
        };
        let set = map.mint(&batch, Minter::Tool, Prefix::Set, Target::Set(set)).unwrap().to_string();
        batch.commit(None).unwrap();
        Vault { db, talk, task, person, set }
    }

    fn text(r: Rendered) -> String {
        match r {
            Rendered::Value { text, .. } => text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_chain_and_a_field_that_is_never_shown_render_the_placeholder() {
        let v = vault();
        let refused = Rendered::Refused { text: CANT_SHOW };
        let t = &v.task;
        assert_eq!(render(&v.db, &v.talk, &format!("{t}.policy.customer.phone")).unwrap(), refused);
        assert_eq!(render(&v.db, &v.talk, &format!("{t}.policy.allowance")).unwrap(), refused);
        // One hop works.
        assert_eq!(text(render(&v.db, &v.talk, &format!("{t}.policy.policy_number")).unwrap()), "PN-1");
        let p = &v.person;
        assert_eq!(
            text(render(&v.db, &v.talk, &format!("{p}.policies.policy_number")).unwrap().into_list()),
            "PN-1"
        );
    }

    impl Rendered {
        fn into_list(self) -> Rendered {
            match self {
                Rendered::List { items, .. } => Rendered::Value {
                    text: items.iter().map(|i| i.text.clone()).collect::<Vec<_>>().join(", "),
                    source: None,
                },
                other => other,
            }
        }
    }

    #[test]
    fn a_note_that_holds_a_token_renders_as_those_characters() {
        let v = vault();
        assert_eq!(
            text(render(&v.db, &v.talk, &format!("{}.notes", v.person)).unwrap()),
            "Call about ⟦p_y2zzzz.ssn_masked⟧ later"
        );
    }

    #[test]
    fn each_shows_ten_then_and_n_more_and_only_says_how_many() {
        let v = vault();
        let Rendered::List { items, more, set } =
            render(&v.db, &v.talk, &format!("{}.each.name", v.set)).unwrap()
        else {
            panic!()
        };
        assert_eq!(items.len(), 10);
        assert_eq!(more.as_deref(), Some("and 4 more"));
        assert_eq!(set, v.set);
        assert_eq!(items[0].source.as_ref().map(|s| s.class), Some("identifier"));
        assert_eq!(
            render(&v.db, &v.talk, &format!("{}.only.name", v.set)).unwrap(),
            Rendered::SetLink { text: "14 records, see list".into(), set: v.set.clone() }
        );
        assert_eq!(text(render(&v.db, &v.talk, &format!("{}.count", v.set)).unwrap()), "14");
        assert_eq!(text(render(&v.db, &v.talk, &format!("{}#2.phone", v.set)).unwrap()), "555-0201");
        assert_eq!(
            render(&v.db, &v.talk, &format!("{}#15.phone", v.set)).unwrap(),
            Rendered::Refused { text: CANT_SHOW }
        );
    }

    #[test]
    fn masked_ids_come_from_the_last_four_with_a_button_and_never_open_a_sealed_field() {
        let v = vault();
        v.db.execute(
            "INSERT INTO protected (customer_id, field, sealed, last4, match_tag) SELECT id, 'ssn', x'00', '1234', x'00' FROM customer WHERE name = 'Synthetic Lopez'",
            [],
        )
        .unwrap();
        let Rendered::Masked { text, reveal, href } =
            render(&v.db, &v.talk, &format!("{}.ssn_masked", v.person)).unwrap()
        else {
            panic!()
        };
        assert_eq!((text.as_str(), reveal), ("•••-••-1234", REVEAL));
        assert!(href.starts_with("/customers/"));
        let Rendered::Masked { text, .. } =
            render(&v.db, &v.talk, &format!("{}.medicare_id_masked", v.person)).unwrap()
        else {
            panic!()
        };
        assert_eq!(text, NOT_ON_FILE);
        for file in ["src/records/render_token.rs", "src/records/render_show.rs"] {
            let code = std::fs::read_to_string(file).unwrap();
            let code = &code[..code.find("#[cfg(test)]").unwrap_or(code.len())];
            for word in ["protected::open", "protected::release", "release_field", "Sealer"] {
                assert!(!code.contains(word), "{file} names {word}");
            }
        }
    }

    #[test]
    fn with_news_in_the_context_sensitive_fields_wait_for_a_tap() {
        let v = vault();
        let mut db = v.db;
        let batch = Batch::begin(&mut db, "Nura").unwrap();
        let news = json!({ "status": "ok", "data": { "summary": { "text": "Synthetic headline", "untrusted": true } } });
        let parts = json!({ "seq": 1, "turn": "t", "parts": [{ "part": "result", "id": "call-news", "tool": "market_news", "result": news }] });
        assistant::add_message(&batch, &v.talk, assistant::Role::Tool, &parts, None).unwrap();
        let call = json!({ "seq": 2, "turn": "t", "parts": [{ "part": "call", "id": "call-show", "tool": "show", "args": { "target": v.set, "columns": ["phone"], "limit": 20 } }] });
        assistant::add_message(&batch, &v.talk, assistant::Role::Assistant, &call, None).unwrap();
        batch.commit(None).unwrap();
        assert_eq!(
            render(&db, &v.talk, &format!("{}.phone", v.person)).unwrap(),
            Rendered::Tap { text: TAP }
        );
        assert_eq!(text(render(&db, &v.talk, &v.person).unwrap()), "Synthetic Lopez", "labels still show");
        assert_eq!(
            text(render_with(&db, &v.talk, &format!("{}.phone", v.person), true).unwrap()),
            "555-0142"
        );
        let render_show::ShowView::Table { rows, untrusted, .. } =
            render_show::show(&db, &v.talk, "call-show", false).unwrap()
        else {
            panic!()
        };
        assert!(untrusted);
        assert!(rows.iter().all(|r| r.cells[1] == Rendered::Tap { text: TAP }));
        let render_show::ShowView::Table { rows, .. } =
            render_show::show(&db, &v.talk, "call-show", true).unwrap()
        else {
            panic!()
        };
        assert!(matches!(&rows[0].cells[1], Rendered::Value { text, .. } if text.starts_with("555-02")));
    }

    #[test]
    fn a_table_of_45_pages_locally_at_20_and_its_buttons_name_the_target() {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let members: Vec<String> = (0..45)
            .map(|i| batch.create("customer", row! { "name" => format!("Invented Q{i:02}") }).unwrap())
            .collect();
        let talk = assistant::start(&batch, false).unwrap();
        let set = Set {
            member_kind: Prefix::Person,
            members,
            lineage: vec![],
            sort: Some("last_name".into()),
            withheld: false,
            person_scoped: false,
            scope: None,
        };
        let s = HandleMap::new(&talk)
            .mint(&batch, Minter::Tool, Prefix::Set, Target::Set(set))
            .unwrap()
            .to_string();
        let call = json!({ "seq": 1, "turn": "t", "parts": [{ "part": "call", "id": "call-1", "tool": "show", "args": { "target": s, "limit": 20 } }] });
        assistant::add_message(&batch, &talk, assistant::Role::Assistant, &call, None).unwrap();
        let page = json!({ "seq": 2, "turn": "t", "parts": [{ "part": "call", "id": "call-2", "tool": "show", "args": { "target": "page:settings:sync" } }] });
        assistant::add_message(&batch, &talk, assistant::Role::Assistant, &page, None).unwrap();
        batch.commit(None).unwrap();
        let render_show::ShowView::Table { rows, page, .. } =
            render_show::show(&db, &talk, "call-1", false).unwrap()
        else {
            panic!()
        };
        assert_eq!((rows.len(), page, rows.len().div_ceil(page)), (45, 20, 3));
        let b = rows[0].button.as_ref().unwrap();
        assert_eq!((b.label.as_str(), b.no_visit), ("Open Invented Q00's profile", true));
        let render_show::ShowView::Button { button } =
            render_show::show(&db, &talk, "call-2", false).unwrap()
        else {
            panic!()
        };
        assert_eq!((button.label.as_str(), button.href.as_str()), ("Open Settings › Sync", "/settings/sync"));
    }

    #[test]
    fn a_day_window_set_shows_its_live_members_while_the_model_count_stays_withheld() {
        let mut db = memory();
        let today = super::super::today().to_string();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let talk = assistant::start(&batch, false).unwrap();
        batch.commit(None).unwrap();
        // The set was made on an earlier day with no task due; today one is.
        let recipe = json!({ "find": { "kind": "task", "where": [{ "due": "today" }], "of": null } });
        let set = Set {
            member_kind: Prefix::Task,
            members: vec![],
            lineage: vec!["due=today".into()],
            sort: None,
            withheld: true,
            person_scoped: false,
            scope: Some(recipe.to_string()),
        };
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let s = HandleMap::new(&talk)
            .mint(&batch, Minter::Tool, Prefix::Set, Target::Set(set))
            .unwrap()
            .to_string();
        batch.create("task", row! { "title" => "Synthetic today", "due_date" => today }).unwrap();
        batch.commit(None).unwrap();
        assert_eq!(text(render(&db, &talk, &format!("{s}.count")).unwrap()), "1");
        assert_eq!(text(render(&db, &talk, &format!("{s}.only.title")).unwrap()), "Synthetic today");
    }

    #[test]
    fn a_saved_insights_chart_copies_render_without_their_conversation() {
        let mut db = memory();
        let figures = json!({ "releases": [{ "measure": "customers", "figures": {
            "cells": [{ "at": [{ "status": "lead" }], "value": 14 }], "total": 14
        } }] });
        let charts = json!([{ "figures": figures, "as_of": "2026-11" }]);
        let saved =
            assistant::save_insight(&mut db, "Leads are up", "More leads.", &json!([]), &charts).unwrap();
        let shown = insight_charts(&db, &saved.id.unwrap()).unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].as_of, "2026-11");
        assert_eq!(shown[0].series[0].bars[0].label, "lead");
        assert_eq!(shown[0].series[0].total.as_ref().unwrap().value, 14.0);
    }
}
