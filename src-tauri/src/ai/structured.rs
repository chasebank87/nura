//! One structured call (spec §6.1): the digest narration or a news quarantine batch. It goes the way a chat
//! call goes, through `Outbound`, the tripwire, an `ai_egress` row and the monthly budget, but with no tools,
//! `stream: false` and a strict JSON schema for the reply. Each call gets a fresh session id.
//!
//! The reply is only parsed here. The caller checks it against its schema and its own rules.

use std::time::Duration;

use chrono::NaiveDate;
use serde_json::Value;

use super::{
    budget::Ask,
    outbound::{Blocked, MAX_TOKENS, Outbound, Routing},
    sent::{self, Attempt, Call, Db},
    transport::{Catalog, Model, Transport},
    vault_index,
};
use crate::error::Result;

/// What a structured call runs against. The app passes the open vault and OpenRouter; tests pass a
/// connection and a fake transport.
pub struct Env<'a, D: Db> {
    pub db: &'a D,
    pub transport: &'a dyn Transport,
    pub catalog: &'a Catalog,
    pub today: NaiveDate,
    /// Unix seconds.
    pub now: i64,
    /// False once the vault locked or the call should stop.
    pub alive: &'a (dyn Fn() -> bool + Sync),
    /// Sleeps before a retry. False when the retry is ruled out.
    pub wait: &'a (dyn Fn(Duration) -> bool + Sync),
}

/// Why a structured call gave no reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// The assistant is off on this device, or the vault locked.
    Off,
    /// No zero-retention endpoint or price list, or OpenRouter couldn't be reached for them.
    NoRoute,
    /// The tripwire found vault data in the body. Nothing was sent, and the same input is blocked again.
    Tripwire,
    /// Stopped before the handoff: a builder check, the budget or the log. Nothing was sent.
    NotSent,
    /// Sent, and the reply failed or came after a lock.
    Unanswered,
    /// The reply's content wasn't JSON.
    Unreadable,
}

/// A fresh session id for one structured call.
pub(super) fn session() -> String {
    let mut bytes = [0u8; 16];
    let _ = super::draw(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where structured calls may go now: the model the user picked and its fallback, on zero-retention
/// endpoints that take structured outputs, and the prices for the reserve. Fails closed like a chat.
pub fn route<D: Db>(env: &Env<D>) -> std::result::Result<(Routing, Vec<Model>), Failed> {
    let model = env.db.write(|db| super::prefs::model(db)).map_err(|_| Failed::Off)?;
    let now = env.now as u64;
    let endpoints = env.catalog.zdr(env.transport, now).map_err(|_| Failed::NoRoute)?;
    let routing = Routing::with_model(&endpoints, &session(), &model).ok_or(Failed::NoRoute)?;
    let prices = env.catalog.models(env.transport, now).map_err(|_| Failed::NoRoute)?.list;
    Ok((routing, prices))
}

/// The same endpoints with a fresh session, for the next call of a run.
pub fn fresh(routing: &Routing) -> Routing {
    routing.with_session(session())
}

/// Builds and sends one structured call, and parses its reply's content. `build` makes the body once the
/// vault's indexes are fresh, so a record added since unlock is in the tripwire's scan.
pub fn call<D: Db>(
    env: &Env<D>,
    routing: &Routing,
    prices: &[Model],
    build: impl FnOnce() -> std::result::Result<Outbound, Blocked>,
) -> std::result::Result<Value, Failed> {
    let built = env.db.write(|db| -> Result<Option<std::result::Result<Outbound, Blocked>>> {
        if !(env.alive)() || !super::enabled(db)? {
            return Ok(None);
        }
        vault_index::refresh(db)?;
        Ok(Some(build()))
    });
    let body = match built {
        Ok(Some(body)) => body,
        _ => return Err(Failed::Off),
    };
    let call = Call {
        ask: Ask { models: routing.models().to_vec(), max_tokens: MAX_TOKENS, web_searches: 0 },
        routing: Some(routing.provider()),
        today: env.today,
        at: env.now,
        ..Call::default()
    };
    let mut wait = |d: Duration| (env.alive)() && (env.wait)(d) && (env.alive)();
    let attempt = sent::send_with_retries(
        env.db,
        env.transport,
        prices,
        &call,
        body.as_ref().map_err(|b| *b),
        env.alive,
        &mut wait,
        &mut |_| {},
    );
    let streamed = match attempt {
        Attempt::Attempted { streamed, .. } => streamed,
        Attempt::Blocked { blocked: Blocked::Tripwire(_), .. } => return Err(Failed::Tripwire),
        Attempt::Blocked { .. } | Attempt::Held(_) => return Err(Failed::NotSent),
    };
    if streamed.failure.is_some() || !(env.alive)() {
        return Err(Failed::Unanswered);
    }
    serde_json::from_str(&streamed.text).map_err(|_| Failed::Unreadable)
}

/// What the narration and quarantine tests share: the cached lists, a scripted reply and the bodies sent.
/// No request leaves the machine.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Mutex;

    use chrono::NaiveDate;
    use rusqlite::Connection;
    use serde_json::{Value, json};

    use super::Env;
    use crate::ai::transport::{
        Catalog, Route,
        fake::{Fake, Script},
    };

    fn fixture(name: &str) -> Value {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ai-fixtures/agent-turns.json");
        let all: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        all[name].clone()
    }

    /// The ZDR list and the model list, as a fresh catalog asks for them first.
    pub(crate) fn lists() -> Vec<Script> {
        ["zdr", "models"].map(|n| Script::body(200, &fixture(n).to_string())).into()
    }

    /// A 200 completion whose message content is this JSON, written as text, as `stream: false` returns it.
    pub(crate) fn reply(content: &Value) -> Script {
        reply_text(&content.to_string())
    }

    pub(crate) fn reply_text(content: &str) -> Script {
        let body = json!({
            "id": "gen-test-1",
            "model": "anthropic/claude-haiku-5.5",
            "provider": "Amazon Bedrock",
            "choices": [{ "index": 0, "message": { "role": "assistant", "content": content } }],
            "usage": { "prompt_tokens": 400, "completion_tokens": 200, "cost": 0.0004 },
        });
        Script::body(200, &body.to_string())
    }

    /// The chat completion bodies the fake was sent, as JSON.
    pub(crate) fn chats(fake: &Fake) -> Vec<Value> {
        fake.sent()
            .into_iter()
            .filter(|(_, path, _)| *path == Route::CHAT_PATH)
            .map(|(_, _, body)| serde_json::from_slice(&body).unwrap())
            .collect()
    }

    /// The user message of a structured body: the wire JSON it carries.
    pub(crate) fn input(body: &Value) -> Value {
        serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap()
    }

    /// Runs `work` against this vault and fake on a fixed day, with a fresh catalog and no retry sleeps.
    pub(crate) fn with<T>(
        db: &Mutex<Connection>,
        fake: &Fake,
        today: NaiveDate,
        work: impl FnOnce(&Env<Mutex<Connection>>) -> T,
    ) -> T {
        let catalog = Catalog::new();
        let alive = || true;
        let wait = |_: std::time::Duration| false;
        let env = Env {
            db,
            transport: fake,
            catalog: &catalog,
            today,
            now: 1_796_644_800,
            alive: &alive,
            wait: &wait,
        };
        work(&env)
    }
}
