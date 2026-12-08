//! The assistant's one way out: OpenRouter, through `swift/shared/AiRequest.swift`.
//!
//! A request either carries an `Outbound`, which only `outbound.rs` can build, or carries no body at all.
//! Swift checks the route again, adds the key from the Keychain, and moves bytes. This file is the only
//! caller of `ns_ai_request`. It reads the reply as server-sent events, and maps every failure to a fixed
//! code: an upstream error body is read for its code and dropped, and no response header is kept.
//!
//! Each turn runs on its own thread. Its deltas reach the page as the `nura-ai` event, and the page reads
//! the whole turn again with `ai_turn` when it missed one.

use std::{
    collections::BTreeMap,
    ffi::{CString, c_char, c_void},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
};

use serde::Serialize;
use serde_json::Value;

use super::outbound::Outbound;
use crate::{
    app::{App, read},
    error::Result,
};

/// The Tauri event that carries a turn's deltas.
pub const EVENT: &str = "nura-ai";
/// How old a cached list may be.
pub const CACHE_SECONDS: u64 = 24 * 3600;

/// Where a request goes. Only a chat completion carries a body, and only as an `Outbound`. These match
/// `routes` in AiRequest.swift, apart from the code exchange, which Swift runs itself.
#[derive(Clone, Copy)]
pub enum Route<'a> {
    /// `POST /api/v1/chat/completions`.
    Chat(&'a Outbound),
    /// `GET /api/v1/key`: the key's limits.
    Key,
    /// `GET /api/v1/endpoints/zdr`: the zero-retention endpoints.
    Zdr,
    /// `GET /api/v1/models`, filtered by OpenRouter to models with tools, structured outputs and a ZDR
    /// endpoint (spec §6.3): models and prices.
    Models,
}

impl Route<'_> {
    /// The path of a chat completion, the one route with a body.
    pub const CHAT_PATH: &'static str = "/api/v1/chat/completions";

    pub fn method(&self) -> &'static str {
        match self {
            Route::Chat(_) => "POST",
            _ => "GET",
        }
    }

    /// The request target: a path, and for the model list its one fixed query.
    pub fn path(&self) -> &'static str {
        match self {
            Route::Chat(_) => Self::CHAT_PATH,
            Route::Key => "/api/v1/key",
            Route::Zdr => "/api/v1/endpoints/zdr",
            Route::Models => "/api/v1/models?supported_parameters=tools,structured_outputs&zdr=true",
        }
    }

    pub fn body(&self) -> &[u8] {
        match self {
            Route::Chat(body) => body.bytes(),
            _ => &[],
        }
    }
}

/// Why a request failed, as a fixed code. Nothing from the upstream body goes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// Swift refused the method or path. Rust only asks for listed routes, so this means a bug.
    Refused,
    /// The body is over 2 MB.
    BodyTooLarge,
    /// There is no key in this device's Keychain.
    NoKey,
    /// No connection, or it dropped.
    Offline,
    /// No byte for 45 seconds, or no end after 180.
    Timeout,
    /// The reply sent Nura elsewhere. Every redirect is refused.
    Redirect,
    /// The reply is over 4 MB.
    ResponseTooLarge,
    Cancelled,
    /// 400, or a context that is too long.
    Rejected,
    /// 401.
    BadKey,
    /// 402 that is not the in-flight budget.
    NoCredits,
    /// 403 for a guardrail or moderation block.
    Forbidden,
    /// 403 for a budget block. No retry before `resets_at`.
    Blocked,
    /// 429, or 402 for OpenRouter's in-flight budget. Worth a retry.
    Busy,
    /// 502 or 503. Worth a retry.
    Unavailable,
    /// Another status, an `error` event inside a 200 stream, or a 200 body with an `error` and no `choices`.
    Upstream,
    /// A reply that isn't the JSON or events it should be.
    Malformed,
    /// A stream that ended without `[DONE]`.
    Incomplete,
}

impl Failure {
    /// Whether nothing left the device: Swift refused before it opened a connection.
    pub fn before_send(self) -> bool {
        matches!(self, Failure::Refused | Failure::BodyTooLarge | Failure::NoKey)
    }

    /// The fixed code, as the page and `ai_egress` store it.
    pub fn code(self) -> &'static str {
        match self {
            Failure::Refused => "refused",
            Failure::BodyTooLarge => "body_too_large",
            Failure::NoKey => "no_key",
            Failure::Offline => "offline",
            Failure::Timeout => "timeout",
            Failure::Redirect => "redirect",
            Failure::ResponseTooLarge => "response_too_large",
            Failure::Cancelled => "cancelled",
            Failure::Rejected => "rejected",
            Failure::BadKey => "bad_key",
            Failure::NoCredits => "no_credits",
            Failure::Forbidden => "forbidden",
            Failure::Blocked => "blocked",
            Failure::Busy => "busy",
            Failure::Unavailable => "unavailable",
            Failure::Upstream => "upstream",
            Failure::Malformed => "malformed",
            Failure::Incomplete => "incomplete",
        }
    }

    /// Whether the egress rules allow a retry when no stream byte has arrived (spec §6.6).
    pub fn retryable(self) -> bool {
        matches!(self, Failure::Busy | Failure::Unavailable)
    }
}

/// What a request got back apart from a 200 body, which goes to the chunk callback as it arrives.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reply {
    pub status: u16,
    pub retry_after: Option<u32>,
    /// Up to 64 KB of a failed reply's body, read for its code and then dropped.
    pub error: Vec<u8>,
}

/// The network, so tests can stand in for it.
pub trait Transport: Send + Sync {
    /// Sends one request and blocks until it ends. A 200 reply's bytes go to `chunk` as they arrive.
    fn send(
        &self,
        id: u64,
        route: Route,
        chunk: &mut dyn FnMut(&[u8]),
    ) -> std::result::Result<Reply, Failure>;
    /// Stops request `id`. No chunk of it arrives once this returns.
    fn cancel(&self, id: u64);
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A new request id, for `cancel`.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

type Chunk = extern "C" fn(*mut c_void, *const u8, isize);

// SAFETY: these match swift/shared/AiRequest.swift. Strings are C strings that Swift copies. The error body
// is allocated there and freed with `ns_ai_free`.
unsafe extern "C" {
    fn ns_ai_request(
        id: u64,
        method: *const c_char,
        path: *const c_char,
        body: *const u8,
        body_len: isize,
        context: *mut c_void,
        chunk: Chunk,
        status: *mut i32,
        retry_after: *mut i32,
        error_len: *mut isize,
    ) -> *mut u8;
    fn ns_ai_cancel(id: u64);
    fn ns_ai_free(bytes: *mut u8);
}

/// Hands one chunk to the closure Rust passed for this call.
extern "C" fn ns_ai_chunk(context: *mut c_void, data: *const u8, len: isize) {
    if context.is_null() || data.is_null() || len <= 0 {
        return;
    }
    // SAFETY: `context` is the `&mut &mut dyn FnMut` that `send` passed, alive for the whole call, and Swift
    // calls this from one thread at a time. `data` holds `len` bytes for the length of this call.
    let chunk = unsafe { &mut *(context as *mut &mut dyn FnMut(&[u8])) };
    chunk(unsafe { std::slice::from_raw_parts(data, len as usize) });
}

/// openrouter.ai through `swift/shared/AiRequest.swift`.
pub struct OpenRouter;

impl Transport for OpenRouter {
    fn send(
        &self,
        id: u64,
        route: Route,
        chunk: &mut dyn FnMut(&[u8]),
    ) -> std::result::Result<Reply, Failure> {
        let method = CString::new(route.method()).map_err(|_| Failure::Refused)?;
        let path = CString::new(route.path()).map_err(|_| Failure::Refused)?;
        let body = route.body();
        let (mut status, mut retry_after, mut error_len) = (0i32, -1i32, 0isize);
        let mut chunk = chunk;
        // SAFETY: every pointer outlives the call, which blocks until the request ends.
        let error = unsafe {
            ns_ai_request(
                id,
                method.as_ptr(),
                path.as_ptr(),
                if body.is_empty() { std::ptr::null() } else { body.as_ptr() },
                body.len() as isize,
                &mut chunk as *mut &mut dyn FnMut(&[u8]) as *mut c_void,
                ns_ai_chunk,
                &mut status,
                &mut retry_after,
                &mut error_len,
            )
        };
        let error = if error.is_null() {
            vec![]
        } else {
            // SAFETY: Swift allocated `error_len` bytes, and they are freed once, here.
            let out = unsafe { std::slice::from_raw_parts(error, error_len as usize) }.to_vec();
            unsafe { ns_ai_free(error) };
            out
        };
        if let Some(failure) = swift_failure(status) {
            return Err(failure);
        }
        Ok(Reply { status: status as u16, retry_after: u32::try_from(retry_after).ok(), error })
    }

    fn cancel(&self, id: u64) {
        // SAFETY: takes a number.
        unsafe { ns_ai_cancel(id) };
    }
}

/// The failure for one of AiRequest.swift's own outcomes, or `None` for an HTTP status.
pub(super) fn swift_failure(status: i32) -> Option<Failure> {
    match status {
        -2 => Some(Failure::Redirect),
        -3 => Some(Failure::ResponseTooLarge),
        -4 => Some(Failure::Timeout),
        -5 => Some(Failure::Refused),
        -6 => Some(Failure::BodyTooLarge),
        -7 => Some(Failure::NoKey),
        -8 => Some(Failure::Cancelled),
        -10 => Some(Failure::Malformed),
        s if s <= 0 || s > i32::from(u16::MAX) => Some(Failure::Offline),
        _ => None,
    }
}

/// The fixed code for a reply that isn't a 200, from its status and the code in its error body. The body
/// is read here and nowhere else.
pub(super) fn status_failure(status: u16, error: &[u8]) -> Failure {
    let body: Value = serde_json::from_slice(error).unwrap_or(Value::Null);
    let error = &body["error"];
    let code_is = |want: &str| error["code"].as_str() == Some(want);
    if code_is("context_length_exceeded") {
        return Failure::Rejected;
    }
    match status {
        400 | 413 => Failure::Rejected,
        401 => Failure::BadKey,
        402 if error["metadata"]["limit_source"].as_str() == Some("openrouter_in_flight_budget") => {
            Failure::Busy
        }
        402 => Failure::NoCredits,
        403 if budget_block(error) => Failure::Blocked,
        403 => Failure::Forbidden,
        429 => Failure::Busy,
        502 | 503 => Failure::Unavailable,
        _ => Failure::Upstream,
    }
}

/// Whether a 403's error says it is a budget block, which names its `limit_source` or `resets_at`.
fn budget_block(error: &Value) -> bool {
    let metadata = &error["metadata"];
    metadata["limit_source"].is_string() || !metadata["resets_at"].is_null()
}

/// When a 403 budget block lifts, in Unix seconds, from its error body. Only this number is kept.
fn resets_at(status: u16, error: &[u8]) -> Option<u64> {
    if status != 403 {
        return None;
    }
    let body: Value = serde_json::from_slice(error).ok()?;
    let at = &body["error"]["metadata"]["resets_at"];
    let seconds = match at {
        Value::Number(n) => n.as_u64()?,
        Value::String(text) => {
            u64::try_from(chrono::DateTime::parse_from_rfc3339(text).ok()?.timestamp()).ok()?
        }
        _ => return None,
    };
    // A value in milliseconds reads as seconds.
    Some(if seconds > 100_000_000_000 { seconds / 1000 } else { seconds })
}

/// The failure a JSON value from a 200 reply carries: an `error` with no `choices`. A stream chunk with an
/// `error` fails whether or not it has `choices`, which `Sse` checks itself.
fn body_failure(value: &Value) -> Option<Failure> {
    (value.get("error").is_some_and(|e| !e.is_null()) && value.get("choices").is_none())
        .then_some(Failure::Upstream)
}

// MARK: server-sent events

/// Reads a stream of server-sent events, a chunk at a time. Lines may split anywhere, even inside a
/// character. `:` lines are keep-alives and are skipped.
#[derive(Default)]
pub struct Sse {
    line: Vec<u8>,
    data: Vec<String>,
    event: Option<String>,
    done: bool,
    /// Whether any field line came. A body with none may be a plain JSON error.
    fields: bool,
}

impl Sse {
    /// The JSON values of the events this chunk completes. An `error` event or a value with an `error` is a
    /// failure, and so is data that isn't JSON. Everything after `[DONE]` is ignored.
    pub fn feed(&mut self, bytes: &[u8]) -> std::result::Result<Vec<Value>, Failure> {
        let mut out = vec![];
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.line_done(&line, &mut out)?;
        }
        Ok(out)
    }

    fn line_done(&mut self, line: &[u8], out: &mut Vec<Value>) -> std::result::Result<(), Failure> {
        if self.done {
            return Ok(());
        }
        if line.is_empty() {
            return self.dispatch(out);
        }
        if line.starts_with(b":") {
            return Ok(());
        }
        let text = std::str::from_utf8(line).map_err(|_| Failure::Malformed)?;
        let (field, value) = text.split_once(':').unwrap_or((text, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "data" => {
                self.fields = true;
                self.data.push(value.to_owned());
            }
            "event" => {
                self.fields = true;
                self.event = Some(value.to_owned());
            }
            _ => {}
        }
        Ok(())
    }

    fn dispatch(&mut self, out: &mut Vec<Value>) -> std::result::Result<(), Failure> {
        let event = self.event.take();
        if self.data.is_empty() {
            return if event.as_deref() == Some("error") { Err(Failure::Upstream) } else { Ok(()) };
        }
        let data = std::mem::take(&mut self.data).join("\n");
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let value: Value = serde_json::from_str(&data).map_err(|_| Failure::Malformed)?;
        if event.as_deref() == Some("error") || value.get("error").is_some_and(|e| !e.is_null()) {
            return Err(Failure::Upstream);
        }
        out.push(value);
        Ok(())
    }

    /// Ends the stream. It must have reached `[DONE]`.
    pub fn finish(&mut self) -> std::result::Result<Vec<Value>, Failure> {
        let mut out = vec![];
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.line_done(&line, &mut out)?;
        }
        self.dispatch(&mut out)?;
        if self.done { Ok(out) } else { Err(Failure::Incomplete) }
    }
}

/// The text a chat chunk adds to the answer.
fn delta_text(chunk: &Value) -> Option<&str> {
    chunk["choices"][0]["delta"]["content"].as_str().filter(|t| !t.is_empty())
}

/// A streamed chat completion, as far as it got.
#[derive(Debug, Default)]
pub struct Streamed {
    /// Every chunk, in order, for the agent loop to read tool calls and usage from.
    pub chunks: Vec<Value>,
    /// The answer's text so far.
    pub text: String,
    /// Whether any byte of a 200 reply arrived. A retry after that would bill twice.
    pub started: bool,
    /// The HTTP status, or 0 when no reply came.
    pub status: u16,
    pub retry_after: Option<u32>,
    /// For `Failure::Blocked`: when the budget block lifts, in Unix seconds, if the reply said.
    pub resets_at: Option<u64>,
    pub failure: Option<Failure>,
}

/// Sends a chat completion with `stream: true` and reads its events. `on_text` gets each piece of answer
/// text as it arrives. A failure partway keeps what came before it.
pub fn stream(t: &dyn Transport, id: u64, body: &Outbound, on_text: &mut dyn FnMut(&str)) -> Streamed {
    let mut out = Streamed::default();
    let mut sse = Sse::default();
    // The first bytes, while no event field has come, in case the 200 body is a plain JSON error.
    let mut plain: Vec<u8> = vec![];
    let mut failed: Option<Failure> = None;
    let mut chunk = |bytes: &[u8]| {
        out.started = true;
        if failed.is_some() {
            return;
        }
        if !sse.fields && plain.len() < 64 * 1024 {
            plain.extend_from_slice(bytes);
        }
        match sse.feed(bytes) {
            Ok(values) => take(&mut out, values, on_text),
            Err(failure) => {
                failed = Some(failure);
                t.cancel(id);
            }
        }
    };
    let sent = t.send(id, Route::Chat(body), &mut chunk);
    let reply = match sent {
        Ok(reply) => reply,
        Err(failure) => {
            out.failure = Some(failed.unwrap_or(failure));
            return out;
        }
    };
    out.retry_after = reply.retry_after;
    out.status = reply.status;
    if reply.status != 200 {
        out.failure = Some(status_failure(reply.status, &reply.error));
        out.resets_at =
            resets_at(reply.status, &reply.error).filter(|_| out.failure == Some(Failure::Blocked));
        return out;
    }
    if let Some(failure) = failed {
        out.failure = Some(failure);
        return out;
    }
    match sse.finish() {
        Ok(values) => take(&mut out, values, on_text),
        Err(failure) => {
            let plain = (!sse.fields).then(|| serde_json::from_slice::<Value>(&plain).ok()).flatten();
            out.failure = Some(plain.as_ref().and_then(body_failure).unwrap_or(failure));
        }
    }
    out
}

/// Sends a chat completion with `stream: false`, the way digest narration and the news quarantine go, and
/// reads its one JSON body. The result has the shape a stream has: the body as its one chunk, so the row
/// reads the model, provider and cost from it, and the message's content as the text.
pub fn whole(t: &dyn Transport, id: u64, body: &Outbound) -> Streamed {
    let mut out = Streamed::default();
    let mut bytes: Vec<u8> = vec![];
    let sent = t.send(id, Route::Chat(body), &mut |chunk| bytes.extend_from_slice(chunk));
    out.started = !bytes.is_empty();
    let reply = match sent {
        Ok(reply) => reply,
        Err(failure) => {
            out.failure = Some(failure);
            return out;
        }
    };
    out.retry_after = reply.retry_after;
    out.status = reply.status;
    if reply.status != 200 {
        out.failure = Some(status_failure(reply.status, &reply.error));
        out.resets_at =
            resets_at(reply.status, &reply.error).filter(|_| out.failure == Some(Failure::Blocked));
        return out;
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        out.failure = Some(Failure::Malformed);
        return out;
    };
    if let Some(failure) = body_failure(&value) {
        out.failure = Some(failure);
        return out;
    }
    out.text = value["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_owned();
    out.chunks.push(value);
    out
}

fn take(out: &mut Streamed, values: Vec<Value>, on_text: &mut dyn FnMut(&str)) {
    for value in values {
        if let Some(text) = delta_text(&value) {
            out.text.push_str(text);
            on_text(text);
        }
        out.chunks.push(value);
    }
}

/// Sends a request whose whole reply is one JSON value: a chat completion with `stream: false`, or a GET.
pub fn call(t: &dyn Transport, id: u64, route: Route) -> std::result::Result<Value, Failure> {
    let mut bytes = vec![];
    let reply = t.send(id, route, &mut |chunk| bytes.extend_from_slice(chunk))?;
    if reply.status != 200 {
        return Err(status_failure(reply.status, &reply.error));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Malformed)?;
    match body_failure(&value) {
        Some(failure) => Err(failure),
        None => Ok(value),
    }
}

// MARK: turns

/// One delta of a turn, for the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Delta {
    pub conversation: String,
    /// The turn it belongs to, as in `TurnView`.
    pub turn: String,
    /// Counts up from 1 in each turn. A gap tells the page to read the turn with `ai_turn`.
    pub seq: u64,
    pub text: String,
    pub done: bool,
    pub failure: Option<Failure>,
}

/// A whole turn so far, for a page that missed a delta.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TurnView {
    /// The turn this is, as `ai_send` returned it, so the page never takes another turn's text for its own.
    pub turn: String,
    pub seq: u64,
    pub text: String,
    pub done: bool,
    pub failure: Option<Failure>,
}

struct Turn {
    id: u64,
    transport: Arc<dyn Transport>,
    view: TurnView,
}

static TURNS: Mutex<BTreeMap<String, Turn>> = Mutex::new(BTreeMap::new());

fn turns() -> std::sync::MutexGuard<'static, BTreeMap<String, Turn>> {
    TURNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Applies one change to a turn, if it is still the conversation's turn, and returns the delta to send.
fn advance(conversation: &str, id: u64, text: &str, end: Option<Option<Failure>>) -> Option<Delta> {
    let mut all = turns();
    let turn = all.get_mut(conversation).filter(|t| t.id == id)?;
    let view = &mut turn.view;
    view.seq += 1;
    view.text.push_str(text);
    if let Some(failure) = end {
        view.done = true;
        view.failure = failure;
    }
    Some(Delta {
        conversation: conversation.to_owned(),
        turn: view.turn.clone(),
        seq: view.seq,
        text: text.to_owned(),
        done: view.done,
        failure: view.failure,
    })
}

/// Streams one chat turn on its own thread. Each delta goes to `emit`, and `ai_turn` reads the turn so
/// far. A new turn in the same conversation cancels the one before. The thread returns what streamed.
pub fn start(
    transport: Arc<dyn Transport>,
    conversation: String,
    body: Outbound,
    emit: impl Fn(&Delta) + Send + 'static,
) -> JoinHandle<Streamed> {
    let id = next_id();
    let before = turns().insert(
        conversation.clone(),
        Turn { id, transport: Arc::clone(&transport), view: TurnView::default() },
    );
    if let Some(before) = before.filter(|b| !b.view.done) {
        before.transport.cancel(before.id);
    }
    std::thread::spawn(move || {
        let mut on_text = |text: &str| {
            if let Some(delta) = advance(&conversation, id, text, None) {
                emit(&delta);
            }
        };
        let streamed = stream(transport.as_ref(), id, &body, &mut on_text);
        if let Some(delta) = advance(&conversation, id, "", Some(streamed.failure)) {
            emit(&delta);
        }
        streamed
    })
}

/// Registers a turn that the agent loop runs on its own thread, over several calls. A new turn in the same
/// conversation cancels the one before. `transport` gets `cancel` with `id` when the turn is cancelled, for
/// a lock or a new turn.
pub fn begin(conversation: &str, id: u64, turn: &str, transport: Arc<dyn Transport>) {
    let view = TurnView { turn: turn.to_owned(), ..TurnView::default() };
    let before = turns().insert(conversation.to_owned(), Turn { id, transport, view });
    if let Some(before) = before.filter(|b| !b.view.done) {
        before.transport.cancel(before.id);
    }
}

/// A turn whose thread hasn't started yet. It sends nothing, and the thread's `begin` replaces it.
struct Starting;

impl Transport for Starting {
    fn send(&self, _: u64, _: Route, _: &mut dyn FnMut(&[u8])) -> std::result::Result<Reply, Failure> {
        Err(Failure::Cancelled)
    }
    fn cancel(&self, _: u64) {}
}

/// Marks a conversation's next turn as on its way, before the command that starts it returns. Until the
/// turn's thread registers, `ai_turn` would otherwise hand the page the turn before it, already done, and
/// the page would end the new answer before it began. A running turn is cancelled, as `begin` does.
pub fn reserve(conversation: &str, turn: &str) {
    begin(conversation, next_id(), turn, Arc::new(Starting));
}

/// Adds answer text to a turn the agent runs, and returns the delta for the page.
pub fn say(conversation: &str, id: u64, text: &str) -> Option<Delta> {
    advance(conversation, id, text, None)
}

/// Ends a turn the agent runs.
pub fn finish(conversation: &str, id: u64, failure: Option<Failure>) -> Option<Delta> {
    advance(conversation, id, "", Some(failure))
}

/// Cancels a conversation's running turn.
pub fn cancel(conversation: &str) {
    let found = turns().get(conversation).filter(|t| !t.view.done).map(|t| (Arc::clone(&t.transport), t.id));
    if let Some((transport, id)) = found {
        transport.cancel(id);
    }
}

/// Tests that run many turns hold this for each turn, so another test's `cancel_all` can't stop them.
#[cfg(test)]
pub static CANCELS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Cancels every running turn and forgets the finished ones, for a lock or for turning the assistant off.
/// A cancelled turn records its end when its thread returns.
pub fn cancel_all() {
    #[cfg(test)]
    let _held = CANCELS.write().unwrap_or_else(|e| e.into_inner());
    let running: Vec<_> = {
        let mut all = turns();
        all.retain(|_, t| !t.view.done);
        all.values().map(|t| (Arc::clone(&t.transport), t.id)).collect()
    };
    for (transport, id) in running {
        transport.cancel(id);
    }
}

/// The turn so far in one conversation.
pub fn view(conversation: &str) -> Option<TurnView> {
    turns().get(conversation).map(|t| t.view.clone())
}

/// What sends each delta to the page.
pub fn emitter<R: tauri::Runtime>(app: tauri::AppHandle<R>) -> impl Fn(&Delta) + Send + 'static {
    use tauri::Emitter;
    move |delta| {
        // A closed window misses the event, and the page reads the turn again when it opens.
        let _ = app.emit(EVENT, delta);
    }
}

#[tauri::command]
pub async fn ai_turn(shared: App<'_>, conversation: String) -> Result<Option<TurnView>> {
    read(&shared, move |_| Ok(view(&conversation))).await
}

// MARK: cached lists

/// One zero-retention endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Endpoint {
    pub model: String,
    /// The full provider slug with its variant and region, `provider[/variant][/region]`, as
    /// `provider.only` takes it.
    pub provider: String,
    pub safety_retention: bool,
    pub tools: bool,
    pub structured: bool,
}

/// One model and its prices, in US dollars per token.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub context: u64,
    pub prompt: f64,
    pub completion: f64,
    pub tools: bool,
    pub structured: bool,
}

/// A slug from OpenRouter that goes back out in a request: lower-case letters, digits and `-_./:`.
fn slug(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let ok = !text.is_empty()
        && text.len() <= 120
        && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_./:".contains(&b));
    ok.then(|| text.to_owned())
}

fn supports(entry: &Value, parameter: &str) -> bool {
    entry["supported_parameters"].as_array().is_some_and(|all| all.iter().any(|p| p == parameter))
}

fn parse_zdr(value: &Value) -> std::result::Result<Vec<Endpoint>, Failure> {
    let data = value["data"].as_array().ok_or(Failure::Malformed)?;
    Ok(data
        .iter()
        .filter_map(|e| {
            Some(Endpoint {
                model: slug(&e["model_id"])?,
                provider: slug(&e["tag"])?,
                // A missing flag counts as Safety Retention, so the endpoint is left out.
                safety_retention: e["safety_retention"].as_bool().unwrap_or(true),
                tools: supports(e, "tools"),
                structured: supports(e, "structured_outputs"),
            })
        })
        .collect())
}

fn price(value: &Value) -> Option<f64> {
    let price: f64 = value.as_str()?.parse().ok()?;
    (price.is_finite() && price >= 0.0).then_some(price)
}

fn parse_models(value: &Value) -> std::result::Result<Vec<Model>, Failure> {
    let data = value["data"].as_array().ok_or(Failure::Malformed)?;
    Ok(data
        .iter()
        .filter_map(|m| {
            Some(Model {
                id: slug(&m["id"])?,
                name: m["name"].as_str().unwrap_or_default().chars().take(120).collect(),
                context: m["context_length"].as_u64().unwrap_or(0),
                prompt: price(&m["pricing"]["prompt"])?,
                completion: price(&m["pricing"]["completion"])?,
                tools: supports(m, "tools"),
                structured: supports(m, "structured_outputs"),
            })
        })
        .collect())
}

/// One list, fetched at most once a day.
struct Cached<T> {
    fetched: Option<u64>,
    list: Vec<T>,
}

/// One list behind its own lock. The lock is never held during a request, so a slow refresh doesn't hold
/// up a reader of the other list or of a fresh one; two callers that both find it old may both refresh.
struct Cache<T>(Mutex<Cached<T>>);

impl<T: Clone> Cache<T> {
    const fn new() -> Self {
        Cache(Mutex::new(Cached { fetched: None, list: vec![] }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cached<T>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The list, refreshed if it is a day old. A refresh that fails leaves the old list, and says why.
    fn get(
        &self,
        now: u64,
        refresh: impl FnOnce() -> std::result::Result<Vec<T>, Failure>,
    ) -> std::result::Result<Listed<T>, Failure> {
        {
            let cached = self.lock();
            if cached.fetched.is_some_and(|at| at <= now && now - at < CACHE_SECONDS) {
                return Ok(Listed { list: cached.list.clone(), stale: None });
            }
        }
        let refreshed = refresh();
        let mut cached = self.lock();
        match refreshed {
            Ok(list) => {
                cached.fetched = Some(now);
                cached.list = list;
                Ok(Listed { list: cached.list.clone(), stale: None })
            }
            Err(failure) if cached.fetched.is_some() => {
                Ok(Listed { list: cached.list.clone(), stale: Some(failure) })
            }
            Err(failure) => Err(failure),
        }
    }
}

/// A cached list. `stale` says why it is older than a day: the refresh failed.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed<T> {
    pub list: Vec<T>,
    pub stale: Option<Failure>,
}

/// Why there is no ZDR list to route by. Callers fail closed on either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoZdr {
    /// The list is older than a day and the refresh failed.
    Stale(Failure),
    /// It was never fetched, and the fetch failed.
    Unfetched(Failure),
}

/// The ZDR endpoint list and the model list, kept in memory. Each list has its own lock, held only while
/// it is read or replaced, never during a request.
pub struct Catalog {
    zdr: Cache<Endpoint>,
    models: Cache<Model>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new()
    }
}

impl Catalog {
    pub const fn new() -> Self {
        Catalog { zdr: Cache::new(), models: Cache::new() }
    }

    /// The ZDR endpoints, at most a day old. A list that is older and can't be refreshed is refused.
    pub fn zdr(&self, t: &dyn Transport, now: u64) -> std::result::Result<Vec<Endpoint>, NoZdr> {
        match self.zdr.get(now, || parse_zdr(&call(t, next_id(), Route::Zdr)?)) {
            Ok(Listed { list, stale: None }) => Ok(list),
            // The cache keeps the old list, but routing may not use it.
            Ok(Listed { stale: Some(failure), .. }) => Err(NoZdr::Stale(failure)),
            Err(failure) => Err(NoZdr::Unfetched(failure)),
        }
    }

    /// The models and prices. An old list stays usable for display, marked stale.
    pub fn models(&self, t: &dyn Transport, now: u64) -> std::result::Result<Listed<Model>, Failure> {
        self.models.get(now, || parse_models(&call(t, next_id(), Route::Models)?))
    }
}

/// This device's catalog.
pub static CATALOG: Catalog = Catalog::new();

#[cfg(test)]
pub mod fake;

#[cfg(test)]
mod tests;

/// Swift's own refusals. Each returns before a connection opens, so no test reaches the network. They live
/// here because no other file may name `ns_ai_request`.
#[cfg(test)]
mod swift {
    use std::ffi::{CString, c_char, c_void};

    use super::*;

    unsafe extern "C" {
        fn ns_ai_allowed(method: *const c_char, url: *const c_char) -> bool;
        fn ns_ai_redirect_outcome() -> i32;
    }

    #[test]
    fn swift_allows_only_the_listed_routes_on_the_one_host() {
        let allowed = |method: &str, url: &str| unsafe {
            ns_ai_allowed(CString::new(method).unwrap().as_ptr(), CString::new(url).unwrap().as_ptr())
        };
        let base = "https://openrouter.ai";
        for route in [Route::Key, Route::Zdr, Route::Models] {
            assert!(allowed(route.method(), &format!("{base}{}", route.path())), "{}", route.path());
            assert!(!allowed("POST", &format!("{base}{}", route.path())), "{}", route.path());
        }
        assert!(allowed("POST", "https://openrouter.ai/api/v1/chat/completions"));
        assert!(allowed("POST", "HTTPS://OPENROUTER.AI/api/v1/chat/completions"));
        assert!(allowed("POST", "https://openrouter.ai/api/v1/auth/keys"));
        for (method, bad) in [
            ("GET", "https://openrouter.ai/api/v1/chat/completions"),
            ("PUT", "https://openrouter.ai/api/v1/chat/completions"),
            ("GET", "https://openrouter.ai/api/v1/auth/keys"),
            ("GET", "https://openrouter.ai/api/v1/credits"),
            ("GET", "https://openrouter.ai/api/v1/models/user"),
            ("GET", "https://openrouter.ai/api/v1/models"),
            ("GET", "https://openrouter.ai/api/v1/models?zdr=true"),
            (
                "GET",
                "https://openrouter.ai/api/v1/models?supported_parameters=tools,structured_outputs&zdr=true&x=1",
            ),
            (
                "GET",
                "https://openrouter.ai/api/v1/models?supported_parameters=tools,structured_outputs&zdr=true#top",
            ),
            ("GET", "https://openrouter.ai/api/v1/key?zdr=true"),
            ("GET", "https://openrouter.ai/api/v1/../v1/models"),
            ("GET", "https://openrouter.ai/api/v1/models/"),
            ("POST", "http://openrouter.ai/api/v1/chat/completions"),
            ("POST", "https://openrouter.ai:8443/api/v1/chat/completions"),
            ("POST", "https://someone@openrouter.ai/api/v1/chat/completions"),
            ("POST", "https://eu.openrouter.ai/api/v1/chat/completions"),
            ("POST", "https://openrouter.ai.example.com/api/v1/chat/completions"),
            ("POST", "https://example.com/api/v1/chat/completions"),
        ] {
            assert!(!allowed(method, bad), "{method} {bad}");
        }
    }

    #[test]
    fn swift_refuses_every_redirect() {
        assert_eq!(unsafe { ns_ai_redirect_outcome() }, -2);
    }

    extern "C" fn no_chunk(_: *mut c_void, _: *const u8, _: isize) {
        panic!("a refused request handed over a chunk");
    }

    /// The status Swift gives a request it refuses before it reads the key or opens a connection.
    fn refused(method: &str, path: &str, body: &[u8]) -> i32 {
        let (method, path) = (CString::new(method).unwrap(), CString::new(path).unwrap());
        let (mut status, mut retry, mut len) = (0, 0, 0);
        let error = unsafe {
            ns_ai_request(
                next_id(),
                method.as_ptr(),
                path.as_ptr(),
                if body.is_empty() { std::ptr::null() } else { body.as_ptr() },
                body.len() as isize,
                std::ptr::null_mut(),
                no_chunk,
                &mut status,
                &mut retry,
                &mut len,
            )
        };
        assert!(error.is_null() && len == 0);
        status
    }

    #[test]
    fn swift_refuses_a_wrong_method_an_unlisted_path_and_a_large_body() {
        assert_eq!(refused("GET", "/api/v1/chat/completions", b""), -5);
        assert_eq!(refused("GET", "/api/v1/credits", b""), -5);
        assert_eq!(refused("GET", "/api/v1/models", b""), -5, "the model list has its fixed query");
        assert_eq!(refused("GET", "/api/v1/models?zdr=true", b""), -5);
        assert_eq!(refused("GET", "/api/v1/key?x=1", b""), -5);
        assert_eq!(refused("POST", "/api/v1/responses", b"{}"), -5);
        assert_eq!(refused("GET", "/api/v1/models", b"{}"), -5, "a GET carries no body");
        assert_eq!(refused("POST", "/api/v1/chat/completions", b""), -5, "a POST carries one");
        assert_eq!(refused("POST", "/api/v1/chat/completions", &vec![b' '; 2 * 1024 * 1024 + 1]), -6);
    }

    #[test]
    fn the_codes_match_the_failures() {
        let swift = std::fs::read_to_string("swift/shared/AiRequest.swift").unwrap();
        for (name, code) in [
            ("failed", -1),
            ("redirected", -2),
            ("tooLarge", -3),
            ("timedOut", -4),
            ("refusedRoute", -5),
            ("bodyTooLarge", -6),
            ("noKey", -7),
            ("cancelled", -8),
        ] {
            assert!(swift.contains(&format!("private let {name}: Int32 = {code}\n")), "{name}");
        }
        for route in [Route::Key, Route::Zdr] {
            assert!(swift.contains(&format!("(\"GET\", \"{}\", nil)", route.path())), "{}", route.path());
        }
        let (path, query) = Route::Models.path().split_once('?').unwrap();
        assert!(swift.contains(&format!("(\"GET\", \"{path}\", modelsQuery)")));
        assert!(swift.contains(&format!("private let modelsQuery = \"{query}\"\n")));
        assert!(swift.contains("private let chat = \"/api/v1/chat/completions\""));
    }
}
