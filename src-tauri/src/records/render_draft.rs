//! Fills in `draft_message`'s template for each person, on the device, and runs the lint (spec §7.4,
//! §11.2). It lives outside `src/ai/` because it reads names, plans and counties, and
//! `privacy::ai_never_imports_the_renderer` keeps `src/ai/` from calling it, so a filled-in draft can't
//! reach a request body. Nura never sends a draft: the review sheet shows it, and the agent copies it.
//!
//! - **Who.** Each person goes through `contact_gate` on the draft's channel (a letter as mail) and then
//!   `oep_guard` again, so the page can't ask for a draft for someone the dialog left out.
//! - **Setup first.** A draft that needs the TPMO disclaimer or `{county}` needs each person's county,
//!   from the record or a ZIP in one county, and the agent's counts for it in Settings › Draft details.
//!   Until both are there, no draft is shown, only what to fix.
//! - **Draft details.** The agent's name, phone, email and website (`agent.*`, synced) and the TPMO counts
//!   per county (`ai_tpmo_count`, synced), with the commands Settings uses.
//! - **`{compared_plans}`.** Only for `plan_information` to the client of a stored plan comparison. Rust
//!   fills it from that comparison as a fixed table of CMS figures (`ai::compare::table`), never model text.
//!   The lint knows its plans, carriers and low-performing flags.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{Batch, counties, settings, today};
use crate::{
    ai::{
        compare,
        compliance::{Contact, Coverage, Gate, Oep, contact_gate, oep_guard},
        lint::{self, Channel, Facts, Finding, Purpose, Tpmo},
        tools::cms::{LowPerforming, low_performing_id},
    },
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
};

pub const AGENT_NAME: &str = "agent.name";
pub const AGENT_PHONE: &str = "agent.phone";
pub const AGENT_EMAIL: &str = "agent.email";
pub const AGENT_WEBSITE: &str = "agent.website";

/// What the page asks for: the dialog's included people and the model's template.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub ids: Vec<String>,
    pub channel: Channel,
    pub purpose: Purpose,
    pub template: String,
    /// The stored plan comparison `{compared_plans}` is filled from.
    #[serde(default)]
    pub comparison: Option<String>,
}

/// One person's draft, as the review sheet shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Draft {
    pub customer: String,
    /// The person's name, for the sheet's heading.
    pub name: String,
    /// The filled-in text the agent may edit. For call prep, one checklist item per line.
    pub body: String,
    /// The email's opt-out line, which the agent may edit.
    pub opt_out: Option<String>,
    /// The TPMO disclaimer, fixed.
    pub disclaimer: Option<String>,
    /// "This is marketing material…", when the draft is marketing.
    pub marketing: Option<&'static str>,
    /// Call prep's fixed checklist items.
    pub reminders: Vec<&'static str>,
    pub blocks: Vec<Finding>,
    pub flags: Vec<Finding>,
}

/// Every draft of a request, or what to fix first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drafts {
    /// "Pick a county for 2 people before drafting." and the like. While any is here, no draft is shown.
    pub setup: Vec<String>,
    pub drafts: Vec<Draft>,
    pub contract_year: u16,
}

/// What the renderer reads about one person.
struct Person {
    id: String,
    name: String,
    first: Option<String>,
    last: Option<String>,
    /// The county, when the record or its ZIP gives exactly one.
    county: Option<String>,
    /// The current plan, with its type: "Sunrise Gold (HMO)".
    plan: Option<String>,
    carrier: Option<String>,
    facts: Facts,
}

fn agent(db: &Connection) -> Result<[Option<String>; 4]> {
    let get = |k| settings::get(db, k).map(|v| v.filter(|v| !v.trim().is_empty()));
    Ok([get(AGENT_NAME)?, get(AGENT_PHONE)?, get(AGENT_EMAIL)?, get(AGENT_WEBSITE)?])
}

/// Whether both checks allow a draft for the person now.
fn allowed(db: &Connection, id: &str, channel: Channel, purpose: Purpose, day: NaiveDate) -> Result<bool> {
    let Some(contact) = Contact::read(db, id)? else { return Ok(false) };
    let intent = purpose.intent();
    if contact_gate(&contact, intent, Some(channel.contact()), None) != Gate::Allowed {
        return Ok(false);
    }
    Ok(oep_guard(day, intent, None, &Coverage::read(db, id)?) == Oep::Pass)
}

fn person(db: &Connection, id: &str, agent: &[Option<String>; 4]) -> Result<Option<Person>> {
    let found = db
        .query_row(
            "SELECT name, first_name, last_name, county_fips, zip FROM customer WHERE id = ?1 AND deleted_at IS NULL",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((name, first, last, fips, zip)) = found else { return Ok(None) };
    let county = match fips.filter(|f| counties::known(f)) {
        Some(f) => Some(f),
        None => match zip.as_deref().map(counties::candidates) {
            Some([one]) => Some((*one).to_owned()),
            _ => None,
        },
    };
    let mut stmt = db.prepare(
        "SELECT plan_name, plan_type, carrier, cms_id, plan_year FROM policy
         WHERE customer_id = ?1 AND deleted_at IS NULL AND status = 'active'
         ORDER BY effective_date DESC, created_at DESC",
    )?;
    type Held = (String, String, String, Option<String>, Option<i64>);
    let plans: Vec<Held> = stmt
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut facts = Facts {
        agent_phone: agent[1].clone(),
        agent_email: agent[2].clone(),
        agent_website: agent[3].clone(),
        ..Facts::default()
    };
    for (plan, _, carrier, cms_id, year) in &plans {
        facts.plans.push(plan.clone());
        facts.carriers.push(carrier.clone());
        let year = year.and_then(|y| u16::try_from(y).ok());
        if let (Some(cms_id), Some(year)) = (cms_id, year)
            && low_performing_id(db, year, cms_id)? == LowPerforming::Yes
        {
            facts.low_performing.push(plan.clone());
        }
    }
    let current = plans.first();
    let plan = current.map(|(name, kind, ..)| {
        if lint::has_plan_type(name) || kind.trim().is_empty() {
            name.clone()
        } else {
            format!("{name} ({kind})")
        }
    });
    let blank = |v: Option<String>| v.filter(|v| !v.trim().is_empty());
    Ok(Some(Person {
        id: id.to_owned(),
        first: blank(first),
        last: blank(last),
        name,
        county,
        plan,
        carrier: current.map(|p| p.2.clone()),
        facts,
    }))
}

/// What the lint and the disclaimer need from a comparison's table: its plans, carriers and low-performing
/// flags, and its county when the record has none.
fn with_table(p: &mut Person, table: &compare::Table) {
    p.facts.plans.extend(table.plans.iter().cloned());
    p.facts.carriers.extend(table.carriers.iter().cloned());
    p.facts.low_performing.extend(table.low_performing.iter().cloned());
    if p.county.is_none() {
        p.county = Some(table.county.clone());
    }
}

/// The table of the request's comparison. A template that asks for it needs `plan_information`.
fn table_for(
    db: &Connection,
    template: &str,
    purpose: Purpose,
    comparison: Option<&str>,
) -> Result<Option<compare::Table>> {
    if !lint::uses_compared_plans(template) {
        return Ok(None);
    }
    if purpose != Purpose::PlanInformation {
        return invalid("template", Reason::NotAllowed);
    }
    match comparison {
        Some(id) => compare::table(db, id),
        None => Ok(None),
    }
}

fn county_label(fips: &str) -> String {
    counties::find(fips).map_or_else(|| fips.to_owned(), |(county, state)| format!("{county}, {state}"))
}

/// The template filled in for one person. A placeholder with no value stays, and the lint blocks it.
fn fill(template: &str, p: &Person, agent: &[Option<String>; 4], compared: Option<&str>) -> String {
    let county = p.county.as_deref().map(county_label);
    let values: [(&str, Option<&str>); 10] = [
        ("first_name", p.first.as_deref()),
        ("last_name", p.last.as_deref()),
        ("plan_name", p.plan.as_deref()),
        ("carrier", p.carrier.as_deref()),
        ("county", county.as_deref()),
        ("agent_name", agent[0].as_deref()),
        ("agent_phone", agent[1].as_deref()),
        ("agent_email", agent[2].as_deref()),
        ("agent_website", agent[3].as_deref()),
        ("compared_plans", compared),
    ];
    // One pass over the template, so a value that holds braces, such as a name typed as "{county}", is
    // never filled in again.
    PLACEHOLDER
        .replace_all(template, |c: &regex::Captures| {
            let key = &c[1];
            values
                .iter()
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| *v)
                .map_or_else(|| c[0].to_owned(), str::to_owned)
        })
        .into_owned()
}

static PLACEHOLDER: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\{([a-z_]+)\}").unwrap());

/// Call prep is a checklist, never a script: one item per line, with list marks taken off.
fn checklist(text: &str) -> String {
    text.lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '•']).trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn tpmo(db: &Connection, fips: &str) -> Result<Option<Tpmo>> {
    Ok(db
        .query_row(
            "SELECT organizations, plans, represents_all FROM ai_tpmo_count
             WHERE county_fips = ?1 AND deleted_at IS NULL ORDER BY updated_at DESC LIMIT 1",
            [fips],
            |r| {
                Ok(Tpmo {
                    organizations: r.get(0)?,
                    plans: r.get(1)?,
                    represents_all: r.get::<_, i64>(2)? != 0,
                })
            },
        )
        .optional()?)
}

/// Why a draft can't be finished yet.
enum Missing {
    County,
    Count(String),
}

/// How a draft is made: its channel and purpose, the day, and whether the template names `{county}`.
#[derive(Debug, Clone, Copy)]
struct Kind {
    channel: Channel,
    purpose: Purpose,
    day: NaiveDate,
    uses_county: bool,
}

/// One draft from its text, with the lint, the label and the disclaimer.
fn finish(
    db: &Connection,
    p: &Person,
    kind: Kind,
    body: String,
    opt_out: Option<String>,
) -> Result<std::result::Result<Draft, Missing>> {
    let Kind { channel, purpose, day, uses_county } = kind;
    let v = lint::version(day);
    let whole = match &opt_out {
        Some(line) => format!("{body}\n{line}"),
        None => body.clone(),
    };
    let found = lint::lint(&whole, channel, purpose, day, &p.facts);
    let marketing = lint::marketing(v, purpose, &whole);
    let needs_disclaimer = channel == Channel::Email || (channel == Channel::Letter && marketing.is_some());
    if (needs_disclaimer || uses_county) && p.county.is_none() {
        return Ok(Err(Missing::County));
    }
    let disclaimer = match (&p.county, needs_disclaimer) {
        (Some(fips), true) => match tpmo(db, fips)? {
            Some(count) => lint::disclaimer(v, count),
            None => return Ok(Err(Missing::Count(fips.clone()))),
        },
        _ => None,
    };
    let name = match (&p.first, &p.last) {
        (Some(f), Some(l)) => format!("{f} {l}"),
        _ => p.name.clone(),
    };
    Ok(Ok(Draft {
        customer: p.id.clone(),
        name,
        body,
        opt_out,
        disclaimer,
        marketing,
        reminders: if channel == Channel::CallPrep { v.call_prep.to_vec() } else { vec![] },
        blocks: found.blocks,
        flags: found.flags,
    }))
}

/// Fills in and lints a draft for each person both checks allow.
pub fn render(db: &Connection, req: &Request, day: NaiveDate) -> Result<Drafts> {
    if !lint::template_ok(&req.template) {
        return invalid("template", Reason::Format);
    }
    let v = lint::version(day);
    let agent = agent(db)?;
    let uses_county = req.template.contains("{county}");
    let table = table_for(db, &req.template, req.purpose, req.comparison.as_deref())?;
    let compared = lint::uses_compared_plans(&req.template);
    let mut seen = BTreeSet::new();
    let mut drafts = vec![];
    let mut no_county = 0usize;
    let mut no_count = BTreeSet::new();
    for id in req.ids.iter().filter(|id| seen.insert(id.as_str())) {
        if !allowed(db, id, req.channel, req.purpose, day)? {
            continue;
        }
        // A comparison's table goes only to that comparison's client.
        if compared && table.as_ref().is_some_and(|t| t.customer != *id) {
            continue;
        }
        let Some(mut p) = person(db, id, &agent)? else { continue };
        if let Some(t) = &table {
            with_table(&mut p, t);
        }
        let filled = fill(&req.template, &p, &agent, table.as_ref().map(|t| t.text.as_str()));
        let body = if req.channel == Channel::CallPrep { checklist(&filled) } else { filled };
        let opt_out = (req.channel == Channel::Email).then(|| v.opt_out.to_owned());
        match finish(
            db,
            &p,
            Kind { channel: req.channel, purpose: req.purpose, day, uses_county },
            body,
            opt_out,
        )? {
            Ok(draft) => drafts.push(draft),
            Err(Missing::County) => no_county += 1,
            Err(Missing::Count(fips)) => {
                no_count.insert(county_label(&fips));
            }
        }
    }
    let mut setup = vec![];
    if no_county > 0 {
        let who = if no_county == 1 { "1 person".to_owned() } else { format!("{no_county} people") };
        setup.push(format!("Pick a county for {who} before drafting."));
    }
    for county in no_count {
        setup.push(format!("Add how many organizations you represent in {county}."));
    }
    if !setup.is_empty() {
        drafts.clear();
    }
    Ok(Drafts { setup, drafts, contract_year: v.contract_year })
}

/// One draft again after the agent edited it: the lint, the label and the disclaimer for the new text.
#[cfg(test)]
pub fn check(
    db: &Connection,
    customer: &str,
    channel: Channel,
    purpose: Purpose,
    body: &str,
    opt_out: Option<&str>,
    day: NaiveDate,
) -> Result<Draft> {
    check_for(db, customer, channel, purpose, body, opt_out, None, day)
}

/// `check` for a draft made from a plan comparison: the lint still knows the comparison's plans.
#[allow(clippy::too_many_arguments)]
pub fn check_for(
    db: &Connection,
    customer: &str,
    channel: Channel,
    purpose: Purpose,
    body: &str,
    opt_out: Option<&str>,
    comparison: Option<&str>,
    day: NaiveDate,
) -> Result<Draft> {
    if !allowed(db, customer, channel, purpose, day)? {
        return invalid("customer", Reason::NotAllowed);
    }
    let agent = agent(db)?;
    let mut p = person(db, customer, &agent)?.ok_or(AppError::NotFound)?;
    let table = match comparison {
        Some(id) => compare::table(db, id)?.filter(|t| t.customer == customer),
        None => None,
    };
    if let Some(t) = &table {
        with_table(&mut p, t);
    }
    let opt_out = (channel == Channel::Email).then(|| opt_out.unwrap_or_default().to_owned());
    match finish(db, &p, Kind { channel, purpose, day, uses_county: false }, body.to_owned(), opt_out)? {
        Ok(draft) => Ok(draft),
        Err(_) => invalid("county", Reason::Required),
    }
}

// MARK: draft details

/// One county's TPMO counts, as Settings shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CountRow {
    pub county_fips: String,
    /// "Hamilton County, OH".
    pub county: String,
    pub organizations: i64,
    pub plans: i64,
    pub represents_all: bool,
}

/// Settings › Draft details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Details {
    pub name: String,
    pub phone: String,
    pub email: String,
    pub website: String,
    pub counts: Vec<CountRow>,
}

pub fn details(db: &Connection) -> Result<Details> {
    let [name, phone, email, website] = agent(db)?.map(Option::unwrap_or_default);
    let mut stmt = db.prepare(
        "SELECT county_fips, organizations, plans, represents_all FROM ai_tpmo_count
         WHERE deleted_at IS NULL ORDER BY county_fips, updated_at DESC",
    )?;
    let mut counts: Vec<CountRow> = vec![];
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
    })?;
    for row in rows {
        let (fips, organizations, plans, all) = row?;
        if counts.iter().any(|c| c.county_fips == fips) {
            continue;
        }
        counts.push(CountRow {
            county: county_label(&fips),
            county_fips: fips,
            organizations,
            plans,
            represents_all: all != 0,
        });
    }
    Ok(Details { name, phone, email, website, counts })
}

/// The agent's own details for drafts. Synced. An empty value clears one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub name: String,
    pub phone: String,
    pub email: String,
    pub website: String,
}

pub fn set_agent(db: &Connection, given: &Agent) -> Result<()> {
    let name = given.name.trim();
    let phone = given.phone.trim();
    let email = given.email.trim();
    let website = given.website.trim();
    if name.chars().count() > 100 {
        return invalid("name", Reason::TooLong);
    }
    let mut patch = super::Row::new();
    if !phone.is_empty() {
        patch.insert("phone".into(), phone.into());
    }
    if !email.is_empty() {
        patch.insert("email".into(), email.into());
    }
    super::customers::contact(&patch)?;
    let host = lint::host(website);
    if !website.is_empty()
        && (website.len() > 200 || !host.contains('.') || host.contains(char::is_whitespace))
    {
        return invalid("website", Reason::Format);
    }
    for (key, value) in
        [(AGENT_NAME, name), (AGENT_PHONE, phone), (AGENT_EMAIL, email), (AGENT_WEBSITE, website)]
    {
        if value.is_empty() {
            settings::clear(db, key)?;
        } else {
            settings::set(db, key, value)?;
        }
    }
    Ok(())
}

/// Sets one county's counts, replacing any it had.
pub fn set_count(
    db: &mut Connection,
    county_fips: &str,
    organizations: i64,
    plans: i64,
    represents_all: bool,
) -> Result<()> {
    if !counties::known(county_fips) {
        return invalid("county_fips", Reason::NotAllowed);
    }
    if !(1..=500).contains(&organizations) {
        return invalid("organizations", Reason::Format);
    }
    if !(0..=10_000).contains(&plans) {
        return invalid("plans", Reason::Format);
    }
    let batch = Batch::begin(db, "Draft details")?;
    let ids = super::ids(&batch.tx, "ai_tpmo_count", "county_fips", county_fips)?;
    let row = crate::row! {
        "county_fips" => county_fips, "organizations" => organizations, "plans" => plans,
        "represents_all" => i64::from(represents_all),
    };
    match ids.first() {
        Some(id) => {
            batch.update("ai_tpmo_count", id, &row, None)?;
            for extra in &ids[1..] {
                batch.trash("ai_tpmo_count", extra)?;
            }
        }
        None => {
            batch.create("ai_tpmo_count", row)?;
        }
    }
    batch.commit(None).map(drop)
}

pub fn remove_count(db: &mut Connection, county_fips: &str) -> Result<()> {
    let batch = Batch::begin(db, "Draft details")?;
    batch.trash_where("ai_tpmo_count", "county_fips", county_fips)?;
    batch.commit(None).map(drop)
}

// MARK: commands

#[tauri::command]
pub async fn ai_draft_render(shared: App<'_>, request: Request) -> Result<Drafts> {
    read(&shared, move |db| render(db, &request, today())).await
}

#[tauri::command]
pub async fn ai_draft_check(
    shared: App<'_>,
    customer: String,
    channel: Channel,
    purpose: Purpose,
    body: String,
    opt_out: Option<String>,
    comparison: Option<String>,
) -> Result<Draft> {
    read(&shared, move |db| {
        check_for(db, &customer, channel, purpose, &body, opt_out.as_deref(), comparison.as_deref(), today())
    })
    .await
}

#[tauri::command]
pub async fn ai_draft_details(shared: App<'_>) -> Result<Details> {
    read(&shared, details).await
}

#[tauri::command]
pub async fn ai_draft_agent_set(shared: App<'_>, agent: Agent) -> Result<Details> {
    write(&shared, move |db| {
        set_agent(db, &agent)?;
        details(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_tpmo_set(
    shared: App<'_>,
    county_fips: String,
    organizations: i64,
    plans: i64,
    represents_all: bool,
) -> Result<Details> {
    write(&shared, move |db| {
        set_count(db, &county_fips, organizations, plans, represents_all)?;
        details(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_tpmo_remove(shared: App<'_>, county_fips: String) -> Result<Details> {
    write(&shared, move |db| {
        remove_count(db, &county_fips)?;
        details(db)
    })
    .await
}

#[cfg(test)]
mod tests;
