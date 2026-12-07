//! What the assistant may spend: this device's monthly cap, the reserve each call takes before it is sent,
//! and the limits on one turn (spec §6.5).
//!
//! Before a call, the worst case it could cost is reserved: its input tokens at the input price, plus
//! `max_tokens` at the output price, plus the server-tool fees of a web search. A call whose reserve would
//! take the month past the cap is refused. A reply's `usage.cost` replaces the reserve. A call whose
//! delivery is unknown keeps its reserve. Only this device's rows count.

use chrono::{Datelike, Months, NaiveDate};
use serde::Serialize;

use super::transport::Model;
use crate::{
    app::{App, read, write},
    error::{Reason, Result, invalid},
    records::{ai_sent, settings, today},
};

/// The cap, in US dollars. Unlisted `ai.*` settings stay on this device, so each device has its own.
pub const CAP: &str = "ai.budget";
pub const DEFAULT_CAP: f64 = 5.0;
pub const MIN_CAP: f64 = 1.0;
pub const MAX_CAP: f64 = 100.0;

/// The fee for one web search, in US dollars: five results at $4 per 1,000.
/// https://openrouter.ai/docs/guides/features/web-search
pub const WEB_SEARCH_FEE: f64 = 0.02;

/// Model calls in one turn. Retries don't count.
pub const MAX_CALLS: u32 = 8;
/// Bytes of tool results in one turn.
pub const MAX_TOOL_BYTES: usize = 40 * 1024;
/// Input tokens in one call, as `tokens` counts them. The system prompt and the phase 3 tool list are about
/// 29.5 KB, 30 KB in the restricted config (ticket 27 added the book terms and `enrollment_sales`; a test in
/// `agent::tests` guards the size), and a turn may add 40 KB of tool results, which leaves 1 to 1.5 KB for its
/// messages (ticket 20: at 12,000, one `plans_in_area` result for a single county stopped golden questions 7
/// and 17).
pub const MAX_INPUT_TOKENS: u64 = 24_000;
/// News items in one quarantine call.
pub const NEWS_BATCH: usize = 10;

/// What the answer says when a turn reaches one of its limits. The page adds a Try again button.
pub const STOPPED: &str = "I stopped after 8 steps. Here's what I found so far.";

/// This device's cap. A missing or unusable value is the default.
pub fn cap(db: &rusqlite::Connection) -> Result<f64> {
    let saved = settings::get(db, CAP)?.and_then(|v| v.parse::<f64>().ok());
    Ok(saved.filter(|c| (MIN_CAP..=MAX_CAP).contains(c)).unwrap_or(DEFAULT_CAP))
}

/// Sets this device's cap, from $1 to $100, in whole cents.
pub fn set_cap(db: &rusqlite::Connection, dollars: f64) -> Result<f64> {
    if !dollars.is_finite() || !(MIN_CAP..=MAX_CAP).contains(&dollars) {
        return invalid("budget", Reason::Format);
    }
    let cents = (dollars * 100.0).round() / 100.0;
    settings::set(db, CAP, &format!("{cents:.2}"))?;
    cap(db)
}

/// The month a day's spend counts toward, as `YYYY-MM`.
pub fn month_of(day: NaiveDate) -> String {
    format!("{:04}-{:02}", day.year(), day.month())
}

/// When the cap resets: the first day of the next month.
pub fn resets_on(day: NaiveDate) -> NaiveDate {
    let first = day.with_day(1).unwrap_or(day);
    first.checked_add_months(Months::new(1)).unwrap_or(first)
}

/// A token count for a body, before it is sent. Nura has no tokenizer, so this errs high: a token per three
/// bytes, where English text runs about four.
pub fn tokens(bytes: usize) -> u64 {
    bytes.div_ceil(3) as u64
}

/// What a call asks for, for its reserve.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ask {
    /// The model and its fallbacks. The reserve uses the dearest, since any of them may answer.
    pub models: Vec<String>,
    pub max_tokens: u32,
    /// Web searches the call may run, for web research only.
    pub web_searches: u32,
}

/// The worst case a call could cost, in US dollars, or `None` when a model has no known price. A call
/// with no `max_tokens` has no worst case, so it gets none either.
pub fn reserve(input_tokens: u64, ask: &Ask, prices: &[Model]) -> Option<f64> {
    if ask.models.is_empty() || ask.max_tokens == 0 {
        return None;
    }
    let mut prompt = 0f64;
    let mut completion = 0f64;
    for id in &ask.models {
        let model = prices.iter().find(|m| &m.id == id)?;
        prompt = prompt.max(model.prompt);
        completion = completion.max(model.completion);
    }
    Some(
        input_tokens as f64 * prompt
            + f64::from(ask.max_tokens) * completion
            + f64::from(ask.web_searches) * WEB_SEARCH_FEE,
    )
}

/// The month so far on this device, for Settings and for the composer at the cap.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spending {
    pub month: String,
    /// What replies said, in US dollars.
    pub spent: f64,
    /// Reserves of calls whose cost isn't known. They count toward the cap.
    pub held: f64,
    pub requests: u64,
    pub cap: f64,
    /// The cap is reached: the smallest call would pass it.
    pub reached: bool,
    /// The first day of next month, `YYYY-MM-DD`.
    pub resets_on: String,
}

pub fn status(db: &rusqlite::Connection, day: NaiveDate) -> Result<Spending> {
    let month = month_of(day);
    let spend = ai_sent::spend(db, &month)?;
    let cap = cap(db)?;
    Ok(Spending {
        month,
        spent: spend.settled,
        held: spend.held,
        requests: spend.requests,
        cap,
        reached: ai_sent::micros(spend.total()) >= ai_sent::micros(cap),
        resets_on: resets_on(day).to_string(),
    })
}

/// Which per-turn limit a turn reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    Calls,
    ToolResults,
    InputTokens,
}

/// The count of one turn's model calls and tool results.
#[derive(Debug, Clone, Default)]
pub struct Steps {
    calls: u32,
    tool_bytes: usize,
}

impl Steps {
    /// Counts one model call before it is made. A retry of a call is not a new call and doesn't come here.
    pub fn call(&mut self) -> std::result::Result<(), Limit> {
        if self.calls >= MAX_CALLS {
            return Err(Limit::Calls);
        }
        self.calls += 1;
        Ok(())
    }

    /// Counts a tool result's wire bytes. The one that passes the limit is not sent.
    pub fn tool_result(&mut self, bytes: usize) -> std::result::Result<(), Limit> {
        if self.tool_bytes + bytes > MAX_TOOL_BYTES {
            return Err(Limit::ToolResults);
        }
        self.tool_bytes += bytes;
        Ok(())
    }

    pub fn calls(&self) -> u32 {
        self.calls
    }
}

/// Checks one call's input against the per-call limit.
pub fn check_input(tokens: u64) -> std::result::Result<(), Limit> {
    if tokens > MAX_INPUT_TOKENS { Err(Limit::InputTokens) } else { Ok(()) }
}

/// Splits items for structured calls: at most `per_call` in each, and each call's tokens, `overhead` for
/// the rest of its body plus each item's, within the per-call limit. An item too large alone goes in a
/// call of its own, which the limit then stops.
pub fn batches<T>(items: &[T], per_call: usize, overhead: u64, tokens_of: impl Fn(&T) -> u64) -> Vec<&[T]> {
    let mut out = vec![];
    let (mut start, mut used) = (0, overhead);
    for (at, item) in items.iter().enumerate() {
        let size = tokens_of(item);
        let full = at - start >= per_call.max(1) || used + size > MAX_INPUT_TOKENS;
        if at > start && full {
            out.push(&items[start..at]);
            (start, used) = (at, overhead);
        }
        used += size;
    }
    if start < items.len() {
        out.push(&items[start..]);
    }
    out
}

/// The month so far, for Settings: spend, reserves still held, the cap and when it resets.
#[tauri::command]
pub async fn ai_budget_get(shared: App<'_>) -> Result<Spending> {
    read(&shared, move |db| status(db, today())).await
}

/// Sets this device's monthly cap, from $1 to $100.
#[tauri::command]
pub async fn ai_budget_set(shared: App<'_>, dollars: f64) -> Result<Spending> {
    write(&shared, move |db| {
        set_cap(db, dollars)?;
        status(db, today())
    })
    .await
}

#[cfg(test)]
mod tests;
