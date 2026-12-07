//! The narrated digest (spec §10.4). When the assistant is on, only the narrator device (`ai.narrator_device`)
//! sends one structured call for the week's digest and attaches the checked narration to its `ai_digest`
//! row with `narrated_by`. Other devices show it after sync.
//!
//! - **Input.** Each finding's released cells by finding id. No template text and no news text. Detector 11
//!   goes as its items' source, date and tags only.
//! - **Output.** Items that point at this run's finding ids and pick an action from the fixed set. Rust drops
//!   an item whose id isn't this run's or whose action its detector never allows, and from January 1 to
//!   March 31 removes outreach actions from detectors 2 and 8.
//! - **Display.** Button labels come from local templates. Headline and why go through the bare-number
//!   check, like any answer.

use std::{
    collections::BTreeSet,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Action, Finding, allows, button, county_name, ensure, on, outreach_limited, week_of};
use crate::{
    ai::{
        agg,
        figures::{self, Inline},
        outbound::{
            DigestFinding, Measure, Measured, NewsSource, Outbound, Places, Request, RuleItem, ToolSet,
            narration_schema,
        },
        prefs::NARRATOR,
        sent::Db,
        structured::{self, Env, Failed},
        tools::schema,
        transport,
        wire::{Day, Fips, Usps},
    },
    app::App,
    error::{AppError, Result},
    records::{Batch, ai_sent, assistant, settings},
};

/// One finding's narration as it is stored: checked, with its action already allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Narrated {
    pub finding_id: String,
    pub rank: u32,
    pub headline: String,
    pub why: String,
    pub action: Action,
}

/// What the narration call gets for each finding.
pub fn input(findings: &[Finding]) -> Vec<DigestFinding> {
    findings
        .iter()
        .map(|f| {
            let items = if f.detector == crate::ai::outbound::Detector::FederalRules {
                f.news.iter().filter_map(rule_item).collect()
            } else {
                vec![]
            };
            // Detector 11 goes without its count: its items are what the narrator gets.
            let cells =
                if items.is_empty() { f.released.iter().filter_map(measured).collect() } else { vec![] };
            DigestFinding { finding: f.detector, cells, items }
        })
        .collect()
}

/// One stored release, read back. A refused release, or one with no total, has nothing to send.
fn measured(release: &Value) -> Option<Measured> {
    let measure: Measure = serde_json::from_value(release.get("measure")?.clone()).ok()?;
    let data = agg::stored(release.get("data")?)?;
    Some(Measured { measure, total: data.total, groups: data.cells, unknown: data.unknown })
}

fn rule_item(news: &super::NewsRef) -> Option<RuleItem> {
    let source = match news.source.as_str() {
        "cms_newsroom" => NewsSource::CmsNewsroom,
        "federal_register" => NewsSource::FederalRegister,
        _ => return None,
    };
    Some(RuleItem {
        source,
        published: Day::parse(&news.published)?,
        tags: Places {
            states: news.states.iter().filter_map(|s| Usps::parse(s)).collect(),
            counties: news.counties.iter().filter_map(|c| Fips::parse(c)).collect(),
        },
    })
}

/// The narration the reply allows, checked against this run's findings on `day`. `None` when the reply
/// isn't the narration object at all. Each item is checked alone: one with an id that isn't this run's, a
/// second item for the same finding, or an action its detector never allows is dropped. An outreach action
/// on detector 2 or 8 from January 1 to March 31, or an action the finding can't take this week, becomes
/// `none`. Ranks are renumbered from 1 in the model's order.
pub fn check(reply: &Value, findings: &[Finding], day: NaiveDate) -> Option<Vec<Narrated>> {
    let sent = input(findings);
    let shape = narration_schema(&sent);
    let item_schema = &shape["properties"]["items"]["items"];
    let object = reply.as_object().filter(|o| o.len() == 1)?;
    let items = object.get("items")?.as_array()?;
    let mut seen = BTreeSet::new();
    let mut out: Vec<Narrated> = vec![];
    for item in items {
        if !schema::valid(item_schema, item) {
            continue;
        }
        let Ok(mut narrated) = serde_json::from_value::<Narrated>(item.clone()) else { continue };
        let Some(finding) = findings.iter().find(|f| f.id == narrated.finding_id) else { continue };
        if !seen.insert(narrated.finding_id.clone()) {
            continue;
        }
        if narrated.action != Action::None && !allows(finding.detector).contains(&narrated.action) {
            continue;
        }
        if narrated.action.outreach() && outreach_limited(finding.detector, day) {
            narrated.action = Action::None;
        }
        if narrated.action != Action::None && !finding.actions.contains(&narrated.action) {
            narrated.action = Action::None;
        }
        out.push(narrated);
    }
    out.sort_by_key(|n| n.rank);
    for (at, n) in out.iter_mut().enumerate() {
        n.rank = at as u32 + 1;
    }
    Some(out)
}

/// One narrated finding as the page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Worded {
    pub finding_id: String,
    pub rank: u32,
    /// The model's words, with any number it wrote bare labelled.
    pub headline: Vec<Inline>,
    pub why: Vec<Inline>,
    pub action: Action,
    /// From local templates. `None` for `none`.
    pub button: Option<String>,
    /// Where `compare_plans` goes on the device.
    pub link: Option<String>,
}

/// A text's runs: plain text, and each bare number with its label. Narration has no figure tokens, so
/// every number in it is unchecked.
fn runs(text: &str) -> Vec<Inline> {
    let mut out = vec![];
    let mut from = 0;
    for (start, end) in figures::bare_numbers(text) {
        if start > from {
            out.push(Inline::Text { text: text[from..start].to_owned(), bold: false });
        }
        out.push(Inline::Unchecked {
            text: text[start..end].to_owned(),
            label: figures::UNCHECKED,
            bold: false,
        });
        from = end;
    }
    if from < text.len() {
        out.push(Inline::Text { text: text[from..].to_owned(), bold: false });
    }
    out
}

/// A stored narration for the page, in rank order. Items whose finding is gone are left out.
pub fn shown(narration: &Value, findings: &[Finding]) -> Option<Vec<Worded>> {
    let items: Vec<Narrated> = serde_json::from_value(narration.get("items")?.clone()).ok()?;
    let mut out = vec![];
    for n in items {
        let Some(f) = findings.iter().find(|f| f.id == n.finding_id) else { continue };
        let compare = f.compare.as_ref().and_then(|c| Some((Fips::parse(&c.county)?, c.year)));
        let link = match n.action {
            Action::ComparePlans => {
                compare.map(|(fips, year)| format!("/plans/compare?county={fips}&year={year}"))
            }
            _ => None,
        };
        let label = match n.action {
            Action::None => None,
            Action::ComparePlans => Some(match compare {
                Some((fips, _)) => format!("Compare plans in {}", county_name(fips)),
                None => "Compare plans".to_owned(),
            }),
            action => Some(button(action, f.set.as_ref(), compare)),
        };
        out.push(Worded {
            finding_id: n.finding_id,
            rank: n.rank,
            headline: runs(&n.headline),
            why: runs(&n.why),
            action: n.action,
            button: label,
            link,
        });
    }
    out.sort_by_key(|s| s.rank);
    Some(out)
}

/// The week this device should narrate now: insights on, the assistant on, this device the narrator, and
/// a digest with findings and no narration yet.
fn due(
    db: &mut Connection,
    folder: Option<&Path>,
    today: NaiveDate,
) -> Result<Option<(String, Vec<Finding>)>> {
    ensure(db, folder, today)?;
    if !on(db)? || !crate::ai::enabled(db)? {
        return Ok(None);
    }
    let me = ai_sent::device(db)?;
    if settings::get(db, NARRATOR)?.as_deref() != Some(me.as_str()) {
        return Ok(None);
    }
    let week = week_of(agg::week_cut(today));
    let Some(stored) = assistant::digest(db, &week)? else { return Ok(None) };
    if stored.narration.is_some() {
        return Ok(None);
    }
    let findings: Vec<Finding> = serde_json::from_value(stored.findings).map_err(|_| AppError::Storage)?;
    Ok((!findings.is_empty()).then_some((week, findings)))
}

/// Sends this week's narration call when this device should, and stores what passes the checks. A reply
/// that isn't the narration object, or a body the tripwire stops, is stored as no items, so the week isn't
/// sent again; a call that failed is tried again next time. Returns whether a narration was stored.
pub fn narrate<D: Db>(env: &Env<D>, folder: Option<&Path>) -> Result<bool> {
    let Some((week, findings)) = env.db.write(|db| due(db, folder, env.today))? else { return Ok(false) };
    let sent = input(&findings);
    let Ok((routing, prices)) = structured::route(env) else { return Ok(false) };
    let reply = structured::call(env, &routing, &prices, || {
        Outbound::build(Request::DigestNarration(&sent, &routing), &ToolSet::default())
    });
    let items = match reply {
        Ok(reply) => check(&reply, &findings, env.today).unwrap_or_default(),
        // The same findings would trip the tripwire again, so the week keeps its template text.
        Err(Failed::Unreadable | Failed::Tripwire) => vec![],
        Err(_) => return Ok(false),
    };
    let narration = json!({ "items": items });
    env.db.write(|db| {
        if !(env.alive)() {
            return Err(AppError::Locked);
        }
        // Another device's narration may have synced in meanwhile. It stays.
        if assistant::digest(db, &week)?.is_none_or(|d| d.narration.is_some()) {
            return Ok(false);
        }
        let device = ai_sent::device(db)?;
        let batch = Batch::begin(db, "Nura's week")?;
        assistant::set_narration(&batch, &week, &narration, &device)?;
        batch.commit(None)?;
        Ok(true)
    })
}

/// One narration at a time, whichever window asked, so two windows never pay for the same week twice.
static NARRATING: AtomicBool = AtomicBool::new(false);

struct Narrating;

impl Narrating {
    fn take() -> Option<Self> {
        (!NARRATING.swap(true, Ordering::SeqCst)).then_some(Self)
    }
}

impl Drop for Narrating {
    fn drop(&mut self) {
        NARRATING.store(false, Ordering::SeqCst);
    }
}

/// Narrates this week's digest if this device is the narrator and it hasn't been. The page reloads the
/// digest when this returns true. A second call while one runs returns false and sends nothing.
#[tauri::command]
pub async fn insights_narrate(shared: App<'_>) -> Result<bool> {
    crate::app::blocking(&shared, |s, epoch| {
        let Some(_one) = Narrating::take() else { return Ok(false) };
        let alive = || s.epoch.load(Ordering::SeqCst) == epoch;
        let wait = |d: Duration| {
            if d > Duration::from_secs(30) {
                return false;
            }
            std::thread::sleep(d);
            true
        };
        let folder = s.vault().root().to_path_buf();
        let env = Env {
            db: s,
            transport: &transport::OpenRouter,
            catalog: &transport::CATALOG,
            today: crate::records::today(),
            now: crate::vault::attempts::now() as i64,
            alive: &alive,
            wait: &wait,
        };
        let narrated = narrate(&env, Some(&folder))?;
        // The worker seals the digest and its narration for iCloud, if sync is on.
        crate::sync::worker::poke();
        Ok(narrated)
    })
    .await
}

#[cfg(test)]
mod tests;
