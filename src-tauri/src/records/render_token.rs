//! `ai_render_token`: fills in a token the model wrote, on the device (`tools.md` §3.4). It lives outside
//! `src/ai/` so it can read record values, and `privacy::ai_never_imports_the_renderer` keeps `src/ai/`
//! from calling it, so a rendered value can't reach a request body.
//!
//! - `⟦p_x⟧` is the person's name; `⟦p_x.field⟧` is one of `first_name`, `last_name`, `phone`, `email` or
//!   `address`. The record is read again each time: a handle is not authorization. Ticket 22 adds the
//!   other kinds, relations, list tokens and copy provenance.
//! - `⟦f_x⟧` and `⟦src_x⟧` go to `ai::figures`, which reads the stored results.
//! - Anything else renders "Nura can't show that", which tells the model nothing.
//! - `ai_show_set` lists the frozen members of an `s_` with their names, and `ai_show_chart` the exact
//!   figures of a `ch_`, for the `show` panel. Ticket 22 adds paging, sections and the untrusted view.
//!
//! The page puts each value in a plain text node: never parsed as Markdown, never scanned for tokens.

use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{assistant, counties, rows};
use crate::{
    ai::{
        figures::{self, CANT_SHOW, Chip, Results, Shown},
        handles::{HandleError, HandleMap, Target},
        wire::Prefix,
    },
    app::{App, read},
    error::Result,
};

/// Fields of a person a token may show.
const PERSON_FIELDS: &[&str] = &["first_name", "last_name", "phone", "email", "address"];

/// What a token renders as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rendered {
    /// A record's value, as plain text.
    Value {
        text: String,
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
    /// An unknown handle, kind or field, or a field that is never shown.
    Refused {
        text: &'static str,
    },
}

pub const IN_TRASH: &str = "In Trash";
pub const MISSING: &str = "Not on this device";

fn refused() -> Rendered {
    Rendered::Refused { text: CANT_SHOW }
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

/// Renders one token, written as it appears inside the brackets.
pub fn render(db: &Connection, conversation: &str, token: &str) -> Result<Rendered> {
    let mut steps = token.split('.');
    let head = steps.next().unwrap_or_default();
    let field = steps.next();
    let deeper = steps.next().is_some();
    match head.split_once('_').map(|(p, _)| p) {
        Some("f") if field.is_none() || field == Some("live") => {
            let results = Results::of(db, conversation)?;
            return Ok(match figures::figure(db, conversation, head, &results)? {
                Some(figure) => Rendered::Figure { figure },
                None => refused(),
            });
        }
        Some("src") if field.is_none() => {
            return Ok(match figures::source(db, conversation, head)? {
                Some(chip) => Rendered::Source { chip },
                None => refused(),
            });
        }
        Some("p") if !deeper => {}
        _ => return Ok(refused()),
    }
    let column = match field {
        None => "name",
        Some(f) if PERSON_FIELDS.contains(&f) => f,
        Some(_) => return Ok(refused()),
    };
    let map = HandleMap::new(conversation);
    let entry = match map.resolve(db, head, Prefix::Person) {
        Ok(entry) => entry,
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(refused()),
    };
    let Target::Record(id) = &entry.target else { return Ok(refused()) };
    match map.recheck(db, &entry) {
        Ok(_) => {}
        Err(HandleError::Unavailable) => return gone(db, "customer", id),
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(refused()),
    }
    let sql = format!("SELECT {column} FROM customer WHERE id = ?1 AND deleted_at IS NULL");
    let found = rows(db, &sql, [id])?;
    Ok(match found.first().map(|r| &r[column]) {
        Some(Value::String(text)) => Rendered::Value { text: text.clone() },
        Some(_) => Rendered::Value { text: String::new() },
        None => gone(db, "customer", id)?,
    })
}

/// Renders one token of a conversation for the chat panel.
#[tauri::command]
pub async fn ai_render_token(shared: App<'_>, conversation: String, token: String) -> Result<Rendered> {
    read(&shared, move |db| render(db, &conversation, &token)).await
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
    let found = assistant::labels(db, kind, &set.members)?;
    let gone = set.members.len() - found.len();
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
    Ok(Some(ChartView { caption, as_of, series }))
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
            Rendered::Value { text } => text,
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
            format!("{p}.notes"),
            format!("{p}.ssn"),
            format!("{p}.policies.policy_number"),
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
        assert_eq!(render(&db, &talk, &token).unwrap(), Rendered::Value { text: "555-0142".into() });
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
