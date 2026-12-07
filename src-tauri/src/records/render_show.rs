//! The `show` panel (`tools.md` §5.7): renders a stored `show()` call on the device. The model got only
//! `{"status": "shown"}`; what the user sees here is read from the vault each time and never stored.
//!
//! - A set is a table: the label column, the requested columns, local sort and grouping, and every row so
//!   the page can page through them with no model call. A day-window set lists its live members.
//! - A set from `figure_set(part: counted)` on a money figure gets the display-only `adds` column.
//! - A record is a card, or one of its sections as a table.
//! - Anything that leaves the chat is a button that names its target. Following it passes `no_visit`.
//! - While the context holds untrusted public text, sensitive cells wait for a tap; "Show all columns"
//!   asks again with `reveal`.

use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{
    assistant, money,
    render_token::{self, Rec, Rendered, members, untrusted},
    rows,
};
use crate::{
    ai::{
        figures::CANT_SHOW,
        handles::{HandleError, HandleMap, Set, Target},
        wire::{Prefix, RowRef},
    },
    app::{App, read},
    error::Result,
};

/// A button that leaves the chat. The page passes `no_visit` when it follows it, so Recents skip it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Button {
    pub label: String,
    pub href: String,
    pub no_visit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Column {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub id: String,
    pub cells: Vec<Rendered>,
    pub button: Option<Button>,
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Labelled {
    pub label: String,
    pub value: Rendered,
}

/// What the panel shows for one `show()` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShowView {
    /// Every row, with the page size the call asked for. Paging is local.
    Table {
        title: String,
        columns: Vec<Column>,
        rows: Vec<Line>,
        page: usize,
        untrusted: bool,
    },
    Card {
        title: String,
        fields: Vec<Labelled>,
        button: Option<Button>,
        untrusted: bool,
    },
    Chart {
        handle: String,
    },
    Button {
        button: Button,
    },
    /// A plan comparison card (spec §7.6), by its `ai_comparison` id. The page asks `ai_comparison_card`.
    Comparison {
        id: String,
    },
    /// A client's stored comparison cards, newest first.
    Comparisons {
        title: String,
        ids: Vec<String>,
    },
    Unavailable {
        text: &'static str,
    },
}

/// How many rows a table holds at most. The page shows them a page at a time.
const MOST: usize = 1000;
const PAGE: usize = 20;

fn unavailable() -> ShowView {
    ShowView::Unavailable { text: CANT_SHOW }
}

fn words(text: &str) -> String {
    let t = text.replace(['_', '.'], " ");
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn noun(rec: Rec) -> &'static str {
    match rec {
        Rec::Customer => "profile",
        Rec::Policy => "policy",
        Rec::Task => "task",
        Rec::Activity => "activity",
        Rec::Plan => "plan",
        Rec::Event => "event",
        Rec::Document => "document",
        _ => "record",
    }
}

/// The button that opens a record's own page, named for it: "Open Mary Lopez's profile".
fn open_button(db: &Connection, conversation: &str, rec: Rec, id: &str) -> Result<Option<Button>> {
    let Some(href) = rec.href(id) else { return Ok(None) };
    let label = match (rec, label_text(db, conversation, rec, id)?) {
        (Rec::Customer, Some(name)) => format!("Open {name}'s profile"),
        (Rec::Policy, _) => "Open policy".to_owned(),
        (_, Some(name)) => format!("Open {name}"),
        (_, None) => format!("Open {}", noun(rec)),
    };
    Ok(Some(Button { label, href, no_visit: true }))
}

fn label_text(db: &Connection, conversation: &str, rec: Rec, id: &str) -> Result<Option<String>> {
    let _ = conversation;
    Ok(match render_token::record_value(db, rec, id, &[], false)? {
        Rendered::Value { text, .. } if !text.is_empty() => Some(text),
        _ => None,
    })
}

/// The pages a `page:` target opens.
fn page(target: &str) -> Option<Button> {
    let (label, href) = match target {
        "page:merge" => ("Open Merge duplicates", "/customers/merge"),
        "page:scan" => ("Open Scan a printout", "/customers/scan"),
        "page:reports/records" => ("Open Reports › Records", "/reports/records"),
        "page:settings:security" => ("Open Settings › Security", "/settings/security"),
        "page:settings:sync" => ("Open Settings › Sync", "/settings/sync"),
        "page:settings:backup" => ("Open Settings › Backup", "/settings/backup"),
        "page:settings:reminders" => ("Open Settings › Reminders", "/settings/reminders"),
        "page:settings:appearance" => ("Open Settings › Appearance", "/settings/appearance"),
        "page:settings:plan_data" => ("Open Settings › Plan data", "/settings/plan-data"),
        "page:settings:nura" => ("Open Settings › Nura assistant", "/settings/nura"),
        _ => return None,
    };
    Some(Button { label: label.to_owned(), href: href.to_owned(), no_visit: true })
}

/// The stored arguments of a `show()` call in this conversation.
fn call_args(db: &Connection, conversation: &str, call: &str) -> Result<Option<Value>> {
    for m in assistant::messages(db, conversation)? {
        for part in m.parts["parts"].as_array().into_iter().flatten() {
            if part["part"] == "call" && part["id"] == call && part["tool"] == "show" {
                return Ok(part.get("args").cloned());
            }
        }
    }
    Ok(None)
}

/// The first and last day of a stored period, as the book tools read it, on `day`.
fn span(period: &Value, day: NaiveDate) -> (NaiveDate, NaiveDate) {
    let first = |y: i64, m: u32| NaiveDate::from_ymd_opt(y as i32, m, 1).unwrap_or(day);
    let last =
        |from: NaiveDate, n: u32| from.checked_add_months(Months::new(n)).map_or(from, |d| d - Days::new(1));
    if let Some(m) = period["month"].as_str().and_then(|t| t.split_once('-')) {
        let from = first(m.0.parse().unwrap_or(0), m.1.parse().unwrap_or(1));
        return (from, last(from, 1));
    }
    if let (Some(y), Some(q)) = (period["quarter"]["year"].as_i64(), period["quarter"]["q"].as_u64()) {
        let from = first(y, (q as u32 - 1) * 3 + 1);
        return (from, last(from, 3));
    }
    if let Some(y) = period["plan_year"].as_i64() {
        let from = first(y, 1);
        return (from, last(from, 12));
    }
    (NaiveDate::from_ymd_opt(day.year(), 1, 1).unwrap_or(day), day)
}

/// What a figure set's policy adds to the figure, as the Reports page's "Adds" column shows it.
fn adds(db: &Connection, set: &Set, id: &str) -> Result<Rendered> {
    let scope: Value = set.scope.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    let today = super::today();
    let day = assistant_week(today);
    let (from, to) = span(&scope["period"], day);
    let policies = money::load_only(db, &[id.to_owned()])?;
    let total = money::commission(&policies, from, to, today);
    let text = crate::ai::figures::format_value(&Value::from(total.cents as f64 / 100.0), "dollars");
    Ok(Rendered::Value { text, source: None })
}

fn assistant_week(day: NaiveDate) -> NaiveDate {
    crate::ai::agg::week_cut(day)
}

/// A table of records: the label column, then the asked columns.
#[allow(clippy::too_many_arguments)]
fn table(
    db: &Connection,
    conversation: &str,
    title: String,
    rec: Rec,
    ids: &[String],
    args: &Value,
    figure: Option<&Set>,
    hidden: bool,
) -> Result<ShowView> {
    let asked: Vec<String> = args["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    let mut columns = vec![Column { key: String::new(), label: "Name".to_owned() }];
    columns.extend(asked.iter().map(|c| Column { key: c.clone(), label: words(c) }));
    let with_adds = figure.is_some_and(|s| s.scope.as_deref().is_some_and(|t| t.contains("\"adds\":true")));
    let group = args["group"].as_str().map(str::to_owned);
    let mut out = vec![];
    for id in ids.iter().take(MOST) {
        if render_token::is_gone(db, rec, id)? {
            continue;
        }
        let mut cells = vec![render_token::record_value(db, rec, id, &[], hidden)?];
        for c in &asked {
            cells.push(match (c.as_str(), figure) {
                ("adds", Some(set)) if with_adds => adds(db, set, id)?,
                (column, _) => {
                    let path: Vec<&str> = column.split('.').collect();
                    render_token::record_value(db, rec, id, &path, hidden)?
                }
            });
        }
        let group = match &group {
            Some(g) => {
                match render_token::record_value(db, rec, id, &g.split('.').collect::<Vec<_>>(), hidden)? {
                    Rendered::Value { text, .. } => Some(text),
                    _ => None,
                }
            }
            None => None,
        };
        out.push(Line { id: id.clone(), cells, button: open_button(db, conversation, rec, id)?, group });
    }
    if let (Some(column), Some(dir)) = (args["sort"]["column"].as_str(), args["sort"]["dir"].as_str())
        && let Some(at) = columns.iter().position(|c| c.key == column)
    {
        let text = |l: &Line| match &l.cells[at] {
            Rendered::Value { text, .. } => text.to_lowercase(),
            _ => String::new(),
        };
        out.sort_by_key(text);
        if dir == "desc" {
            out.reverse();
        }
    }
    let page = args["limit"].as_u64().map_or(PAGE, |n| n as usize);
    Ok(ShowView::Table { title, columns, rows: out, page, untrusted: hidden })
}

/// The records of one section of a record's page.
fn section_ids(db: &Connection, rec: Rec, id: &str, section: &str) -> Result<Option<(Rec, Vec<String>)>> {
    let ids = |sql: &str| -> Result<Vec<String>> {
        Ok(rows(db, sql, [id])?.into_iter().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect())
    };
    Ok(Some(match (rec, section) {
        (Rec::Customer, "policies") => {
            (Rec::Policy, ids("SELECT id FROM policy WHERE customer_id = ?1 AND deleted_at IS NULL ORDER BY effective_date DESC")?)
        }
        (Rec::Customer | Rec::Policy | Rec::Event, "tasks") => {
            let column = match rec {
                Rec::Customer => "customer_id",
                Rec::Policy => "policy_id",
                _ => "event_id",
            };
            (Rec::Task, ids(&format!("SELECT id FROM task WHERE {column} = ?1 AND deleted_at IS NULL ORDER BY due_date"))?)
        }
        (Rec::Customer | Rec::Policy | Rec::Event, "activities") => {
            let column = match rec {
                Rec::Customer => "customer_id",
                Rec::Policy => "policy_id",
                _ => "event_id",
            };
            (Rec::Activity, ids(&format!("SELECT id FROM activity WHERE {column} = ?1 AND deleted_at IS NULL ORDER BY date DESC"))?)
        }
        (Rec::Customer, "events") => (
            Rec::Event,
            ids("SELECT e.id FROM event e JOIN event_attendee a ON a.event_id = e.id
                 WHERE a.customer_id = ?1 AND a.deleted_at IS NULL AND e.deleted_at IS NULL ORDER BY e.date DESC")?,
        ),
        (Rec::Customer | Rec::Policy | Rec::Plan | Rec::Event | Rec::Task | Rec::Activity, "documents") => {
            let kind = match rec {
                Rec::Customer => "customer",
                Rec::Policy => "policy",
                Rec::Plan => "plan",
                Rec::Event => "event",
                Rec::Task => "task",
                _ => "activity",
            };
            let found = rows(
                db,
                "SELECT d.id FROM document d JOIN document_link l ON l.document_id = d.id
                 WHERE l.kind = ?1 AND l.record_id = ?2 AND l.deleted_at IS NULL AND d.deleted_at IS NULL",
                [kind, id],
            )?;
            (Rec::Document, found.into_iter().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect())
        }
        (Rec::Customer, "soa") => {
            (Rec::Soa, ids("SELECT id FROM appointment_proof WHERE customer_id = ?1 AND deleted_at IS NULL ORDER BY date DESC")?)
        }
        _ => return Ok(None),
    }))
}

/// The fields a record's card shows when the call names none.
fn card_fields(rec: Rec) -> &'static [&'static str] {
    match rec {
        Rec::Customer => &["status", "phone", "email", "address", "birth_date", "next_follow_up"],
        Rec::Policy => &["carrier", "plan_type", "status", "effective_date", "end_date", "policy_number"],
        Rec::Plan => &["carrier", "type", "year", "premium"],
        Rec::Event => &["kind", "status", "date", "start_time", "location", "registered"],
        Rec::Task => &["state", "priority", "due", "due_time"],
        Rec::Activity => &["date", "time", "type"],
        Rec::Document => &["category", "added_at"],
        _ => &[],
    }
}

fn record_view(
    db: &Connection,
    conversation: &str,
    rec: Rec,
    id: &str,
    args: &Value,
    hidden: bool,
) -> Result<ShowView> {
    if render_token::is_gone(db, rec, id)? {
        return Ok(unavailable());
    }
    let title = label_text(db, conversation, rec, id)?.unwrap_or_default();
    if rec == Rec::Customer && args["section"].as_str() == Some("comparisons") {
        let ids = assistant::comparisons_of(db, id)?;
        return Ok(ShowView::Comparisons { title: format!("{title} · Comparisons"), ids });
    }
    match args["section"].as_str() {
        None | Some("details") => {
            let asked: Vec<String> = args["columns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect();
            let names: Vec<String> = if asked.is_empty() {
                card_fields(rec).iter().map(|f| (*f).to_owned()).collect()
            } else {
                asked
            };
            let mut fields = vec![];
            for name in &names {
                let path: Vec<&str> = name.split('.').collect();
                fields.push(Labelled {
                    label: words(name),
                    value: render_token::record_value(db, rec, id, &path, hidden)?,
                });
            }
            let button = open_button(db, conversation, rec, id)?;
            Ok(ShowView::Card { title, fields, button, untrusted: hidden })
        }
        Some(section) => match section_ids(db, rec, id, section)? {
            Some((to, ids)) => {
                table(db, conversation, format!("{title} · {}", words(section)), to, &ids, args, None, hidden)
            }
            None => Ok(unavailable()),
        },
    }
}

/// Renders the `show()` call `call` of a conversation. `reveal` is "Show all columns".
pub fn show(db: &Connection, conversation: &str, call: &str, reveal: bool) -> Result<ShowView> {
    let Some(args) = call_args(db, conversation, call)? else { return Ok(unavailable()) };
    let Some(target) = args["target"].as_str() else { return Ok(unavailable()) };
    if let Some(button) = page(target) {
        return Ok(ShowView::Button { button });
    }
    let hidden = !reveal && untrusted(db, conversation)?;
    let map = HandleMap::new(conversation);
    if target.contains('#') {
        let Some((view, at)) = RowRef::parse(target) else { return Ok(unavailable()) };
        let Some(set) = set_of(db, &map, &view)? else { return Ok(unavailable()) };
        let (Some(rec), Some(id)) = (Rec::of(set.member_kind), set.members.get(at - 1)) else {
            return Ok(unavailable());
        };
        return record_view(db, conversation, rec, id, &args, hidden);
    }
    let prefix = target.split('_').next().and_then(Prefix::from_text);
    match prefix {
        Some(Prefix::Chart) => Ok(ShowView::Chart { handle: target.to_owned() }),
        // A sales-plan proposal: the button that opens the review sheet with the model's focus, horizon and
        // cap. The count is read here, on the device.
        Some(Prefix::Proposal) => {
            let spec = match map.resolve(db, target, Prefix::Proposal) {
                Ok(entry) => match entry.target {
                    Target::Proposal(spec) => spec,
                    _ => return Ok(unavailable()),
                },
                Err(HandleError::Vault(e)) => return Err(e),
                Err(_) => return Ok(unavailable()),
            };
            Ok(match crate::ai::plan::review(db, super::today(), &spec)? {
                Some((label, href)) => ShowView::Button { button: Button { label, href, no_visit: true } },
                None => unavailable(),
            })
        }
        // A plan comparison: the card, ranked and read on the device when the page shows it.
        Some(Prefix::Comparison) => Ok(match comparison_of(db, &map, target)? {
            Some(id) => ShowView::Comparison { id },
            None => unavailable(),
        }),
        Some(Prefix::Set) => {
            let Some(set) = set_of(db, &map, target)? else { return Ok(unavailable()) };
            let Some(rec) = Rec::of(set.member_kind) else { return Ok(unavailable()) };
            let ids = members(db, conversation, &set)?;
            let title = format!("{} {}", ids.len(), if ids.len() == 1 { "record" } else { "records" });
            table(db, conversation, title, rec, &ids, &args, Some(&set), hidden)
        }
        Some(p) => {
            let Some(rec) = Rec::of(p) else { return Ok(unavailable()) };
            let id = match map.resolve(db, target, p) {
                Ok(entry) => match entry.target {
                    Target::Record(id) | Target::Value(id) => id,
                    _ => return Ok(unavailable()),
                },
                Err(HandleError::Vault(e)) => return Err(e),
                Err(_) => return Ok(unavailable()),
            };
            record_view(db, conversation, rec, &id, &args, hidden)
        }
        None => Ok(unavailable()),
    }
}

/// The live `ai_comparison` row a `cmp_` handle points at.
pub fn comparison_of(db: &Connection, map: &HandleMap, handle: &str) -> Result<Option<String>> {
    match map.resolve(db, handle, Prefix::Comparison) {
        Ok(entry) => match entry.target {
            Target::Comparison(id) if assistant::comparison(db, &id)?.is_some() => Ok(Some(id)),
            _ => Ok(None),
        },
        Err(HandleError::Vault(e)) => Err(e),
        Err(_) => Ok(None),
    }
}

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

/// One `show()` call of a conversation, rendered on the device. Nothing is sent.
#[tauri::command]
pub async fn ai_show(
    shared: App<'_>,
    conversation: String,
    call: String,
    reveal: Option<bool>,
) -> Result<ShowView> {
    read(&shared, move |db| show(db, &conversation, &call, reveal.unwrap_or(false))).await
}
