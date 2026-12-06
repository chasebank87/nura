//! `rows` (`tools.md` §5.1, §5.6): Coarse fields for the records of a set the model may see into. Agent-own
//! kinds return rows freely; person-bearing ones only for a set scoped `of:` one record the user introduced.
//!
//! - Each call mints a new row view, so two calls never share a row ref and rows can't be joined.
//! - A withheld or person-scoped set comes back `suppressed`. It goes through the same work as any other
//!   call, with no early return, so neither the shape nor the time says how many members it has.
//! - Rows of person-bearing kinds come in their sort key's bucket order, then at random per call. Only
//!   `newest` with `limit: 1` under a user-introduced person is exact.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Code, Config, Ctx, Mcp, Tool, args,
    coarse::{self, Field, Line},
    kinds::{self, Kind, Of, Recipe, Records},
    refuse, schema as s,
};
use crate::{
    ai::{
        agg::{self, Link},
        handles::{Set, Target},
        outbound::Sent,
        wire::{Handle, Outcome, Period, Prefix, RowRef, wire_types},
    },
    error::{AppError, Result},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowsArgs {
    set: String,
    fields: Vec<String>,
    limit: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct View {
    pub view: Handle,
    pub rows: Vec<Line>,
}

wire_types!(View);

#[cfg(test)]
thread_local! {
    /// How many records the calls on this thread projected, to show a suppressed call does the same work.
    pub(in crate::ai) static PROJECTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether a set was made `of:` one record the user introduced: a person's own scope, whose rows are the
/// only person-bearing rows there are.
pub(in crate::ai) fn own_scope(set: &Set) -> bool {
    let one = matches!(
        Recipe::of_set(set).and_then(|r| r.of),
        Some(Of::One { kind: Kind::Person | Kind::Policy | Kind::Task | Kind::Activity, .. })
    );
    one && set.person_scoped
}

/// A random permutation of `0..n`, drawn fresh for each call.
fn shuffled(n: usize) -> Result<Vec<usize>> {
    let mut order: Vec<usize> = (0..n).collect();
    let mut bytes = vec![0u8; n.max(1) * 4];
    getrandom::getrandom(&mut bytes).map_err(|_| AppError::Storage)?;
    for i in (1..n).rev() {
        let at = i * 4;
        let draw = u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
        order.swap(i, draw % (i + 1));
    }
    Ok(order)
}

fn rows(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<RowsArgs>(input) else { return refuse(Code::InvalidInput) };
    if !(1..=50).contains(&a.limit) || a.fields.is_empty() || a.fields.len() > 8 {
        return refuse(Code::InvalidInput);
    }
    let set = match ctx.map.resolve(ctx.db(), &a.set, Prefix::Set) {
        Ok(entry) => match entry.target {
            Target::Set(set) => set,
            _ => return refuse(Code::UnknownHandle),
        },
        Err(crate::ai::handles::HandleError::Vault(e)) => return Err(e),
        Err(_) => return refuse(Code::UnknownHandle),
    };
    if let Some(app) = super::app::AppKind::of_set(&set) {
        return super::app::rows(ctx, app, &set, &a.set, &a.fields, a.limit);
    }
    let Some(kind) = Kind::of_prefix(set.member_kind) else { return refuse(Code::InvalidInput) };
    let mut fields = vec![];
    for name in &a.fields {
        match Field::of(name).filter(|f| coarse::fields(kind).contains(f)) {
            Some(f) if !fields.contains(&f) => fields.push(f),
            _ => return refuse(Code::InvalidInput),
        }
    }
    let config = Config::read(ctx.db())?;
    let own = own_scope(&set);
    let book_wide = kinds::book_wide(&set);
    let agent_own = kind.agent_own(&set.lineage, book_wide);
    // Withheld and person-scoped sets take the suppressed path below, after the same work as any call.
    let suppressed = set.withheld || (set.person_scoped && !own);
    if !suppressed && (kind.count_only() || (!agent_own && !own)) {
        return refuse(Code::RowsNeedPersonScope);
    }
    if !suppressed && own && !agent_own && config.restricted {
        return refuse(Code::OffInRestrictedConfig);
    }
    let link = if agent_own { Link::Unlinked } else { Link::Person };
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let Some(copy) = agg::read(ctx.db(), &pin, link)? else {
        return Ok(ctx.envelope::<Option<View>>(Outcome::Stale, Period::Ytd, None));
    };
    let day = if agent_own { pin.day } else { pin.week };
    let records = Records::read(ctx.db(), &copy, day)?;
    let as_of = agg::month_of(day).map_or(Period::Ytd, Period::Month);

    let present: Vec<&String> = set.members.iter().filter(|m| records.has(kind, m)).collect();
    let exact = agent_own || (own && set.sort.as_deref() == Some("newest") && a.limit == 1);
    let order: Vec<&String> = if exact {
        present
    } else {
        // The sort key's bucket, then a fresh random order inside each bucket.
        let mut keyed: Vec<(String, usize, &String)> = vec![];
        let draw = shuffled(present.len())?;
        for (i, id) in present.into_iter().enumerate() {
            keyed.push((coarse::sort_bucket(&records, kind, id, set.sort.as_deref()), draw[i], id));
        }
        keyed.sort();
        keyed.into_iter().map(|(_, _, id)| id).collect()
    };
    let chosen: Vec<String> = order.into_iter().take(usize::from(a.limit)).cloned().collect();
    let mut lines = vec![];
    for id in &chosen {
        #[cfg(test)]
        PROJECTED.with(|n| n.set(n.get() + 1));
        if let Some(line) = coarse::line(ctx, &records, kind, id, &fields)? {
            lines.push(line);
        }
    }
    if suppressed {
        // One envelope for every suppressed set, whichever copy it read.
        return Ok(ctx.envelope::<Option<View>>(Outcome::Suppressed, Period::Ytd, None));
    }
    let view = Set {
        member_kind: set.member_kind,
        members: chosen,
        lineage: set.lineage.clone(),
        sort: set.sort.clone(),
        withheld: false,
        person_scoped: set.person_scoped,
        scope: Some(json!({ "view": a.set, "call": ctx.call, "book_wide": book_wide }).to_string()),
    };
    let handle = ctx.mint(Prefix::Set, Target::Set(view))?;
    for (i, line) in lines.iter_mut().enumerate() {
        line.at = RowRef::new(handle, i + 1);
    }
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(View { view: handle, rows: lines })))
}

fn rows_input() -> Value {
    s::record(&[
        ("set", s::handle("s")),
        (
            "fields",
            json!({ "type": "array", "items": s::pattern("^[a-z_]{1,24}$"), "minItems": 1, "maxItems": 8, "uniqueItems": true }),
        ),
        ("limit", s::integer(1, 50)),
    ])
}

fn rows_output() -> Value {
    s::envelope(s::record(&[("view", s::handle("s")), ("rows", s::array(coarse::line_schema(true), 50))]))
}

pub const ROWS: Tool = Tool {
    name: "rows",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: rows_input,
    output: rows_output,
    run: rows,
};
