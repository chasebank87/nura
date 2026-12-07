//! Nura's tools for other AI apps on the Mac, through the `nura-mcp` stdio relay (spec §9.2, ADR point 10).
//!
//! `nura-mcp` speaks MCP to the app that launched it and relays each tool call over a Unix socket to the
//! running Nura (`socket`). It never opens the vault and holds no secret. This module is the app's side of
//! that relay, and holds every rule a call meets before its result goes back:
//!
//! - It fails closed: with the vault locked, the assistant off or this switch off, every call gets `CLOSED`.
//! - Only tools marked MCP "yes" or "counts only" are listed or run. A call to any other tool is refused and
//!   logged. "Counts only" results lose their set handles.
//! - A client is the code signature of the app that launched the helper, never the name it gives itself.
//!   The user allows or denies each signer once; an app that can't be verified is asked about every session
//!   and never stored.
//! - Tighter release rules than the in-app agent: one filter dimension, periods snapped to a month, quarter
//!   or plan year, a ledger per client per day, 200 aggregate calls a day and 60 calls a minute. Every
//!   unverified app shares one ledger and one set of limits, so reconnecting doesn't reset them.
//! - Each result passes the tripwire and gets an `ai_egress` row with the client's verified name. The
//!   JSON-RPC traffic itself isn't kept.

#[cfg(target_os = "macos")]
pub mod helper;
#[cfg(target_os = "macos")]
pub mod signer;
#[cfg(target_os = "macos")]
pub mod socket;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};

use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    budget,
    outbound::{CallId, Sent},
    sent::Db,
    tools::{self, Code, Ctx, Mcp, Tool, app},
    tripwire::{self, Scan},
    vault_index,
};
use crate::{
    app::{App, read, write},
    error::{AppError, Result},
    records::{Batch, ai_mcp, ai_sent, settings},
};

/// The switch. It stays on this device, and is off until the user turns it on.
pub const ENABLED: &str = "ai.mcp_enabled";

/// The answer to every call while Nura can't serve one: not running, locked, or switched off.
pub const CLOSED: &str = "Open Nura and unlock it to use these tools.";
/// The answer to an app the user didn't allow.
pub const DENIED: &str = "This app isn't allowed to use Nura's tools. Remove it under Other AI apps in Nura's Settings to be asked again.";
/// The answer to a result the tripwire stopped.
pub const BLOCKED: &str = "Nura stopped this result because it held a customer's details. Nothing was sent.";

/// Calls a client may make in one minute.
pub const PER_MINUTE: usize = 60;
/// Aggregate calls a client may make in one day.
pub const PER_DAY: u32 = 200;

/// Whether the user turned the relay on for this device. A missing or unknown value means off.
pub fn on(db: &Connection) -> Result<bool> {
    Ok(settings::get(db, ENABLED)?.as_deref() == Some("1"))
}

pub fn turn(db: &Connection, on: bool) -> Result<()> {
    settings::set(db, ENABLED, if on { "1" } else { "0" })
}

// MARK: the tools

/// Whether MCP offers a tool of `registry`: marked "yes" or "counts only", and read-only.
fn offered_in<'a>(registry: &'a [Tool], name: &str) -> Option<&'a Tool> {
    registry.iter().find(|t| t.name == name && t.mcp != Mcp::No && t.read_only && !t.open_world)
}

pub fn offered(name: &str) -> bool {
    offered_in(tools::TOOLS, name).is_some()
}

/// Whether a call counts toward the daily cap: every offered tool that reads the book.
fn aggregate(name: &str) -> bool {
    !tools::PUBLIC.contains(&name)
}

/// The input schema MCP lists for a tool: `book_breakdown` takes no `in` set and one filter.
fn input_schema(tool: &Tool) -> Value {
    let mut schema = (tool.input)();
    if tool.name == "book_breakdown"
        && let Some(properties) = schema["properties"].as_object_mut()
    {
        properties.remove("in");
        if let Some(filter) = properties.get_mut("filter") {
            filter["maxItems"] = json!(1);
        }
    }
    if tool.name == "market_news"
        && let Some(scope) = schema["properties"]["scope"]["enum"].as_array_mut()
    {
        scope.retain(|s| s != "my_areas");
    }
    schema
}

/// What `tools/list` returns: each offered tool with its description, input schema and hints. There is no
/// output schema, because "counts only" results drop fields the in-app schema requires.
pub fn listed() -> Vec<Value> {
    tools::TOOLS
        .iter()
        .filter(|t| offered(t.name))
        .map(|t| {
            json!({
                "name": t.name,
                "description": tools::description(t.name),
                "inputSchema": input_schema(t),
                "annotations": { "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
            })
        })
        .collect()
}

/// The arguments as MCP allows them, or the fixed code that refuses them. Periods snap: `ytd` becomes the
/// plan year it is in.
fn restrict(name: &str, args: Value, today: NaiveDate) -> std::result::Result<Value, Code> {
    let mut args = match args {
        Value::Null => json!({}),
        Value::Object(_) => args,
        _ => return Err(Code::InvalidInput),
    };
    if name == "book_breakdown" {
        if args.get("in").is_some() {
            return Err(Code::InvalidInput);
        }
        if args["filter"].as_array().is_some_and(|f| f.len() > 1) {
            return Err(Code::TooManyFilters);
        }
    }
    if name == "market_news" && args["scope"] == "my_areas" {
        return Err(Code::InvalidInput);
    }
    if args["period"] == "ytd" {
        args["period"] = json!({ "plan_year": today.year() });
    }
    Ok(args)
}

/// Takes out every set handle, as "counts only" results go without them.
fn counts_only(value: &mut Value) {
    let set = |v: &Value| v.as_str().is_some_and(|s| s.starts_with("s_"));
    match value {
        Value::Object(map) => {
            map.retain(|_, v| !set(v));
            map.values_mut().for_each(counts_only);
        }
        Value::Array(items) => {
            items.retain(|v| !set(v));
            items.iter_mut().for_each(counts_only);
        }
        _ => {}
    }
}

// MARK: clients

/// A verified code signature: the team and code identifier the system checked, with the app's name and the
/// organization its certificate names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signer {
    pub team: String,
    pub id: String,
    pub name: String,
    pub org: Option<String>,
}

/// What the helper says when it connects: the signer of the app that launched it, if the system could
/// verify one, and that app's path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub signer: Option<Signer>,
    pub path: String,
}

/// The ledger, daily cap and minute every unverified app shares. Its pairing lasts one session, but a new
/// session doesn't start a new ledger or reset the limits.
pub const UNVERIFIED: &str = "unverified";

/// Who a session's calls come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    /// The pairing key: `TEAM:identifier` for a verified signer, a per-session key otherwise.
    pub key: String,
    /// The name the pairing dialog, Settings and "What Nura sent" show.
    pub name: String,
    pub verified: bool,
}

impl Client {
    /// Whose ledger, daily cap and minute a call counts against: the signer's, or the one every unverified
    /// app shares.
    pub fn ledger(&self) -> &str {
        if self.verified { &self.key } else { UNVERIFIED }
    }

    /// The client a helper names. `trusted` says the socket's peer is Nura's own signed helper; without it
    /// the signer it claims is ignored.
    pub fn of(hello: &Hello, trusted: bool, session: &str) -> Client {
        match &hello.signer {
            Some(s) if trusted && !s.team.is_empty() && !s.id.is_empty() => Client {
                key: format!("{}:{}", s.team, s.id),
                name: format!("{} (signed by {})", s.name, s.org.as_deref().unwrap_or(&s.team)),
                verified: true,
            },
            _ => Client {
                key: format!("unverified:{session}"),
                name: format!(
                    "Unverified app ({})",
                    if hello.path.is_empty() { "unknown" } else { &hello.path }
                ),
                verified: false,
            },
        }
    }
}

/// One connection from the helper.
pub struct Session {
    pub client: Client,
    /// An unverified app's answer, for this session only.
    allowed: Option<bool>,
}

impl Session {
    pub fn new(client: Client) -> Self {
        Session { client, allowed: None }
    }
}

/// Asks the user whether an app may use the tools.
pub trait Ask: Send + Sync {
    fn pair(&self, prompt: &str) -> bool;
}

/// The pairing dialog's words (spec §9.2).
pub fn prompt(name: &str) -> String {
    format!(
        "{name} wants to read your book's totals and public plan data. It sends what it reads to its own AI \
         provider, which may keep it."
    )
}

/// One dialog at a time, so two calls from a new app ask once.
static ASKING: Mutex<()> = Mutex::new(());

/// Whether the session's app may call, asking the user the first time.
fn paired<D: Db>(db: &D, ask: &dyn Ask, session: &mut Session) -> Result<bool> {
    let client = session.client.clone();
    if !client.verified {
        if session.allowed.is_none() {
            let _one = ASKING.lock().unwrap_or_else(|e| e.into_inner());
            session.allowed = Some(ask.pair(&prompt(&client.name)));
        }
        return Ok(session.allowed == Some(true));
    }
    if let Some(found) = db.write(|db| ai_mcp::client(db, &client.key))? {
        return Ok(found.allowed);
    }
    let _one = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    // Another call may have asked while this one waited.
    if let Some(found) = db.write(|db| ai_mcp::client(db, &client.key))? {
        return Ok(found.allowed);
    }
    let allowed = ask.pair(&prompt(&client.name));
    db.write(|db| ai_mcp::decide(db, &client.key, &client.name, allowed))?;
    Ok(allowed)
}

/// One client's last minute: the calls it made, and when a refusal was last logged.
#[derive(Default)]
struct Minute {
    calls: VecDeque<i64>,
    logged: Option<i64>,
}

/// Whether a call may go ahead in its minute.
#[derive(Debug, PartialEq, Eq)]
enum Take {
    Yes,
    /// Refused, and the first refusal of the minute, so it gets an `ai_egress` row.
    Refused,
    /// Refused again in the same minute. The client gets the same answer, but no row is written, so a
    /// client that keeps calling can't fill the log.
    Again,
}

/// The calls of the last minute, per client.
#[derive(Default)]
pub struct Limits {
    minute: Mutex<HashMap<String, Minute>>,
}

impl Limits {
    /// Counts a call at `now` (Unix seconds), unless the client already made `PER_MINUTE` in the minute
    /// before it.
    fn take(&self, key: &str, now: i64) -> Take {
        let mut all = self.minute.lock().unwrap_or_else(|e| e.into_inner());
        let minute = all.entry(key.to_owned()).or_default();
        while minute.calls.front().is_some_and(|at| *at <= now - 60) {
            minute.calls.pop_front();
        }
        if minute.calls.len() >= PER_MINUTE {
            if minute.logged.is_some_and(|at| at > now - 60) {
                return Take::Again;
            }
            minute.logged = Some(now);
            return Take::Refused;
        }
        minute.calls.push_back(now);
        Take::Yes
    }
}

// MARK: a call

/// What goes back to the helper for one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    #[serde(rename = "isError")]
    pub is_error: bool,
    pub text: String,
}

impl Reply {
    fn error(text: &str) -> Reply {
        Reply { is_error: true, text: text.to_owned() }
    }

    pub fn closed() -> Reply {
        Reply::error(CLOSED)
    }
}

/// A refusal in the shape tools give it.
fn refusal(code: &str) -> Value {
    json!({ "status": "error", "error": code })
}

/// Where and when a call runs.
pub struct Call<'a> {
    pub registry: &'a [Tool],
    pub ask: &'a dyn Ask,
    pub limits: &'a Limits,
    pub now: i64,
    pub today: NaiveDate,
}

/// Answers one `tools/call`. Locked, off and failed calls get `CLOSED`.
pub fn call<D: Db>(db: &D, at: &Call, session: &mut Session, name: &str, args: Value) -> Reply {
    match answer(db, at, session, name, args) {
        Ok(reply) => reply,
        Err(_) => Reply::closed(),
    }
}

fn answer<D: Db>(db: &D, at: &Call, session: &mut Session, name: &str, args: Value) -> Result<Reply> {
    if !db.write(|db| Ok(super::enabled(db)? && on(db)?))? {
        return Ok(Reply::closed());
    }
    let client = session.client.clone();
    let conversation = ai_mcp::conversation_id(client.ledger(), &at.today.to_string());
    // Every call counts toward the minute, a call to a tool MCP doesn't offer too, so no client can write
    // rows faster than the limit.
    match at.limits.take(client.ledger(), at.now) {
        Take::Yes => {}
        Take::Refused => {
            return db.write(|db| log(db, at, &client, name, &conversation, &refusal("too_many_calls")));
        }
        Take::Again => return Ok(Reply::error(&refusal("too_many_calls").to_string())),
    }
    let Some(tool) = offered_in(at.registry, name) else {
        // Red-team 18: `describe` and the rest aren't offered, and a call to one is refused and logged.
        return db.write(|db| log(db, at, &client, name, &conversation, &refusal("unknown_tool")));
    };
    if !paired(db, at.ask, session)? {
        return Ok(Reply::error(DENIED));
    }
    db.write(|db| {
        if aggregate(tool.name) {
            let counted: Vec<&str> = at.registry.iter().map(|t| t.name).filter(|n| aggregate(n)).collect();
            if ai_sent::count_in(db, &conversation, &counted)? >= PER_DAY {
                return log(db, at, &client, tool.name, &conversation, &refusal("daily_limit"));
            }
        }
        let checked = restrict(tool.name, args, at.today)
            .map_err(code_of)
            .and_then(|args| Sent::checked(&(tool.input)(), args).ok_or_else(|| code_of(Code::InvalidInput)));
        let mut result = match checked {
            Err(code) => refusal(&code),
            Ok(args) => run(db, at, &client, tool, &args)?,
        };
        if tool.mcp == Mcp::CountsOnly {
            counts_only(&mut result);
        }
        if client.verified {
            ai_mcp::used(db, &client.key, &client.name, at.now)?;
        }
        log(db, at, &client, tool.name, &conversation, &result)
    })
}

fn code_of(code: Code) -> String {
    serde_json::to_value(code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Runs a tool in the client's conversation of the day, in a batch of its own.
fn run(db: &mut Connection, at: &Call, client: &Client, tool: &Tool, args: &Sent) -> Result<Value> {
    let batch = Batch::begin(db, "Nura")?;
    let conversation = ai_mcp::conversation(&batch, client.ledger(), &at.today.to_string())?;
    let id = CallId::new();
    let ctx = Ctx::new(&batch, &conversation, id.as_str(), at.today)?.on(at.now, &app::NO_DEVICE);
    let result = (tool.run)(&ctx, args.value().clone());
    drop(ctx);
    match result {
        Ok(sent) => {
            batch.commit(None)?;
            Ok(sent.value().clone())
        }
        Err(AppError::Locked) => Err(AppError::Locked),
        Err(_) => Ok(refusal(&code_of(Code::ToolFailed))),
    }
}

/// Scans a result, writes its `ai_egress` row and gives the reply. A result the tripwire stops gets a
/// `blocked` row with the kind of match and no bytes, and the client gets `BLOCKED`.
fn log(
    db: &Connection,
    at: &Call,
    client: &Client,
    name: &str,
    conversation: &str,
    result: &Value,
) -> Result<Reply> {
    let text = result.to_string();
    let month = budget::month_of(at.today);
    let row = |body, status, code| ai_sent::New {
        at: at.now,
        month: &month,
        destination: &client.name,
        path: name,
        body,
        routing: None,
        requested_model: None,
        status,
        code,
        suppressed: 0,
        redactions: "{}",
        reserve: 0.0,
        retry: false,
        conversation: Some(conversation),
        turn: None,
    };
    let indexes = vault_index::refresh(db)?;
    match tripwire::scan(text.as_bytes(), &indexes.vault, &indexes.free) {
        Ok(()) => {
            ai_sent::record(db, &row(Some(&text), "sent", None))?;
            Ok(Reply { is_error: result["status"] == "error", text })
        }
        Err(scan) => {
            let code = match scan {
                Scan::Hit(found) => found.code(),
                Scan::Unreadable => "unreadable",
            };
            ai_sent::record(db, &row(None, "blocked", Some(code)))?;
            Ok(Reply::error(BLOCKED))
        }
    }
}

// MARK: the app

/// The pairing dialog, Allow or Deny.
#[cfg(target_os = "macos")]
pub struct Dialog(pub tauri::AppHandle);

#[cfg(target_os = "macos")]
impl Ask for Dialog {
    fn pair(&self, prompt: &str) -> bool {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
        self.0
            .dialog()
            .message(prompt)
            .title("Nura")
            .buttons(MessageDialogButtons::OkCancelCustom("Allow".into(), "Deny".into()))
            .blocking_show()
    }
}

/// Listens for the helper at launch. The socket stays open while the app runs; locked or switched off, it
/// answers `CLOSED`.
#[cfg(target_os = "macos")]
pub fn start(
    app_dir: &std::path::Path,
    shared: std::sync::Arc<crate::app::Shared>,
    handle: tauri::AppHandle,
) {
    use std::sync::Arc;
    let Ok(listener) = socket::bind(app_dir) else { return };
    let server = socket::Server {
        db: shared,
        ask: Arc::new(Dialog(handle)),
        peers: Arc::new(socket::Signed),
        limits: Limits::default(),
        registry: tools::TOOLS,
        clock: socket::clock,
    };
    socket::serve(listener, Arc::new(server));
}

// MARK: Settings

/// Settings › Other AI apps.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    /// Whether this device can run the relay: only the Mac.
    pub available: bool,
    pub on: bool,
    pub clients: Vec<ai_mcp::Client>,
    /// The helper's absolute path, for the `claude_desktop_config.json` snippet.
    pub helper: String,
}

/// The helper beside the app's own binary, in `Nura.app/Contents/MacOS/`.
fn helper_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("nura-mcp")))
        .map(|path| path.display().to_string())
        .unwrap_or_default()
}

pub fn status(db: &Connection) -> Result<Status> {
    let available = cfg!(target_os = "macos");
    Ok(Status {
        available,
        on: available && on(db)?,
        clients: ai_mcp::clients(db)?,
        helper: if available { helper_path() } else { String::new() },
    })
}

#[tauri::command]
pub async fn ai_mcp_status(shared: App<'_>) -> Result<Status> {
    read(&shared, status).await
}

/// Turns the relay on or off for this device. There is no relay on iOS.
#[tauri::command]
pub async fn ai_mcp_turn(shared: App<'_>, on: bool) -> Result<Status> {
    write(&shared, move |db| {
        turn(db, on && cfg!(target_os = "macos"))?;
        status(db)
    })
    .await
}

/// Removes a paired app, so it is asked about again on its next call.
#[tauri::command]
pub async fn ai_mcp_forget(shared: App<'_>, signer: String) -> Result<Status> {
    write(&shared, move |db| {
        ai_mcp::forget(db, &signer)?;
        status(db)
    })
    .await
}
