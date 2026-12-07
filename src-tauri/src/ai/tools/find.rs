//! `find` (`tools.md` §5.1, §5.3): selects records of one kind and returns a frozen set handle and its
//! count. The model never learns who is in the set; it shows them with `show()` and list tokens.
//!
//! The count goes through the release rules: k on distinct customers, the complement rule over the
//! flattened lineage, the ledger, small bases, ZIPs, day windows, person-scoped ancestry, scoped filters
//! and one-record counts. Whatever the members, the result has one shape: only the `count` differs, and a
//! withheld or one-record count is the same text for an empty set and a full one.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use super::{
    Code, Config, Ctx, Mcp, Tool, args,
    coarse::{self, SORT_KEYS},
    kinds::{self, Filter, Kind, Made, Of, Recipe, Records},
    refuse, schema as s,
};
use crate::{
    ai::{
        agg::{self, Ask, Bucket, Count, Exact, K, Ledger, Link, When},
        handles::{Entry, HandleError, HandleMap, Set, Target},
        outbound::Sent,
        wire::{Handle, Outcome, Period, Prefix, RowRef, wire_types},
    },
    error::Result,
    records::assistant::Ledger as Which,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindArgs {
    kind: String,
    #[serde(default, rename = "where")]
    filters: Vec<Value>,
    of: Option<String>,
    sort: Option<String>,
}

/// A set's count as the model sees it: a released cell, `withheld`, or for a one-record scope in the full
/// config the `describe` bucket.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tally {
    Count(Count),
    Bucket(Bucket),
}

impl Serialize for Tally {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Tally::Count(c) => c.serialize(s),
            Tally::Bucket(b) => b.serialize(s),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub set: Handle,
    pub count: Tally,
}

wire_types!(Tally, Found);

/// What `of:` names.
pub(in crate::ai) enum Scope {
    /// One record: a handle of the conversation.
    One { kind: Kind, id: String, entry: Entry },
    /// A set.
    Set { kind: Kind, set: Set },
    /// A row of a `rows()` view: one record, scoped as the view was.
    Row { kind: Kind, id: String, view: Set },
}

impl Scope {
    pub fn kind(&self) -> Kind {
        match self {
            Scope::One { kind, .. } | Scope::Set { kind, .. } | Scope::Row { kind, .. } => *kind,
        }
    }

    /// The lineage it brings: a set's, never a single record's (`tools.md` §5.3 item 1).
    fn lineage(&self) -> Vec<String> {
        match self {
            Scope::Set { set, .. } => set.lineage.clone(),
            _ => vec![],
        }
    }

    fn of(&self) -> Option<Of> {
        Some(match self {
            Scope::One { kind, id, .. } | Scope::Row { kind, id, .. } => {
                Of::One { kind: *kind, id: id.clone() }
            }
            Scope::Set { set, .. } => Recipe::of_parent(set)?,
        })
    }
}

fn handle_code(error: HandleError) -> Code {
    match error {
        HandleError::Vault(_) => Code::ToolFailed,
        _ => Code::UnknownHandle,
    }
}

/// Resolves any handle of the conversation as the model wrote it.
pub(in crate::ai) fn resolve_any(ctx: &Ctx, text: &str) -> std::result::Result<Entry, Code> {
    let prefix = text.split_once('_').and_then(|(p, _)| Prefix::from_text(p)).ok_or(Code::InvalidInput)?;
    ctx.map.resolve(ctx.db(), text, prefix).map_err(handle_code)
}

/// The record a row ref points at: the view's kind and member, and the view.
pub(in crate::ai) fn row_ref(
    db: &rusqlite::Connection,
    map: &HandleMap,
    text: &str,
) -> std::result::Result<(Kind, String, Set), Code> {
    let (view, at) = RowRef::parse(text).ok_or(Code::InvalidInput)?;
    let entry = map.resolve(db, &view, Prefix::Set).map_err(handle_code)?;
    let Target::Set(set) = entry.target else { return Err(Code::UnknownHandle) };
    if set.scope.as_deref().is_none_or(|s| !s.contains("\"view\"")) {
        return Err(Code::UnknownHandle);
    }
    let kind = Kind::of_prefix(set.member_kind).ok_or(Code::UnknownHandle)?;
    let id = set.members.get(at - 1).cloned().ok_or(Code::UnknownHandle)?;
    Ok((kind, id, set))
}

/// Resolves the `of:` scope.
fn scope_of(ctx: &Ctx, text: &str) -> std::result::Result<Scope, Code> {
    if text.contains('#') {
        let (kind, id, view) = row_ref(ctx.db(), &ctx.map, text)?;
        return Ok(Scope::Row { kind, id, view });
    }
    let entry = resolve_any(ctx, text)?;
    match &entry.target {
        Target::Set(set) => {
            let kind = Kind::of_prefix(set.member_kind).ok_or(Code::InvalidInput)?;
            Ok(Scope::Set { kind, set: set.clone() })
        }
        Target::Record(id) | Target::Value(id) => {
            let kind = Kind::of_prefix(entry.handle.prefix()).ok_or(Code::InvalidInput)?;
            Ok(Scope::One { kind, id: id.clone(), entry })
        }
        _ => Err(Code::InvalidInput),
    }
}

/// Sorts and dedups a predicate list.
fn canonical(mut all: Vec<String>) -> Vec<String> {
    all.sort();
    all.dedup();
    all
}

fn names(lineage: &[String]) -> BTreeSet<&str> {
    lineage.iter().filter_map(|l| l.split_once('=').map(|(n, _)| n)).collect()
}

/// The combination rules over the whole lineage (`tools.md` §6.1, §7.4).
fn combination(lineage: &[String]) -> Option<Code> {
    let has = |n: &str| names(lineage).contains(n);
    let ltc = lineage.iter().any(|l| l == "interest=ltc");
    if has("snp_type") && has("age_band") {
        return Some(Code::SnpWithAgeBand);
    }
    if ltc && (has("age_band") || has("county")) {
        return Some(Code::LtcWithAgeOrCounty);
    }
    None
}

/// Inherited predicates that could point at one person.
fn inherited_points_at_one(lineage: &[String]) -> bool {
    const NAMES: &[&str] = &["county", "zip3", "zip", "age_band", "t65_in", "birthday_within", "snp_type"];
    lineage.iter().any(|l| l == "interest=ltc" || l.split_once('=').is_some_and(|(n, _)| NAMES.contains(&n)))
}

/// Orders the members by the sort key. Agent-own and display order may be exact; the model never sees it.
fn ordered(r: &Records, kind: Kind, mut members: Vec<String>, sort: Option<&str>) -> Vec<String> {
    if sort.is_some_and(|s| s != "last_name") {
        members.sort_by_key(|id| {
            (coarse::sort_key(r, kind, id, sort).is_none(), coarse::sort_key(r, kind, id, sort))
        });
    }
    members
}

fn stale(ctx: &Ctx) -> Result<Sent> {
    Ok(ctx.envelope::<Option<Found>>(Outcome::Stale, Period::Ytd, None))
}

fn find(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<FindArgs>(input) else { return refuse(Code::InvalidInput) };
    if a.filters.len() > 4 {
        return refuse(Code::TooManyFilters);
    }
    if let Some(app) = super::app::AppKind::from_name(&a.kind) {
        return super::app::find(ctx, app, &a.filters, a.of.as_deref(), a.sort.as_deref());
    }
    let Some(kind) = Kind::from_name(&a.kind) else { return refuse(Code::InvalidInput) };
    if a.sort.as_deref().is_some_and(|s| !coarse::sort_keys(kind).contains(&s)) {
        return refuse(Code::InvalidInput);
    }
    let config = Config::read(ctx.db())?;
    let scope = match a.of.as_deref().map(|t| scope_of(ctx, t)).transpose() {
        Ok(scope) => scope,
        Err(code) => return refuse(code),
    };
    if scope.as_ref().is_some_and(|sc| !kinds::relates(kind, sc.kind())) {
        return refuse(Code::InvalidInput);
    }
    let mut filters: Vec<Filter> = vec![];
    for raw in &a.filters {
        match kinds::parse_filter(ctx.db(), &ctx.map, kind, raw) {
            Ok(f) => filters.push(f),
            Err(code) => return refuse(code),
        }
    }
    if config.restricted && filters.iter().any(|f| f.name == "county") {
        return refuse(Code::OffInRestrictedConfig);
    }
    let own: Vec<String> = filters.iter().map(Filter::predicate).collect();
    let inherited = scope.as_ref().map(Scope::lineage).unwrap_or_default();
    let lineage = canonical([inherited.clone(), own].concat());
    if let Some(code) = combination(&lineage) {
        return refuse(code);
    }
    let has_person = ctx.flags.has_person;
    if has_person
        && (filters.iter().any(|f| f.points_at_one(None) && f.name != "plan")
            || inherited_points_at_one(&inherited))
    {
        return refuse(Code::HasPersonBlocksFilter);
    }
    let (parent_withheld, parent_scoped) = match &scope {
        Some(Scope::Set { set, .. }) => (set.withheld, set.person_scoped),
        Some(Scope::Row { view, .. }) => (view.withheld, view.person_scoped),
        _ => (false, false),
    };
    if lineage.len() > 4 && !parent_withheld && !parent_scoped {
        return refuse(Code::TooManyFilters);
    }

    let agent_own = kind.agent_own(&lineage, scope.is_none());
    let link = if agent_own { Link::Unlinked } else { Link::Person };
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let Some(copy) = agg::read(ctx.db(), &pin, link)? else { return stale(ctx) };
    let day = if agent_own { pin.day } else { pin.week };
    let records = Records::read(ctx.db(), &copy, day)?;
    if has_person && filters.iter().any(|f| f.points_at_one(Some(&records))) {
        return refuse(Code::HasPersonBlocksFilter);
    }
    let recipe = Recipe { kind, filters: a.filters.clone(), of: scope.as_ref().and_then(Scope::of) };
    let members = match recipe.members(ctx.db(), &ctx.map, &records, None) {
        Ok(found) => found.unwrap_or_default(),
        Err(code) => return refuse(code),
    };
    let members = ordered(&records, kind, members, a.sort.as_deref());

    // What the scope says about the set.
    let (person_scoped, direct, user_one) = match &scope {
        Some(Scope::One { entry, .. }) => {
            let scoped = kinds::person_scope(ctx.db(), &ctx.map, entry)?;
            (scoped, kinds::one_record(entry), entry.origin == crate::ai::handles::Origin::User)
        }
        Some(Scope::Row { view, .. }) => (view.person_scoped, view.person_scoped, view.person_scoped),
        Some(Scope::Set { set, .. }) => (set.person_scoped, false, false),
        None => (false, false, false),
    };
    // Item 12: a scope or handle filter that links 1 to 10 customers. A one-record scope is item 14's.
    let mut linked: Vec<usize> = filters
        .iter()
        .filter_map(Filter::handle)
        .map(|e| records.customers_of(e.handle.prefix(), &e.target).len())
        .collect();
    match &scope {
        Some(Scope::One { entry, .. }) if !direct => {
            linked.push(records.customers_of(entry.handle.prefix(), &entry.target).len())
        }
        // A row of a book-wide view, such as one seminar: the customers behind that one record.
        Some(Scope::Row { kind: of, id, .. }) if !direct => linked.push(records.people_of(*of, id).len()),
        Some(Scope::Set { set, .. }) => {
            let customers: BTreeSet<String> = set
                .members
                .iter()
                .flat_map(|m| records.people_of(Kind::of_prefix(set.member_kind).unwrap_or(kind), m))
                .collect();
            linked.push(customers.len());
        }
        _ => {}
    }
    let small_base = !agent_own && linked.iter().any(|n| (1..K as usize).contains(n));
    let scoped_filters = user_one && filters.iter().any(|f| !f.coarse());
    let zip = lineage.iter().any(|l| l.starts_with("zip="));
    let window = !agent_own && filters.iter().any(Filter::day_window);
    let inherited_block = parent_withheld || (person_scoped && !direct);

    let mut ledger = Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?;
    let tally = if direct {
        // Item 14: one shape whatever the record has.
        if config.restricted || scoped_filters {
            Tally::Count(Count::Withheld)
        } else {
            Tally::Bucket(agg::bucket(members.len() as u64))
        }
    } else if inherited_block || small_base || scoped_filters || zip || window {
        Tally::Count(Count::Withheld)
    } else {
        let people_of = |ids: &[String]| -> u64 {
            let all: BTreeSet<String> = ids.iter().flat_map(|id| records.people_of(kind, id)).collect();
            all.len() as u64
        };
        let population = match &scope {
            Some(_) => {
                let plain = Recipe { filters: vec![], ..recipe.clone() };
                plain.members(ctx.db(), &ctx.map, &records, None).ok().flatten().unwrap_or_default()
            }
            None => records.ids(kind),
        };
        let ask = Ask {
            tool: "find".into(),
            measure: kind.measure().into(),
            path: scope.as_ref().map_or(String::new(), |sc| format!("of:{}", sc.kind().name())),
            scope: "book".into(),
            part: "value".into(),
            unit: kind.unit(),
            snapshot: pin.id.clone(),
            by: vec![],
            filters: vec![],
            terms: lineage.clone(),
            when: When::Period(Period::Ytd),
            link,
            base: if agent_own { K } else { people_of(&population) },
            withheld: false,
            person_scoped: false,
            has_person,
        };
        let exact = Exact::new(vec![], members.len() as u64, if agent_own { 0 } else { people_of(&members) });
        // The complement rule: each parent drops one predicate of the flattened lineage. Agent-own counts
        // have no k; the ledger pairs them instead (item 13).
        let parent = |rest: &[String]| -> u64 {
            if agent_own {
                return u64::MAX;
            }
            let dropped: Vec<&String> = lineage.iter().filter(|l| !rest.contains(l)).collect();
            let [drop] = dropped[..] else { return u64::MAX };
            match recipe.members(ctx.db(), &ctx.map, &records, Some(drop)) {
                Ok(Some(found)) => people_of(&found),
                _ => u64::MAX,
            }
        };
        match agg::count(&mut ledger, &ask, exact, parent) {
            Ok((count, _)) => Tally::Count(count),
            Err(rejected) => return refuse(Code::from(rejected)),
        }
    };
    // A one-record count withheld only by the restricted config leaves the person's own rows open.
    let withheld = matches!(tally, Tally::Count(Count::Withheld)) && (!direct || scoped_filters);
    let made = Made { find: recipe };
    let set = Set {
        member_kind: kind.prefix(),
        members,
        lineage,
        sort: a.sort.clone(),
        withheld,
        person_scoped,
        scope: serde_json::to_string(&made).ok(),
    };
    let handle = ctx.mint(Prefix::Set, Target::Set(set))?;
    ledger.save(ctx.batch, Which::Conversation(&ctx.conversation))?;
    let as_of = agg::month_of(day).map_or(Period::Ytd, Period::Month);
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(Found { set: handle, count: tally })))
}

fn find_input() -> Value {
    let kinds: Vec<&str> =
        Kind::ALL.iter().map(|k| k.name()).chain(super::app::AppKind::ALL.iter().map(|k| k.name())).collect();
    s::object(
        &[
            ("kind", s::one_of(&kinds)),
            ("where", json!({ "type": "array", "items": kinds::filter_schema(), "maxItems": 4 })),
            ("of", s::pattern("^[a-z]{1,3}_[a-z2-7]{6}(#[0-9]{1,3})?$")),
            ("sort", s::one_of(SORT_KEYS)),
        ],
        &["kind"],
    )
}

/// A count: a released cell, `withheld`, or a bucket.
pub(in crate::ai) fn tally_schema() -> Value {
    json!({ "anyOf": [s::cell(), { "const": "withheld" }, s::one_of(&["none", "1", "2_5", "over_5"])] })
}

fn find_output() -> Value {
    s::envelope(s::record(&[("set", s::handle("s")), ("count", tally_schema())]))
}

pub const FIND: Tool = Tool {
    name: "find",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: find_input,
    output: find_output,
    run: find,
};

#[cfg(test)]
mod tests;
