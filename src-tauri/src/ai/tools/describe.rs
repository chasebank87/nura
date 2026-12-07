//! `describe` (`tools.md` §5.5): the Coarse fields of one record, with its released cells and child sets.
//! It replaces `person_brief`.
//!
//! - A person, policy, task or activity is described only when the user introduced it, or through a row
//!   of a person's own view. Missing, in Trash and not permitted all come back `unavailable`.
//! - In the restricted release config `describe(p_)` is off and answers `off_in_restricted_config`, the
//!   same every time.
//! - A meeting the user introduced that is linked to a client is a person-scoped scope: its people cells
//!   are withheld, as for a person.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use super::{
    Code, Config, Ctx, Mcp, Tool, args,
    coarse::{self, Coarse, Field, Line},
    find::{resolve_any, row_ref},
    kinds::{self, Kind, Made, Of, Recipe, Records},
    refuse, schema as s,
};
use crate::{
    ai::{
        agg::{self, Ask, Exact, K, Ledger, Link, When},
        handles::{Origin, Set, Target},
        outbound::Sent,
        wire::{EventKind, Outcome, Period, Prefix},
    },
    error::Result,
    records::assistant::Ledger as Which,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DescribeArgs {
    handle: String,
}

/// One record: its kind and id, whether the user introduced it (or a person's own view did), and whether
/// it is a person-scoped scope.
struct Subject {
    kind: Kind,
    id: String,
    handle: String,
    user: bool,
    person_scoped: bool,
}

fn subject(ctx: &Ctx, text: &str) -> std::result::Result<Subject, Code> {
    if text.contains('#') {
        let (kind, id, view) = row_ref(ctx.db(), &ctx.map, text)?;
        let own = super::rows::own_scope(&view) || view.person_scoped;
        return Ok(Subject {
            kind,
            id,
            handle: text.to_owned(),
            user: own,
            person_scoped: view.person_scoped,
        });
    }
    let entry = resolve_any(ctx, text)?;
    let kind = Kind::of_prefix(entry.handle.prefix()).ok_or(Code::InvalidInput)?;
    let id = match &entry.target {
        Target::Record(id) | Target::Value(id) => id.clone(),
        _ => return Err(Code::InvalidInput),
    };
    let person_scoped = kinds::person_scope(ctx.db(), &ctx.map, &entry).map_err(|_| Code::ToolFailed)?;
    Ok(Subject { kind, id, handle: text.to_owned(), user: entry.origin == Origin::User, person_scoped })
}

fn unavailable(ctx: &Ctx) -> Result<Sent> {
    Ok(ctx.envelope::<Option<Line>>(Outcome::Unavailable, Period::Ytd, None))
}

/// Releases one count about the record as a cell, under k and the ledger. A person-scoped subject's
/// counts are withheld.
#[allow(clippy::too_many_arguments)]
fn cell(
    ledger: &mut Ledger,
    snapshot: &str,
    subject: &Subject,
    measure: &str,
    term: &str,
    value: u64,
    people: u64,
    agent_own: bool,
) -> std::result::Result<Coarse, Code> {
    let ask = Ask {
        tool: "describe".into(),
        measure: measure.into(),
        path: String::new(),
        scope: "book".into(),
        part: "value".into(),
        unit: subject.kind.unit(),
        snapshot: snapshot.into(),
        by: vec![],
        filters: vec![],
        terms: vec![format!("{}={}", subject.kind.name(), subject.handle), term.to_owned()],
        when: When::Period(Period::Ytd),
        link: if agent_own { Link::Unlinked } else { Link::Person },
        base: if agent_own { K } else { people.max(value) },
        withheld: false,
        person_scoped: subject.person_scoped,
        has_person: false,
    };
    let exact = Exact::new(vec![], value, if agent_own { 0 } else { people });
    match agg::count(ledger, &ask, exact, |_| u64::MAX) {
        Ok((count, _)) => Ok(Coarse::Count(count)),
        Err(rejected) => Err(Code::from(rejected)),
    }
}

/// A child set of one record, such as a person's policies, scoped as the record is.
fn child(ctx: &Ctx, r: &Records, subject: &Subject, kind: Kind) -> Result<Option<Coarse>> {
    let Some(members) = kinds::related(r, kind, subject.kind, std::slice::from_ref(&subject.id)) else {
        return Ok(None);
    };
    let recipe =
        Recipe { kind, filters: vec![], of: Some(Of::One { kind: subject.kind, id: subject.id.clone() }) };
    let set = Set {
        member_kind: kind.prefix(),
        members,
        lineage: vec![],
        sort: None,
        withheld: false,
        person_scoped: subject.person_scoped,
        scope: serde_json::to_string(&Made { find: recipe }).ok(),
    };
    Ok(Some(Coarse::Handle(ctx.mint(Prefix::Set, Target::Set(set))?)))
}

fn describe(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<DescribeArgs>(input) else { return refuse(Code::InvalidInput) };
    let subject = match subject(ctx, &a.handle) {
        Ok(s) => s,
        Err(code) => return refuse(code),
    };
    if subject.kind.count_only() && subject.kind != Kind::Folder {
        return refuse(Code::InvalidInput);
    }
    let config = Config::read(ctx.db())?;
    let one_person = matches!(subject.kind, Kind::Person | Kind::Policy | Kind::Task | Kind::Activity);
    if subject.kind == Kind::Person && config.restricted {
        return refuse(Code::OffInRestrictedConfig);
    }
    if (one_person || subject.kind == Kind::Folder) && !subject.user {
        return unavailable(ctx);
    }
    let agent_own =
        matches!(subject.kind, Kind::Plan | Kind::PlanType | Kind::ActivityType | Kind::TaskGroup);
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let link = if agent_own { Link::Unlinked } else { Link::Person };
    let Some(copy) = agg::read(ctx.db(), &pin, link)? else {
        return Ok(ctx.envelope::<Option<Line>>(Outcome::Stale, Period::Ytd, None));
    };
    let day = if agent_own { pin.day } else { pin.week };
    let records = Records::read(ctx.db(), &copy, day)?;
    let Some(mut line) =
        coarse::line(ctx, &records, subject.kind, &subject.id, coarse::fields(subject.kind))?
    else {
        return unavailable(ctx);
    };
    let mut ledger = Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?;
    let mut extra: Vec<(Field, std::result::Result<Coarse, Code>)> = vec![];
    match subject.kind {
        Kind::Person => {
            if let Some(set) = child(ctx, &records, &subject, Kind::Policy)? {
                extra.push((Field::Policies, Ok(set)));
            }
        }
        Kind::Event => {
            let Some(e) = records.event(&subject.id) else { return unavailable(ctx) };
            let closed =
                matches!(e.status.as_str(), "completed" | "cancelled") || e.date.is_some_and(|d| d < day);
            let registered = e.attendees.iter().filter(|a| a.registered).count() as u64;
            let attended = e.attendees.iter().filter(|a| a.attended).count() as u64;
            let no_show = if closed {
                e.attendees.iter().filter(|a| a.registered && !a.attended).count() as u64
            } else {
                0
            };
            let meeting = e.kind == Some(EventKind::Meeting);
            for (field, term, n) in [
                (Field::Registered, "attendance=registered", registered),
                (Field::Attended, "attendance=attended", attended),
                (Field::NoShow, "attendance=no_show", no_show),
            ] {
                // A meeting's people are its customers; anyone at another event is a person all the same.
                let people =
                    if meeting { records.people_of(Kind::Event, &subject.id).len() as u64 } else { n };
                extra
                    .push((field, cell(&mut ledger, &pin.id, &subject, "attendees", term, n, people, false)));
            }
        }
        Kind::Plan => {
            let holders: BTreeSet<String> = records
                .book
                .policies
                .iter()
                .filter(|p| p.plan_id.as_deref() == Some(subject.id.as_str()))
                .filter_map(|p| p.customer.clone())
                .collect();
            let policies = records
                .book
                .policies
                .iter()
                .filter(|p| p.plan_id.as_deref() == Some(subject.id.as_str()))
                .count();
            let holders = holders.len() as u64;
            extra.push((
                Field::Policies,
                cell(
                    &mut ledger,
                    &pin.id,
                    &subject,
                    "policies",
                    "plan=policies",
                    policies as u64,
                    holders,
                    false,
                ),
            ));
        }
        Kind::PlanType => {
            let plans = records.plans.iter().filter(|p| p.plan_type == subject.id).count() as u64;
            extra.push((
                Field::Plans,
                cell(&mut ledger, &pin.id, &subject, "plans", "plan_type=plans", plans, 0, true),
            ));
        }
        Kind::TaskGroup => {
            let total =
                records.tasks.iter().filter(|t| t.group.as_deref() == Some(subject.id.as_str())).count();
            let people = records.people_of(Kind::TaskGroup, &subject.id).len() as u64;
            extra.push((
                Field::Total,
                cell(&mut ledger, &pin.id, &subject, "tasks", "group=total", total as u64, people, false),
            ));
        }
        _ => {}
    }
    for (field, value) in extra {
        match value {
            Ok(v) => line.fields.push((field, v)),
            Err(code) => return refuse(code),
        }
    }
    ledger.save(ctx.batch, Which::Conversation(&ctx.conversation))?;
    let as_of = agg::month_of(day).map_or(Period::Ytd, Period::Month);
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(line)))
}

fn describe_input() -> Value {
    s::record(&[("handle", s::pattern("^[a-z]{1,3}_[a-z2-7]{6}(#[0-9]{1,3})?$"))])
}

fn describe_output() -> Value {
    s::envelope(coarse::line_schema(false))
}

pub const DESCRIBE: Tool = Tool {
    name: "describe",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: describe_input,
    output: describe_output,
    run: describe,
};
