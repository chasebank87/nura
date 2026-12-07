//! "What Nura sent": one `ai_egress` row for each HTTP attempt that carries a body, written before the
//! bytes go to Swift (spec §4.9).
//!
//! `send` is the one way the agent hands a body to the transport. It writes the row, with the call's
//! reserve under the monthly cap, then marks it sent, then sends, then records how the attempt ended. If
//! either write before the handoff fails, nothing is sent. A request the tripwire blocked gets a `blocked`
//! row with the match kind and no bytes.
//!
//! A row never holds the API key, an OAuth code or verifier (Swift keeps those), an upstream error body, a
//! response header, raw JSON-RPC traffic or a value the redactor replaced. A failure is a fixed code.

use std::{collections::BTreeMap, sync::Mutex, time::Duration};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{
    budget::{self, Ask, Limit},
    outbound::{Blocked, Outbound},
    transport::{self, Failure, Model, Route, Streamed, Transport},
};
use crate::{
    app::{App, Shared, read, write},
    error::{Reason, Result, invalid},
    records::{ai_sent, settings},
};

/// Where a row's request went. MCP clients (phase 5) use their verified name.
pub const OPENROUTER: &str = "openrouter";

/// The copy for an attempt that certainly didn't leave the device.
pub const NOTHING_SENT: &str = "Nothing was sent.";
/// The copy for every other attempt.
pub const CANT_TELL: &str = "Nura can't tell whether OpenRouter got this request.";
/// The copy for a request the tripwire stopped (spec §4.8).
pub const TRIPWIRE: &str =
    "Nura stopped this request because it held a customer's details. Nothing was sent.";

/// Where an attempt got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The row is written and the bytes are not yet handed over.
    Prepared,
    /// Stopped before the handoff. Swift never saw it.
    Blocked,
    /// Handed to Swift.
    Sent,
    ResponseReceived,
    /// A reply that arrived after a lock or a cancel, and was dropped.
    ResponseDiscarded,
    /// A timeout, cancel or stream error after the handoff.
    DeliveryUnknown,
    /// Swift refused it before it opened a connection.
    FailedBeforeSend,
}

impl Stage {
    pub const ALL: [Stage; 7] = [
        Stage::Prepared,
        Stage::Blocked,
        Stage::Sent,
        Stage::ResponseReceived,
        Stage::ResponseDiscarded,
        Stage::DeliveryUnknown,
        Stage::FailedBeforeSend,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Prepared => "prepared",
            Stage::Blocked => "blocked",
            Stage::Sent => "sent",
            Stage::ResponseReceived => "response_received",
            Stage::ResponseDiscarded => "response_discarded",
            Stage::DeliveryUnknown => "delivery_unknown",
            Stage::FailedBeforeSend => "failed_before_send",
        }
    }

    pub fn parse(text: &str) -> Option<Stage> {
        Stage::ALL.into_iter().find(|s| s.as_str() == text)
    }

    /// Whether the request certainly never left the device.
    pub fn nothing_sent(self) -> bool {
        matches!(self, Stage::Blocked | Stage::FailedBeforeSend)
    }

    /// What the page says about a request in this state, when it says anything about delivery.
    pub fn copy(self) -> &'static str {
        if self.nothing_sent() { NOTHING_SENT } else { CANT_TELL }
    }
}

/// The database the log writes to: the open vault in the app, a connection in tests.
pub trait Db: Sync {
    fn write<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T>;
}

impl Db for Shared {
    fn write<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut vault = self.vault();
        work(vault.require_open_mut()?)
    }
}

impl Db for Mutex<&mut Connection> {
    fn write<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        work(&mut self.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Db for Mutex<Connection> {
    fn write<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        work(&mut self.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// One call, apart from its body.
#[derive(Debug, Clone, Default)]
pub struct Call<'a> {
    pub ask: Ask,
    /// The `provider` routing options the body carries, already built from the cached ZDR list.
    pub routing: Option<Value>,
    /// How many of each kind of value the redactor replaced, never the values.
    pub redactions: BTreeMap<&'static str, u32>,
    pub conversation: Option<&'a str>,
    /// The answer this call belongs to, for its cost and its "Sent to OpenRouter" disclosure.
    pub turn: Option<&'a str>,
    /// The local day, for the month the spend counts toward.
    pub today: NaiveDate,
    /// Unix seconds.
    pub at: i64,
}

/// Why a call wasn't handed to Swift. Nothing was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Held {
    /// Writing the row failed.
    Unlogged,
    /// A model in the call has no price in the cached list, so no reserve could be made.
    Unpriced,
    /// The reserve would pass this device's cap.
    OverBudget,
    /// A per-turn limit.
    Stopped { limit: Limit },
}

/// How one attempt ended.
#[derive(Debug)]
pub enum Attempt {
    /// The tripwire or a builder check stopped it. The row is written if the vault allowed it.
    Blocked { id: Option<i64>, blocked: Blocked },
    /// Not handed to Swift, and no row unless the handoff was refused after the row was written.
    Held(Held),
    /// Handed to Swift.
    Attempted { id: i64, status: Stage, streamed: Streamed, cost: Option<f64> },
}

impl Attempt {
    /// Whether the request certainly never left the device.
    pub fn nothing_sent(&self) -> bool {
        match self {
            Attempt::Blocked { .. } | Attempt::Held(_) => true,
            Attempt::Attempted { status, .. } => status.nothing_sent(),
        }
    }

    /// What the user sees about delivery.
    pub fn copy(&self) -> &'static str {
        match self {
            Attempt::Blocked { blocked: Blocked::Tripwire(_), .. } => TRIPWIRE,
            _ if self.nothing_sent() => NOTHING_SENT,
            _ => CANT_TELL,
        }
    }

    pub fn status(&self) -> Option<Stage> {
        match self {
            Attempt::Blocked { .. } => Some(Stage::Blocked),
            Attempt::Held(_) => None,
            Attempt::Attempted { status, .. } => Some(*status),
        }
    }
}

/// Cells the release policy withheld: `{"lt":11}` objects in the body.
fn suppressed(body: &Value) -> u32 {
    match body {
        Value::Object(map) if map.len() == 1 && map.get("lt").is_some_and(Value::is_number) => 1,
        Value::Object(map) => map.values().map(suppressed).sum(),
        Value::Array(all) => all.iter().map(suppressed).sum(),
        _ => 0,
    }
}

fn redactions(call: &Call) -> String {
    serde_json::to_string(&call.redactions).unwrap_or_else(|_| "{}".into())
}

/// Records a request that was stopped before the handoff, with its kind and no bytes.
pub fn block(db: &impl Db, call: &Call, blocked: Blocked) -> Option<i64> {
    let month = budget::month_of(call.today);
    let redactions = redactions(call);
    let row = ai_sent::New {
        at: call.at,
        month: &month,
        destination: OPENROUTER,
        path: Route::CHAT_PATH,
        body: None,
        routing: None,
        requested_model: call.ask.models.first().map(String::as_str),
        status: Stage::Blocked.as_str(),
        code: Some(blocked.code()),
        suppressed: 0,
        redactions: &redactions,
        reserve: 0.0,
        retry: false,
        conversation: call.conversation,
        turn: call.turn,
    };
    db.write(|db| ai_sent::record(db, &row)).ok()
}

/// Settles that failed because the vault locked first. They are written at the next unlock. They hold
/// statuses, codes, ids and costs, never request or reply text.
/// Each is (device id, row id, how it ended).
static PENDING: Mutex<Vec<Pending>> = Mutex::new(vec![]);

type Pending = (String, i64, ai_sent::Settle);

fn pending() -> std::sync::MutexGuard<'static, Vec<Pending>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// At unlock: writes the settles that waited for the vault, then marks rows a run left `prepared` or `sent`
/// as `delivery_unknown`. A row from the last `grace` seconds may belong to a turn still ending, so it waits.
pub fn recover(db: &mut Connection, now: i64) -> Result<()> {
    let device = ai_sent::device(db)?;
    // Settles of another vault, opened earlier on this device, wait for that vault.
    let waiting: Vec<Pending> = {
        let mut all = pending();
        let (mine, other) = std::mem::take(&mut *all).into_iter().partition(|(d, _, _)| *d == device);
        *all = other;
        mine
    };
    for (at, (_, id, end)) in waiting.iter().enumerate() {
        if let Err(e) = ai_sent::settle(db, *id, end) {
            pending().extend(waiting[at..].iter().cloned());
            return Err(e);
        }
    }
    // A request ends within 180 seconds.
    ai_sent::unknown_since(db, now - 300)?;
    purge(db, now)?;
    Ok(())
}

/// Sends one attempt: the row and its reserve, the handoff, and how it ended. `current` says whether the
/// turn still wants the reply; after a lock or a cancel it doesn't, and a reply is discarded.
#[allow(clippy::too_many_arguments)]
pub fn send(
    db: &impl Db,
    t: &dyn Transport,
    prices: &[Model],
    call: &Call,
    body: std::result::Result<&Outbound, Blocked>,
    retry: bool,
    current: &dyn Fn() -> bool,
    on_text: &mut dyn FnMut(&str),
) -> Attempt {
    let body = match body {
        Ok(body) => body,
        Err(blocked) => return Attempt::Blocked { id: block(db, call, blocked), blocked },
    };
    let tokens = budget::tokens(body.bytes().len());
    if let Err(limit) = budget::check_input(tokens) {
        return Attempt::Held(Held::Stopped { limit });
    }
    let Some(reserve) = budget::reserve(tokens, &call.ask, prices) else {
        return Attempt::Held(Held::Unpriced);
    };
    let Ok(text) = std::str::from_utf8(body.bytes()) else { return Attempt::Held(Held::Unlogged) };
    let parsed: Value = serde_json::from_slice(body.bytes()).unwrap_or(Value::Null);
    let month = budget::month_of(call.today);
    let redactions = redactions(call);
    let routing = call.routing.as_ref().map(Value::to_string);
    let row = ai_sent::New {
        at: call.at,
        month: &month,
        destination: OPENROUTER,
        path: Route::CHAT_PATH,
        body: Some(text),
        routing: routing.as_deref(),
        requested_model: call.ask.models.first().map(String::as_str),
        status: Stage::Prepared.as_str(),
        code: None,
        suppressed: suppressed(&parsed),
        redactions: &redactions,
        reserve,
        retry,
        conversation: call.conversation,
        turn: call.turn,
    };
    let (id, device) = match db.write(|db| {
        let cap = budget::cap(db)?;
        let device = ai_sent::device(db)?;
        Ok(ai_sent::reserve(db, &row, cap)?.map(|id| (id, device)))
    }) {
        Ok(Ok(found)) => found,
        Ok(Err(_)) => return Attempt::Held(Held::OverBudget),
        Err(_) => return Attempt::Held(Held::Unlogged),
    };
    if db.write(|db| ai_sent::mark_sent(db, id)).is_err() {
        let end = ai_sent::Settle {
            status: Stage::FailedBeforeSend.as_str(),
            code: Some("unlogged"),
            ..Default::default()
        };
        // If this fails too, the row stays `prepared`, which never claims nothing was sent.
        let _ = db.write(|db| ai_sent::settle(db, id, &end));
        return Attempt::Held(Held::Unlogged);
    }
    let streamed = if body.streams() {
        transport::stream(t, transport::next_id(), body, on_text)
    } else {
        transport::whole(t, transport::next_id(), body)
    };
    let end = ending(&streamed, current());
    let (status, cost) = (Stage::parse(end.status).unwrap_or(Stage::DeliveryUnknown), end.cost);
    if db.write(|db| ai_sent::settle(db, id, &end)).is_err() {
        pending().push((device, id, end));
    }
    Attempt::Attempted { id, status, streamed, cost }
}

/// Sends a call, and retries it up to twice when OpenRouter was busy or unavailable before any stream
/// byte (spec §6.6). Each attempt gets its own row. `wait` sleeps before a retry, honoring `Retry-After`,
/// and returns false when the turn's deadline or a cancel rules the retry out.
#[allow(clippy::too_many_arguments)]
pub fn send_with_retries(
    db: &impl Db,
    t: &dyn Transport,
    prices: &[Model],
    call: &Call,
    body: std::result::Result<&Outbound, Blocked>,
    current: &dyn Fn() -> bool,
    wait: &mut dyn FnMut(Duration) -> bool,
    on_text: &mut dyn FnMut(&str),
) -> Attempt {
    let mut outcome = send(db, t, prices, call, body, false, current, on_text);
    for attempt in 1..=2u32 {
        let Attempt::Attempted { streamed, .. } = &outcome else { break };
        let retryable = streamed.failure.is_some_and(Failure::retryable) && !streamed.started;
        if !retryable || !current() {
            break;
        }
        let backoff = streamed.retry_after.map_or(1u64 << (attempt - 1), u64::from);
        if !wait(Duration::from_secs(backoff)) {
            break;
        }
        outcome = send(db, t, prices, call, body, true, current, on_text);
    }
    outcome
}

/// A short text from a reply that goes into a row: printable ASCII only.
fn label(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?;
    let ok = !text.is_empty() && text.len() <= max && text.bytes().all(|b| (b' '..=b'~').contains(&b));
    ok.then(|| text.to_owned())
}

/// The tools a reply called, by name, each once, in order.
fn tools_called(chunks: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for chunk in chunks {
        let calls = chunk["choices"][0]["delta"]["tool_calls"].as_array().into_iter().flatten();
        let message = chunk["choices"][0]["message"]["tool_calls"].as_array().into_iter().flatten();
        for name in calls.chain(message).filter_map(|c| c["function"]["name"].as_str()) {
            let ok = !name.is_empty()
                && name.len() <= 64
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if ok && !out.iter().any(|n| n == name) {
                out.push(name.to_owned());
            }
        }
    }
    out
}

/// `usage.cost` from the reply, in US dollars. OpenRouter sends it on every response.
fn cost_of(chunks: &[Value]) -> Option<f64> {
    chunks.iter().rev().find_map(|c| c["usage"]["cost"].as_f64()).filter(|c| c.is_finite() && *c >= 0.0)
}

/// How an attempt ended, from what came back. A reply that isn't a 200 was not billed. A 200 that broke
/// off, a timeout or a cancel after the handoff may have been, so it keeps its reserve.
fn ending(streamed: &Streamed, current: bool) -> ai_sent::Settle {
    let pick = |key: &str, max| streamed.chunks.iter().find_map(|c| label(&c[key], max));
    let mut end = ai_sent::Settle {
        served_model: pick("model", 120),
        provider: pick("provider", 80),
        generation: pick("id", 120),
        tools: serde_json::to_string(&tools_called(&streamed.chunks)).unwrap_or_else(|_| "[]".into()),
        ..Default::default()
    };
    let received = if current { Stage::ResponseReceived } else { Stage::ResponseDiscarded };
    let status = match streamed.failure {
        None => {
            end.cost = cost_of(&streamed.chunks);
            received
        }
        Some(failure) => {
            end.code = Some(failure.code());
            if failure.before_send() {
                Stage::FailedBeforeSend
            } else if (streamed.status != 0 && streamed.status != 200) || failure == Failure::Redirect {
                // OpenRouter answered with an error, which it doesn't bill.
                end.cost = Some(0.0);
                received
            } else {
                Stage::DeliveryUnknown
            }
        }
    };
    end.status = status.as_str();
    end
}

/// The setting for how many months rows are kept. It stays on this device.
pub const MONTHS: &str = "ai.sent_months";
pub const DEFAULT_MONTHS: u32 = 13;

/// How many months rows are kept: 13 unless set from 1 to 24.
pub fn months(db: &Connection) -> Result<u32> {
    let saved = settings::get(db, MONTHS)?.and_then(|v| v.parse::<u32>().ok());
    Ok(saved.filter(|m| (1..=24).contains(m)).unwrap_or(DEFAULT_MONTHS))
}

/// Removes rows older than the retention setting.
pub fn purge(db: &Connection, now: i64) -> Result<usize> {
    let months = months(db)?;
    let Some(at) = chrono::DateTime::from_timestamp(now, 0) else { return Ok(0) };
    let Some(cut) = at.checked_sub_months(chrono::Months::new(months)) else { return Ok(0) };
    ai_sent::purge(db, cut.timestamp())
}

/// One request in Settings › "What Nura sent", with what the page says about its delivery.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub row: ai_sent::Listed,
    /// "Nothing was sent." or "Nura can't tell whether OpenRouter got this request."
    pub delivery: &'static str,
}

fn shown(row: ai_sent::Listed) -> Row {
    let status = Stage::parse(&row.status).unwrap_or(Stage::DeliveryUnknown);
    Row { row, delivery: status.copy() }
}

/// What one answer cost and sent, for its "Sent to OpenRouter · 3.1 KB · View" line.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Answer {
    pub cost: f64,
    pub bytes: u64,
    pub requests: Vec<Row>,
}

pub fn answer(db: &Connection, turn: &str) -> Result<Answer> {
    let requests: Vec<Row> = ai_sent::of_turn(db, turn)?.into_iter().map(shown).collect();
    Ok(Answer {
        cost: requests.iter().filter_map(|r| r.row.cost).sum(),
        bytes: requests.iter().map(|r| r.row.bytes).sum(),
        requests,
    })
}

/// Rows in one page of the list.
pub const PAGE: u32 = 200;

/// The requests this vault recorded, newest first, one page from `offset` on. `blocked` keeps the blocked
/// ones only. A page shorter than `PAGE` is the last.
#[tauri::command]
pub async fn ai_sent_list(shared: App<'_>, blocked: bool, offset: Option<u32>) -> Result<Vec<Row>> {
    let offset = offset.unwrap_or(0);
    read(&shared, move |db| Ok(ai_sent::list(db, blocked, PAGE, offset)?.into_iter().map(shown).collect()))
        .await
}

/// The exact JSON one request sent, in token form. A blocked request has none.
#[tauri::command]
pub async fn ai_sent_body(shared: App<'_>, id: i64) -> Result<Option<String>> {
    read(&shared, move |db| ai_sent::body(db, id)).await
}

/// One answer's cost and requests.
#[tauri::command]
pub async fn ai_sent_answer(shared: App<'_>, turn: String) -> Result<Answer> {
    read(&shared, move |db| answer(db, &turn)).await
}

/// Sets how many months "What Nura sent" keeps, from 1 to 24, and removes older rows.
#[tauri::command]
pub async fn ai_sent_months_set(shared: App<'_>, months: u32) -> Result<u32> {
    write(&shared, move |db| {
        if !(1..=24).contains(&months) {
            return invalid("months", Reason::Format);
        }
        settings::set(db, MONTHS, &months.to_string())?;
        purge(db, crate::vault::attempts::now() as i64)?;
        self::months(db)
    })
    .await
}

/// "Delete all". The month's spend stays.
#[tauri::command]
pub async fn ai_sent_delete_all(shared: App<'_>) -> Result<usize> {
    write(&shared, ai_sent::delete_all).await
}

#[cfg(test)]
pub(crate) mod tests;
