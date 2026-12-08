//! `figure_set` and `figure_math` (`tools.md` §7.1, §7.5).
//!
//! - `figure_set` makes a figure's records again on the conversation's pinned snapshot, as a set the user
//!   can see with `show()`. The set takes the figure's predicates as its lineage, is withheld when the
//!   figure went as `{"lt": 11}` or the lineage has more than 2 predicates, and is suppressed when the
//!   figure came from a person-scoped set. A figure `figure_math` made has no projection, so it is refused.
//! - `figure_math` works only from the values the model received. A hidden operand hides the result.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Code, Ctx, Mcp, Num, Tool, args,
    book::{self, Book},
    find::{Found, Tally, tally_schema},
    refuse, schema as s,
};
use crate::{
    ai::{
        agg::{self, Ask, Count, Exact, K, Ledger, Link, When},
        figures::{self, Results},
        handles::{Figure, HandleError, Set, Target},
        outbound::Sent,
        wire::{Outcome, Period, Prefix},
    },
    error::Result,
    records::assistant::Ledger as Which,
};

/// What `figure_math`'s figures say they are, so `figure_set` knows there is nothing to make again.
const MATH: &str = "figure_math";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetArgs {
    figure: String,
    part: String,
}

const PARTS: &[&str] = &["counted", "base", "undated", "missing", "unknown_start", "estimated"];

fn figure_of(ctx: &Ctx, text: &str) -> std::result::Result<(String, Figure), Code> {
    match ctx.map.resolve(ctx.db(), text, Prefix::Figure) {
        Ok(entry) => match entry.target {
            Target::Figure(f) => Ok((text.to_owned(), f)),
            _ => Err(Code::UnknownHandle),
        },
        Err(HandleError::Vault(_)) => Err(Code::ToolFailed),
        Err(_) => Err(Code::UnknownHandle),
    }
}

/// The value the model received for a figure: a number, `{"lt": 11}` or `withheld`.
fn received(ctx: &Ctx, handle: &str, f: &Figure) -> Result<Option<Value>> {
    let results = Results::of(ctx.db(), &ctx.conversation)?;
    Ok(figures::sent_value(&results, &f.result, handle))
}

fn figure_set(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<SetArgs>(input) else { return refuse(Code::InvalidInput) };
    if !PARTS.contains(&a.part.as_str()) {
        return refuse(Code::InvalidInput);
    }
    let (handle, figure) = match figure_of(ctx, &a.figure) {
        Ok(found) => found,
        Err(code) => return refuse(code),
    };
    if figure.entity.starts_with(MATH) {
        return refuse(Code::FigureMathResult);
    }
    let Some(spec) = figure.spec.clone() else {
        return Ok(ctx.envelope::<Option<Found>>(Outcome::Unavailable, Period::Ytd, None));
    };
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let Some(copy) = agg::read(ctx.db(), &pin, Link::Person)? else {
        return Ok(ctx.envelope::<Option<Found>>(Outcome::Stale, Period::Ytd, None));
    };
    let as_of = agg::month_of(pin.week).map_or(Period::Ytd, Period::Month);
    // A figure from inside a person-scoped set: the same shape as a withheld one.
    if spec["person_scoped"] == json!(true) {
        return Ok(ctx.envelope::<Option<Found>>(Outcome::Suppressed, as_of, None));
    }
    let book = Book::read(ctx.db(), &copy)?;
    let Some((prefix, records)) = book::figure_records(ctx, &pin, &book, &spec, &a.part)? else {
        return Ok(ctx.envelope::<Option<Found>>(Outcome::Unavailable, as_of, None));
    };
    let strings = |key: &str| -> Vec<String> {
        spec[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    };
    let mut lineage = strings("predicates");
    if a.part != "base" {
        lineage.extend(strings("at"));
    }
    lineage.sort();
    lineage.dedup();
    let sent = received(ctx, &handle, &figure)?;
    let hidden = sent.as_ref().is_none_or(|v| v.get("lt").is_some() || v == &json!("withheld"));
    let withheld = hidden || lineage.len() > 2;
    let members: Vec<String> = records.iter().map(|(id, _)| id.clone()).collect();
    let mut ledger = Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?;
    let count = if withheld {
        Count::Withheld
    } else {
        let people: std::collections::BTreeSet<String> = match prefix {
            Prefix::Person => members.iter().cloned().collect(),
            _ => members
                .iter()
                .filter_map(|id| {
                    book.policies.iter().find(|p| p.money.id == *id).and_then(|p| p.customer.clone())
                })
                .collect(),
        };
        let ask = Ask {
            tool: "figure_set".into(),
            measure: spec["measure"].as_str().unwrap_or_default().into(),
            path: String::new(),
            scope: spec["scope"].as_str().unwrap_or("book").into(),
            // A figure that is one part of its measure, such as a left-out count, keys its own records.
            part: match spec["part"].as_str() {
                Some(own) if own != "value" => format!("{own}:{}", a.part),
                _ => a.part.clone(),
            },
            unit: if prefix == Prefix::Person { agg::Unit::People } else { agg::Unit::Policies },
            snapshot: pin.id.clone(),
            by: vec![],
            filters: vec![],
            terms: lineage.clone(),
            when: When::Period(Period::Ytd),
            link: Link::Person,
            base: K.max(people.len() as u64),
            withheld: false,
            person_scoped: false,
            has_person: ctx.flags.has_person,
        };
        let exact = Exact::new(vec![], members.len() as u64, people.len() as u64);
        match agg::count(&mut ledger, &ask, exact, |_| u64::MAX) {
            Ok((count, _)) => count,
            Err(rejected) => return refuse(Code::from(rejected)),
        }
    };
    let money = spec["measure"] == json!("commission") && a.part == "counted";
    let scope = json!({ "figure": handle, "part": a.part, "measure": spec["measure"], "period": spec["period"], "adds": money });
    let set = Set {
        member_kind: prefix,
        members,
        lineage,
        sort: None,
        withheld: matches!(count, Count::Withheld),
        person_scoped: false,
        scope: Some(scope.to_string()),
    };
    let made = ctx.mint(Prefix::Set, Target::Set(set))?;
    ledger.save(ctx.batch, Which::Conversation(&ctx.conversation))?;
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(Found { set: made, count: Tally::Count(count) })))
}

fn set_input() -> Value {
    s::record(&[("figure", s::handle("f")), ("part", s::one_of(PARTS))])
}

fn set_output() -> Value {
    s::envelope(s::record(&[("set", s::handle("s")), ("count", tally_schema())]))
}

pub const FIGURE_SET: Tool = Tool {
    name: "figure_set",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &["book_breakdown"],
    input: set_input,
    output: set_output,
    run: figure_set,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MathArgs {
    op: String,
    a: String,
    b: String,
}

/// Whether a unit counts people or records, so a nonzero value under 11 fails the rate rule.
fn counts(unit: &str) -> bool {
    matches!(unit, "people" | "policies" | "tasks" | "activities" | "events" | "documents")
}

fn figure_math(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(m) = args::<MathArgs>(input) else { return refuse(Code::InvalidInput) };
    let ((ha, fa), (hb, fb)) = match (figure_of(ctx, &m.a), figure_of(ctx, &m.b)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(code), _) | (_, Err(code)) => return refuse(code),
    };
    let same = fa.unit == fb.unit;
    let unit = match m.op.as_str() {
        "diff" | "sum" if same => fa.unit.clone(),
        "pct_change" if same => "percent".to_owned(),
        "ratio" => "rate".to_owned(),
        "avg" if (counts(&fa.unit) || fa.unit == "dollars") && counts(&fb.unit) => fa.unit.clone(),
        _ => return refuse(Code::InvalidInput),
    };
    let value = |v: Option<Value>| v.and_then(|v| v.as_f64());
    let (a, b) = (value(received(ctx, &ha, &fa)?), value(received(ctx, &hb, &fb)?));
    // The rate rule on what the model got: a count of 1 to 10 can't be a numerator or a denominator.
    let small = |x: f64, unit: &str| counts(unit) && x > 0.0 && x < K as f64;
    let rate = matches!(m.op.as_str(), "ratio" | "avg" | "pct_change");
    let result = match (a, b) {
        (Some(a), Some(b)) if rate && (small(a, &fa.unit) || small(b, &fb.unit)) => None,
        (Some(a), Some(b)) => match m.op.as_str() {
            "diff" => Some(a - b),
            "sum" => Some(a + b),
            "ratio" | "avg" if b != 0.0 => Some(a / b),
            "pct_change" if a != 0.0 => Some((b - a) / a * 100.0),
            _ => None,
        },
        _ => None,
    };
    let target = Target::Figure(Figure {
        result: ctx.call.clone(),
        entity: format!("{MATH}:{}:{ha}:{hb}", m.op),
        period: fa.period.clone(),
        unit,
        spec: None,
    });
    let id = ctx.mint(Prefix::Figure, target)?;
    let made = Num { id, value: agg::derived(result) };
    Ok(ctx.envelope(Outcome::Ok, Period::Ytd, Some(made)))
}

fn math_input() -> Value {
    s::record(&[
        ("op", s::one_of(&["ratio", "diff", "pct_change", "sum", "avg"])),
        ("a", s::handle("f")),
        ("b", s::handle("f")),
    ])
}

fn math_output() -> Value {
    s::envelope(s::num())
}

pub const FIGURE_MATH: Tool = Tool {
    name: "figure_math",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: math_input,
    output: math_output,
    run: figure_math,
};
