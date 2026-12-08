//! The turn loop on a scripted transport and a synthetic vault. No request leaves the machine, and every
//! name, number and key is invented. The scripts are in `tests/ai-fixtures/agent-turns.json`.

use std::{
    collections::{BTreeSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{
    ai::{
        figures::{Block, Inline, UNCHECKED},
        tools::{TOOLS, book, cms, schema as s},
        transport::{Catalog, Reply},
        wire::{Outcome, Period, Public, sanitize},
    },
    records::{ai_sent, assistant},
    row,
    vault::db::memory,
};

/// The scripts, by name.
fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ai-fixtures/agent-turns.json");
    let all: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    all[name].clone()
}

/// One scripted reply.
pub(crate) enum Play {
    /// A 200 JSON body, for the two lists.
    Body(Value),
    /// A 200 stream of these events, then `[DONE]`.
    Events(Value),
    /// A status with no stream, and its `Retry-After`.
    Status(u16, Option<u32>),
    /// Some stream bytes, then a status.
    Partial(usize, u16),
    Fail(Failure),
}

pub(crate) fn play(name: &str) -> Play {
    match name {
        "zdr" | "zdr_retention_only" | "models" => Play::Body(fixture(name)),
        _ => Play::Events(fixture(name)),
    }
}

/// A transport that plays scripts in order and fills in the handles a model would echo from the request.
#[derive(Default)]
pub(crate) struct Scripted {
    plays: Mutex<VecDeque<Play>>,
    sent: Mutex<Vec<(&'static str, Vec<u8>)>>,
    cancelled: Mutex<BTreeSet<u64>>,
}

impl Scripted {
    pub(crate) fn new(plays: impl IntoIterator<Item = Play>) -> Arc<Self> {
        Arc::new(Scripted { plays: Mutex::new(plays.into_iter().collect()), ..Scripted::default() })
    }

    /// The chat bodies sent, as JSON.
    pub(crate) fn chats(&self) -> Vec<Value> {
        let sent = self.sent.lock().unwrap();
        sent.iter()
            .filter(|(path, _)| *path == Route::CHAT_PATH)
            .map(|(_, body)| serde_json::from_slice(body).unwrap())
            .collect()
    }

    pub(crate) fn paths(&self) -> Vec<&'static str> {
        self.sent.lock().unwrap().iter().map(|(p, _)| *p).collect()
    }

    fn any_cancelled(&self) -> bool {
        !self.cancelled.lock().unwrap().is_empty()
    }
}

/// The first handle of a kind in the last message of a role.
fn handle_in(body: &Value, role: &str, prefix: &str) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let Some(last) = messages.iter().rev().find(|m| m["role"] == role) else { return String::new() };
    let text = last["content"].as_str().unwrap_or_default();
    let pattern = regex::Regex::new(&format!(r"\b{prefix}_[a-z2-7]{{6}}\b")).unwrap();
    pattern.find(text).map(|m| m.as_str().to_owned()).unwrap_or_default()
}

impl Transport for Scripted {
    fn send(
        &self,
        id: u64,
        route: Route,
        chunk: &mut dyn FnMut(&[u8]),
    ) -> std::result::Result<Reply, Failure> {
        let body = route.body().to_vec();
        self.sent.lock().unwrap().push((route.path(), body.clone()));
        let play = self.plays.lock().unwrap().pop_front().unwrap_or(Play::Fail(Failure::Offline));
        let cancelled = || self.cancelled.lock().unwrap().contains(&id);
        match play {
            Play::Fail(failure) => Err(failure),
            Play::Status(status, retry_after) => Ok(Reply { status, retry_after, error: vec![] }),
            Play::Body(value) => {
                chunk(value.to_string().as_bytes());
                Ok(Reply { status: 200, retry_after: None, error: vec![] })
            }
            Play::Partial(bytes, status) => {
                chunk(&vec![b' '; bytes]);
                Ok(Reply { status, retry_after: None, error: vec![] })
            }
            Play::Events(events) => {
                let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                for event in events.as_array().unwrap() {
                    if cancelled() {
                        return Err(Failure::Cancelled);
                    }
                    let text = event
                        .to_string()
                        .replace("{{f}}", &handle_in(&request, "tool", "f"))
                        .replace("{{src}}", &handle_in(&request, "tool", "src"))
                        .replace("{{s}}", &handle_in(&request, "tool", "s"))
                        .replace("{{pr}}", &handle_in(&request, "tool", "pr"))
                        .replace("{{cmp}}", &handle_in(&request, "tool", "cmp"))
                        .replace("{{p}}", &handle_in(&request, "user", "p"));
                    chunk(format!("data: {text}\n\n").as_bytes());
                }
                if cancelled() {
                    return Err(Failure::Cancelled);
                }
                chunk(b"data: [DONE]\n\n");
                Ok(Reply { status: 200, retry_after: None, error: vec![] })
            }
        }
    }

    fn cancel(&self, id: u64) {
        self.cancelled.lock().unwrap().insert(id);
    }
}

pub(crate) fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
}

/// What a test can change about a turn's surroundings.
pub(crate) struct Room {
    pub db: Mutex<Connection>,
    pub catalog: Catalog,
    pub registry: &'static [Tool],
    pub alive: Arc<AtomicBool>,
    pub waits: Mutex<Vec<Duration>>,
    /// The device the turns run on.
    pub device: Mutex<crate::ai::tools::app::Fake>,
}

impl Room {
    pub(crate) fn new(db: Connection) -> Self {
        crate::records::settings::set(&db, crate::ai::ENABLED, "1").unwrap();
        Room {
            db: Mutex::new(db),
            catalog: Catalog::new(),
            registry: TOOLS,
            alive: Arc::new(AtomicBool::new(true)),
            waits: Mutex::new(vec![]),
            device: Mutex::new(crate::ai::tools::app::Fake::default()),
        }
    }

    pub(crate) fn with(mut self, registry: &'static [Tool]) -> Self {
        self.registry = registry;
        self
    }

    /// Sends a message and runs its turn. `on_delta` sees each delta as it streams.
    pub(crate) fn ask_with(
        &self,
        t: &Arc<Scripted>,
        msg: Message,
        on_delta: &(dyn Fn(&Delta) + Sync),
    ) -> (String, End) {
        let (submitted, counts) = {
            let mut db = self.db.lock().unwrap();
            submit(&mut db, &msg).unwrap()
        };
        let Submitted::Started { conversation, turn } = submitted else { panic!("{submitted:?}") };
        (conversation.clone(), self.turn(t, &conversation, &turn, counts, on_delta))
    }

    pub(crate) fn turn(
        &self,
        t: &Arc<Scripted>,
        conversation: &str,
        turn: &str,
        counts: BTreeMap<&'static str, u32>,
        on_delta: &(dyn Fn(&Delta) + Sync),
    ) -> End {
        // Another test turning the assistant off cancels every running turn. It waits for this one.
        let _held = crate::ai::transport::CANCELS.read().unwrap_or_else(|e| e.into_inner());
        let alive = Arc::clone(&self.alive);
        let alive = move || alive.load(Ordering::SeqCst);
        let wait = |d: Duration| {
            self.waits.lock().unwrap().push(d);
            true
        };
        let device = self.device.lock().unwrap().clone();
        let env = Env {
            db: &self.db,
            transport: Arc::clone(t) as Arc<dyn Transport>,
            catalog: &self.catalog,
            registry: self.registry,
            today: today(),
            now: 1_796_500_000,
            alive: &alive,
            emit: on_delta,
            wait: &wait,
            device: &device,
        };
        run(&env, conversation, turn, counts)
    }

    pub(crate) fn ask(&self, t: &Arc<Scripted>, conversation: Option<&str>, text: &str) -> (String, End) {
        let msg = Message {
            conversation: conversation.map(str::to_owned),
            text: text.into(),
            confirm: true,
            ..Message::default()
        };
        self.ask_with(t, msg, &|_| {})
    }

    pub(crate) fn rows(&self) -> Vec<ai_sent::Listed> {
        let mut all = ai_sent::list(&self.db.lock().unwrap(), false, 100, 0).unwrap();
        all.reverse();
        all
    }

    pub(crate) fn view(&self, conversation: &str) -> View {
        view(&self.db.lock().unwrap(), conversation, today()).unwrap()
    }
}

/// The lists, then these chat replies.
pub(crate) fn scripted(chats: &[&str]) -> Arc<Scripted> {
    let mut plays = vec![play("zdr"), play("models")];
    plays.extend(chats.iter().map(|c| play(c)));
    Scripted::new(plays)
}

fn messages_of(body: &Value) -> String {
    body["messages"].to_string()
}

fn last_notice(room: &Room, conversation: &str) -> Option<Shown> {
    room.view(conversation).messages.last().and_then(|m| m.notice.clone())
}

fn spans(view: &View) -> Vec<Inline> {
    let last = view.messages.last().unwrap();
    last.blocks
        .iter()
        .flat_map(|b| match b {
            Block::Paragraph { spans } => spans.clone(),
            _ => vec![],
        })
        .collect()
}

#[test]
fn a_book_overview_call_then_an_answer_logs_two_requests_and_renders_figures_from_tokens() {
    let room = Room::new(book::tests::book());
    let t = scripted(&["overview_call", "overview_answer"]);
    let (talk, end) = room.ask(&t, None, "How is my book doing?");
    assert_eq!(end, End::Answered);
    assert_eq!(
        t.paths(),
        [
            "/api/v1/endpoints/zdr",
            "/api/v1/models?supported_parameters=tools,structured_outputs&zdr=true",
            Route::CHAT_PATH,
            Route::CHAT_PATH
        ]
    );

    let rows = room.rows();
    assert_eq!(rows.len(), 2, "one ai_egress row for each model call");
    assert!(rows.iter().all(|r| r.status == "response_received"), "{rows:?}");
    let chats = t.chats();
    assert_eq!(chats.len(), 2);
    // The second request carries the first call's checked arguments and its wire result.
    let second = messages_of(&chats[1]);
    assert!(second.contains("book_overview") && second.contains("\"role\":\"tool\""), "{second}");

    let view = room.view(&talk);
    assert_eq!(view.title.as_deref(), Some("How is my book doing?"));
    let answer = spans(&view);
    let figure = answer.iter().find_map(|s| match s {
        Inline::Figure { figure, .. } => Some(figure.clone()),
        _ => None,
    });
    let figure = figure.expect("the figure token renders from the stored result");
    assert!(!figure.text.is_empty() && figure.text != crate::ai::figures::CANT_SHOW, "{figure:?}");
    assert!(answer.iter().all(|s| !matches!(s, Inline::Unchecked { .. })), "{answer:?}");
    // The answer as stored keeps the token, never the value.
    let stored = assistant::messages(&room.db.lock().unwrap(), &talk).unwrap();
    let reply = stored.last().unwrap().parts.to_string();
    assert!(reply.contains("⟦f_"), "{reply}");
}

#[test]
fn the_request_body_has_the_spec_settings_and_one_cache_breakpoint() {
    let room = Room::new(memory());
    let t = scripted(&["answer"]);
    room.ask(&t, None, "When does the annual enrollment period end?");
    let body = &t.chats()[0];
    for absent in ["temperature", "parallel_tool_calls", "user", "plugins", "web_search_options", "usage"] {
        assert!(body.get(absent).is_none(), "{absent}");
    }
    let text = body.to_string();
    assert!(!text.contains("openrouter:web_search") && !text.contains("web_fetch"));
    assert_eq!(text.matches("cache_control").count(), 1);
    assert!(
        body["messages"][0]["content"][0]["cache_control"].is_object(),
        "the breakpoint follows the system prompt"
    );
    assert_eq!(body["model"], json!("anthropic/claude-haiku-5.5"));
    assert_eq!(body["models"], json!(["anthropic/claude-haiku-5.5", "deepseek/deepseek-v4.1-flash"]));
    assert_eq!((&body["stream"], &body["max_tokens"]), (&json!(true), &json!(1500)));
    assert_eq!(
        body["provider"],
        json!({
            "zdr": true, "data_collection": "deny", "only": ["amazon-bedrock", "fireworks/us"],
            "allow_fallbacks": false, "require_parameters": true
        }),
        "a Safety Retention endpoint and one without structured outputs are left out"
    );
    assert!(!text.contains("google-vertex"));
    let session = body["session_id"].as_str().unwrap();
    assert!(session.len() == 32 && session.bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn a_conversation_keeps_its_session_and_a_new_one_gets_another() {
    let room = Room::new(memory());
    let t = scripted(&["answer", "answer", "answer"]);
    let (talk, _) = room.ask(&t, None, "When does the annual enrollment period end?");
    room.ask(&t, Some(&talk), "And the next one?");
    room.ask(&t, None, "Which plans are new this year?");
    let sessions: Vec<Value> = t.chats().iter().map(|c| c["session_id"].clone()).collect();
    assert_eq!(sessions[0], sessions[1]);
    assert_ne!(sessions[0], sessions[2]);
}

#[test]
fn an_empty_zdr_list_sends_nothing_and_says_so() {
    let room = Room::new(memory());
    let t = Scripted::new([play("zdr_retention_only"), play("answer")]);
    let (talk, end) = room.ask(&t, None, "How many plans are in my county?");
    assert_eq!(end, End::Stopped(Notice::NoZdr));
    assert!(t.chats().is_empty(), "nothing was sent");
    assert!(room.rows().is_empty());
    let notice = last_notice(&room, &talk).unwrap();
    assert_eq!(
        notice.copy,
        "OpenRouter has no zero-retention provider for this model right now. Nothing was sent."
    );
}

#[test]
fn a_zdr_list_that_cant_be_fetched_while_offline_says_offline() {
    let room = Room::new(memory());
    let t = Scripted::new([Play::Fail(Failure::Offline)]);
    let (talk, end) = room.ask(&t, None, "How many plans are in my county?");
    assert_eq!(end, End::Stopped(Notice::Offline));
    assert_eq!(
        last_notice(&room, &talk).unwrap().copy,
        "Nura can't reach OpenRouter right now. Your insight cards still update on {here}."
    );
    let t = Scripted::new([play("zdr"), play("models"), Play::Fail(Failure::NoKey)]);
    let (talk, end) = room.ask(&t, None, "How many plans are in my county?");
    assert_eq!(end, End::Stopped(Notice::Offline));
    assert_eq!(last_notice(&room, &talk).unwrap().code, Notice::Offline);
    assert_eq!(room.rows().last().unwrap().status, "failed_before_send");
}

#[test]
fn only_the_first_of_two_tool_calls_runs() {
    let room = Room::new(book::tests::book());
    let t = scripted(&["two_calls", "answer"]);
    let (talk, end) = room.ask(&t, None, "What's coming up?");
    assert_eq!(end, End::Answered);
    let second = &t.chats()[1];
    let tool_messages: Vec<&Value> =
        second["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(tool_messages.len(), 2);
    let first: Value = serde_json::from_str(tool_messages[0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(first["status"], json!("ok"), "the calendar ran");
    let other: Value = serde_json::from_str(tool_messages[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(other, json!({ "status": "error", "error": "one_at_a_time" }));
    // book_overview never ran, so it pinned no snapshot.
    assert!(assistant::pinned(&room.db.lock().unwrap(), &talk).unwrap().is_none());
    let calls = second["messages"].as_array().unwrap().iter().find(|m| m["tool_calls"].is_array()).unwrap();
    assert_eq!(calls["tool_calls"].as_array().unwrap().len(), 2);
}

#[test]
fn rejected_arguments_and_unknown_tools_never_reach_the_next_request() {
    let room = Room::new(memory());
    let t = scripted(&["canary_call", "unknown_call", "answer"]);
    let (talk, end) = room.ask(&t, None, "Which plans are in my county?");
    assert_eq!(end, End::Answered);
    let chats = t.chats();
    assert_eq!(chats.len(), 3);
    for body in &chats[1..] {
        let text = body.to_string();
        assert!(!text.contains("CANARY_7F3A"), "{text}");
    }
    let last = &chats[2]["messages"];
    let results: Vec<Value> = last
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(
        results,
        [
            json!({ "status": "error", "error": "invalid_input" }),
            json!({ "status": "error", "error": "unknown_tool" })
        ]
    );
    let calls: Vec<&Value> =
        last.as_array().unwrap().iter().filter_map(|m| m["tool_calls"].as_array()).flatten().collect();
    assert_eq!(calls[0]["function"], json!({ "name": "plans_in_area", "arguments": "{}" }));
    assert_eq!(calls[1]["function"], json!({ "name": "unknown_tool", "arguments": "{}" }));
    // Nor does the vault keep them.
    let stored = assistant::messages(&room.db.lock().unwrap(), &talk).unwrap();
    assert!(stored.iter().all(|m| !m.parts.to_string().contains("CANARY_7F3A")));
}

#[test]
fn a_bare_number_in_the_answer_is_labelled_unchecked() {
    let room = Room::new(memory());
    let t = scripted(&["bare_percent"]);
    let (talk, _) = room.ask(&t, None, "How many of my clients are new?");
    let spans = spans(&room.view(&talk));
    assert!(
        spans.contains(&Inline::Unchecked { text: "40%".into(), label: UNCHECKED, bold: false }),
        "{spans:?}"
    );
    assert_eq!(UNCHECKED, "Nura didn't get this figure from your data.");
}

#[test]
fn a_429_with_retry_after_retries_once_and_a_502_after_stream_bytes_does_not() {
    let room = Room::new(memory());
    let t = Scripted::new([play("zdr"), play("models"), Play::Status(429, Some(1)), play("answer")]);
    let (_, end) = room.ask(&t, None, "When does the annual enrollment period end?");
    assert_eq!(end, End::Answered);
    assert_eq!(*room.waits.lock().unwrap(), [Duration::from_secs(1)]);
    let rows = room.rows();
    assert_eq!(rows.len(), 2, "each attempt has its own row");
    assert!(!rows[0].retry && rows[1].retry);

    let room = Room::new(memory());
    let t = Scripted::new([play("zdr"), play("models"), Play::Partial(10, 502), play("answer")]);
    let (talk, end) = room.ask(&t, None, "When does the annual enrollment period end?");
    assert_eq!(end, End::Stopped(Notice::NoProvider));
    assert!(room.waits.lock().unwrap().is_empty());
    assert_eq!(t.chats().len(), 1, "no retry once the stream started");
    assert!(last_notice(&room, &talk).unwrap().try_again);
}

#[test]
fn a_400_says_the_question_was_too_large_and_does_not_retry() {
    let room = Room::new(memory());
    let t = Scripted::new([play("zdr"), play("models"), Play::Status(400, None), play("answer")]);
    let (talk, end) = room.ask(&t, None, "Tell me everything.");
    assert_eq!(end, End::Stopped(Notice::TooLarge));
    assert_eq!(t.chats().len(), 1);
    assert_eq!(last_notice(&room, &talk).unwrap().copy, "That question was too large. Try a narrower one.");
}

#[test]
fn locking_mid_stream_cancels_the_transport_and_stores_nothing_after() {
    let room = Room::new(book::tests::book());
    let t = scripted(&["overview_call", "overview_answer"]);
    let alive = Arc::clone(&room.alive);
    let talk: Mutex<Option<String>> = Mutex::new(None);
    let lock = |delta: &Delta| {
        // The lock raises the epoch and cancels the conversation's turn.
        if delta.seq == 1 {
            alive.store(false, Ordering::SeqCst);
            transport::cancel(&delta.conversation);
            *talk.lock().unwrap() = Some(delta.conversation.clone());
        }
    };
    let msg = Message { text: "How is my book doing?".into(), confirm: true, ..Message::default() };
    let (conversation, end) = room.ask_with(&t, msg, &lock);
    assert_eq!(end, End::Discarded);
    assert_eq!(talk.lock().unwrap().as_deref(), Some(conversation.as_str()));
    assert!(t.any_cancelled(), "the request in flight was cancelled");
    assert_eq!(t.chats().len(), 1, "no call after the lock");
    let stored = assistant::messages(&room.db.lock().unwrap(), &conversation).unwrap();
    assert_eq!(stored.len(), 1, "only the user's message, from before the lock: {stored:?}");
    let rows = room.rows();
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].status, "response_received");
    assert!(transport::view(&conversation).is_some_and(|v| v.done && v.failure == Some(Failure::Cancelled)));
}

#[test]
fn the_loop_holds_no_long_work() {
    let source = include_str!("../agent.rs");
    assert!(!source.contains(concat!("Long", "Work::")) && !source.contains(concat!("app::Long", "Work")));
}

/// A person the user names, in a vault that has them.
fn with_person(db: &mut Connection) -> String {
    let batch = Batch::begin(db, "Add").unwrap();
    let id = batch
        .create(
            "customer",
            row! { "first_name" => "Synthetic", "last_name" => "Lopez", "phone" => "555-0142" },
        )
        .unwrap();
    batch.commit(None).unwrap();
    id
}

fn person_turn(room: &Room, t: &Arc<Scripted>, talk: &str) -> End {
    let (_, end) = room.ask(t, Some(talk), "What about Synthetic Lopez?");
    assert!(assistant::flags(&room.db.lock().unwrap(), talk).unwrap().has_person);
    end
}

#[test]
fn after_a_county_breakdown_a_person_chip_leaves_the_result_out_and_adds_the_note() {
    let mut db = book::tests::book();
    crate::records::settings::set(&db, tools::RELEASE_CONFIG, "full").unwrap();
    with_person(&mut db);
    let room = Room::new(db);
    let t = scripted(&["county_call", "answer", "answer"]);
    let (talk, _) = room.ask(&t, None, "Where are my clients?");
    let before = messages_of(&t.chats()[1]);
    assert!(before.contains("county") && before.contains("39165"), "the breakdown went in the same turn");
    person_turn(&room, &t, &talk);
    let after = &t.chats()[2];
    let text = messages_of(after);
    assert!(
        !text.contains("39165") && !text.contains("book_breakdown") && !text.contains("\"county\""),
        "{text}"
    );
    let notes = after["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["content"] == json!(super::super::outbound::REMOVED))
        .count();
    assert_eq!(notes, 1);
    assert_eq!(
        super::super::outbound::REMOVED,
        "Earlier results about areas, ages and plans were removed from this conversation because it is now about a client."
    );
    // On screen the breakdown stays, with its chart.
    let view = room.view(&talk);
    let shown = view.messages.iter().find(|m| m.tools.contains(&"book_breakdown".to_owned())).unwrap();
    assert!(shown.charts.iter().any(|c| c.starts_with("ch_")), "{shown:?}");
}

fn rank_plans(ctx: &Ctx, _: Value) -> Result<Sent> {
    let data = json!({ "county": "39165" });
    let _ = ctx;
    Ok(Sent::stored(data))
}

fn echo_name(ctx: &Ctx, _: Value) -> Result<Sent> {
    let name = sanitize(Public::Name, "Synthetic Newcomer");
    Ok(ctx.envelope(Outcome::Ok, Period::Ytd, Some(name)))
}

/// An action's preview: what it would do. It changes nothing until the user confirms.
fn test_action(_: &Ctx, _: Value) -> Result<Sent> {
    Ok(crate::ai::tools::actions::declined())
}

/// The registry with the test tools: `rank_plans` stands in for the one ticket 25 adds.
static REGISTRY: &[Tool] = &[
    cms::PLANS_IN_AREA,
    cms::GEO_LOOKUP,
    book::BOOK_OVERVIEW,
    Tool {
        name: "rank_plans",
        phase: 1,
        read_only: true,
        open_world: false,
        mcp: tools::Mcp::No,
        needs: &[],
        input: || {
            s::object(
                &[("county_fips", s::fips()), ("wants", s::array(s::one_of(&["low_moop_dental"]), 4))],
                &["county_fips"],
            )
        },
        output: || json!({}),
        run: rank_plans,
    },
    Tool {
        name: "echo_name",
        phase: 1,
        read_only: true,
        open_world: false,
        mcp: tools::Mcp::No,
        needs: &[],
        input: || s::object(&[], &[]),
        output: || json!({}),
        run: echo_name,
    },
    Tool {
        name: "test_action",
        phase: 1,
        read_only: false,
        open_world: false,
        mcp: tools::Mcp::No,
        needs: &[],
        input: || s::object(&[("day", s::one_of(&["today"]))], &["day"]),
        output: || json!({}),
        run: test_action,
    },
];

#[test]
fn after_area_tools_a_person_chip_leaves_out_their_calls_arguments_and_results() {
    let mut db = memory();
    with_person(&mut db);
    let room = Room::new(db).with(REGISTRY);
    let t = scripted(&["plans_in_area_call", "rank_plans_call", "answer", "answer"]);
    let (talk, _) = room.ask(&t, None, "Which plans are best for low MOOP and dental?");
    let before = messages_of(&t.chats()[2]);
    assert!(
        before.contains("plans_in_area")
            && before.contains("rank_plans")
            && before.contains("low_moop_dental")
    );
    person_turn(&room, &t, &talk);
    let after = messages_of(&t.chats()[3]);
    for gone in ["plans_in_area", "rank_plans", "39165", "low_moop_dental", "county_fips"] {
        assert!(!after.contains(gone), "{gone}: {after}");
    }
    assert!(after.contains("Earlier results about areas, ages and plans were removed"));
    // The earlier question and answer stay.
    assert!(after.contains("Which plans are best for low MOOP and dental?") && after.contains("Done."));
}

#[test]
fn a_public_only_conversation_offers_no_book_tool() {
    let room = Room::new(memory());
    let t = scripted(&["answer"]);
    let msg = Message {
        text: "Which plans are new in 2027?".into(),
        confirm: true,
        public_only: true,
        ..Message::default()
    };
    let (talk, _) = room.ask_with(&t, msg, &|_| {});
    assert!(assistant::flags(&room.db.lock().unwrap(), &talk).unwrap().public_only);
    let body = &t.chats()[0];
    let names: Vec<&str> =
        body["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert!(!names.is_empty());
    for name in &names {
        assert!(PUBLIC.contains(name), "{name}");
    }
    for book in ["book_overview", "book_breakdown", "turning_65", "attention_summary", "book_areas"] {
        assert!(!names.contains(&book), "{book}");
    }
    assert!(names.contains(&"market_stats") && names.contains(&"web_research"), "phase 3 tools ship");
    // A tool from a later phase waits for it.
    static LATER: &[Tool] = &[Tool { phase: PHASE + 1, ..cms::GEO_LOOKUP }];
    assert!(tool_set(LATER, Flags { has_person: false, public_only: false }).names().is_empty());
    // A full conversation gets them.
    let t = scripted(&["answer"]);
    room.ask(&t, None, "How is my book doing?");
    assert!(t.chats()[0]["tools"].to_string().contains("book_overview"));
}

#[test]
fn a_client_added_after_unlock_is_caught_in_the_next_request() {
    let mut db = memory();
    vault_index::build(&db).unwrap();
    with_person(&mut db);
    let batch = Batch::begin(&mut db, "Add").unwrap();
    batch.create("customer", row! { "first_name" => "Synthetic", "last_name" => "Newcomer" }).unwrap();
    batch.commit(None).unwrap();
    let room = Room::new(db).with(REGISTRY);
    let t = scripted(&["echo_call", "answer"]);
    let (talk, end) = room.ask(&t, None, "Tell me something.");
    assert_eq!(end, End::Stopped(Notice::Tripwire));
    assert_eq!(t.chats().len(), 1, "the body that held the name was never sent");
    let rows = room.rows();
    assert_eq!(
        (rows.last().unwrap().status.as_str(), rows.last().unwrap().code.as_deref()),
        ("blocked", Some("tripwire_name"))
    );
    assert_eq!(
        last_notice(&room, &talk).unwrap().copy,
        "Nura stopped this request because it held a customer's details. Nothing was sent."
    );
    crate::ai::locked();
}

#[test]
fn an_action_waits_for_confirmation_and_carries_on_with_the_answer() {
    let room = Room::new(memory()).with(REGISTRY);
    let t = scripted(&["action_call", "answer"]);
    let (talk, end) = room.ask(&t, None, "Remind me today.");
    assert_eq!(end, End::Waiting);
    assert_eq!(last_notice(&room, &talk).unwrap().copy, "Waiting for your confirmation.");
    assert_eq!(t.chats().len(), 1);
    let turn = {
        let mut db = room.db.lock().unwrap();
        decide(&mut db, REGISTRY, &talk, false).unwrap().unwrap()
    };
    assert_eq!(decide(&mut room.db.lock().unwrap(), REGISTRY, &talk, true).unwrap(), None, "answered once");
    let end = room.turn(&t, &talk, &turn, BTreeMap::new(), &|_| {});
    assert_eq!(end, End::Answered);
    let body = &t.chats()[1];
    let tool = body["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap();
    assert_eq!(tool["content"], json!("{\"status\":\"declined\"}"));
}

#[test]
fn a_turn_stops_after_eight_model_calls() {
    // The calendar alone, so the step limit trips before the per-call input limit does, whatever the size of
    // the full tool set.
    static CALENDAR: &[Tool] = &[crate::ai::compliance::ENROLLMENT_CALENDAR];
    let room = Room::new(memory()).with(CALENDAR);
    let t = scripted(&["calendar_call"; 8]);
    let (talk, end) = room.ask(&t, None, "Keep checking the calendar.");
    assert_eq!(end, End::Stopped(Notice::Stopped));
    assert_eq!(t.chats().len(), 8);
    assert_eq!(room.rows().len(), 8);
    let notice = last_notice(&room, &talk).unwrap();
    assert_eq!(notice.copy, "I stopped after 8 steps. Here's what I found so far.");
    assert!(notice.try_again);
    // Only the last call is told to answer from what it has. The note is never stored.
    let last_message = |body: &Value| body["messages"].as_array().unwrap().last().unwrap()["content"].clone();
    let chats = t.chats();
    assert_eq!(last_message(&chats[7]), json!(crate::ai::outbound::LAST_STEP));
    assert!(chats[..7].iter().all(|c| last_message(c) != json!(crate::ai::outbound::LAST_STEP)));
    let stored = assistant::messages(&room.db.lock().unwrap(), &talk).unwrap();
    assert!(stored.iter().all(|m| !m.parts.to_string().contains("last step of this turn")));
}

/// A scripted response that calls one tool with these arguments.
fn calls(tool: &str, args: Value) -> Play {
    Play::Events(json!([
        { "id": "gen-synth-r", "model": "anthropic/claude-haiku-5.5", "provider": "Amazon Bedrock",
          "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "toolu_r", "type": "function",
            "function": { "name": tool, "arguments": args.to_string() } }] }, "finish_reason": "tool_calls" }],
          "usage": { "cost": 0.0001 } }
    ]))
}

/// A scripted answer.
fn says(text: &str) -> Play {
    Play::Events(json!([
        { "id": "gen-synth-a", "model": "anthropic/claude-haiku-5.5", "provider": "Amazon Bedrock",
          "choices": [{ "delta": { "content": text }, "finish_reason": "stop" }], "usage": { "cost": 0.0001 } }
    ]))
}

/// The results of the tool messages in a request, in order.
fn results_in(body: &Value) -> Vec<Value> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
        .collect()
}

#[test]
fn a_refused_call_is_followed_by_a_corrected_one_and_an_answer() {
    // "How many plans did I sell this AEP?": arguments the schema rejects, then a year whose window hasn't
    // opened, then the call that works. Each refusal is a fixed code the model reads and acts on.
    let room = Room::new(book::tests::book_with_sales());
    let t = Scripted::new([
        play("zdr"),
        play("models"),
        calls("enrollment_sales", json!({ "season": "aep", "window": "CANARY_7F3A_SEASON" })),
        calls("enrollment_sales", json!({ "season": "aep", "year": 2027 })),
        calls("enrollment_sales", json!({ "season": "aep" })),
        says(
            "You sold ⟦{{f}}⟧ plans this AEP, counting sales from October 15 to December 7 that start January 1.",
        ),
    ]);
    let (talk, end) = room.ask(&t, None, "How many plans did I sell this AEP?");
    assert_eq!(end, End::Answered);
    let chats = t.chats();
    assert_eq!(chats.len(), 4);
    let results = results_in(&chats[3]);
    assert_eq!(results[0], json!({ "status": "error", "error": "invalid_input" }));
    assert_eq!(results[1], json!({ "status": "error", "error": "period_out_of_range" }));
    assert_eq!(results[2]["status"], json!("ok"));
    assert_eq!(results[2]["data"]["sold"]["total"]["value"], json!(45), "sales, not the 60 in force");
    assert!(!chats[3].to_string().contains("CANARY_7F3A"), "the rejected arguments never go back");
    let answer = spans(&room.view(&talk));
    assert!(answer.iter().any(|s| matches!(s, Inline::Figure { .. })), "{answer:?}");
    assert!(answer.iter().all(|s| !matches!(s, Inline::Unchecked { .. })), "{answer:?}");
}

#[test]
fn a_blocked_message_stores_nothing_and_one_with_chips_waits_for_review() {
    let mut db = memory();
    with_person(&mut db);
    let mut room_db = db;
    let msg = |text: &str, confirm: bool| Message { text: text.into(), confirm, ..Message::default() };
    let (blocked, _) = submit(&mut room_db, &msg("Her SSN is 123-45-6789", true)).unwrap();
    assert!(matches!(blocked, Submitted::Blocked { .. }), "{blocked:?}");
    let (review, _) = submit(&mut room_db, &msg("Call Synthetic Lopez", false)).unwrap();
    let Submitted::Review { draft } = review else { panic!("{review:?}") };
    assert_eq!(draft.chips.len(), 1);
    // Nothing is stored before Send: there is no conversation, even one old enough to expire.
    assert_eq!(assistant::expire(&mut room_db, i64::MAX / 2).unwrap(), 0);
    let (started, counts) = submit(&mut room_db, &msg("Call Synthetic Lopez", true)).unwrap();
    let Submitted::Started { conversation, .. } = started else { panic!() };
    assert!(counts.values().sum::<u32>() >= 1);
    let stored = assistant::messages(&room_db, &conversation).unwrap();
    let text = stored[0].parts["parts"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("Call ⟦p_") && !text.contains("Lopez"), "{text}");
    assert_eq!(assistant::title(&room_db, &conversation).unwrap().as_deref(), Some("Call a client"));
    assert!(assistant::flags(&room_db, &conversation).unwrap().has_person);
}

#[test]
fn titles_are_made_from_the_redacted_message() {
    assert_eq!(title_of("Call ⟦p_abcdef⟧ about ⟦pol_bcdefg⟧"), "Call a client about a policy");
    assert_eq!(title_of("  many   spaces  "), "many spaces");
    let long = "word ".repeat(30);
    let title = title_of(&long);
    assert_eq!(title.chars().count(), 60);
    assert!(title.ends_with('…'));
}

#[test]
fn every_notice_has_its_copy() {
    for notice in [
        Notice::NoZdr,
        Notice::Offline,
        Notice::TooLarge,
        Notice::BadKey,
        Notice::NoCredits,
        Notice::KeyBudget,
        Notice::Guardrail,
        Notice::NoProvider,
        Notice::Busy,
        Notice::Broke,
        Notice::Stopped,
        Notice::Tripwire,
        Notice::NotSent,
        Notice::Waiting,
        Notice::Cancelled,
    ] {
        assert!(!notice.copy().is_empty(), "{notice:?}");
        assert!(!notice.copy().contains('!'), "{notice:?}");
    }
    let copy = budget_copy(5.0, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
    assert_eq!(
        copy,
        "You've reached this month's Nura budget on {here} ($5.00). It resets on January 1, or you can raise it in Settings."
    );
    for (failure, notice) in [
        (Failure::Rejected, Notice::TooLarge),
        (Failure::BadKey, Notice::BadKey),
        (Failure::NoCredits, Notice::NoCredits),
        (Failure::Busy, Notice::Busy),
        (Failure::Unavailable, Notice::NoProvider),
        (Failure::Offline, Notice::Offline),
        (Failure::Incomplete, Notice::Broke),
    ] {
        assert_eq!(notice_for(failure, false), notice, "{failure:?}");
    }
    assert_eq!(notice_for(Failure::Offline, true), Notice::Broke);
}

#[test]
fn the_system_prompt_holds_the_voice_token_and_untrusted_rules() {
    let iso = regex::Regex::new(r"\b20[0-9]{2}-[0-9]{2}").unwrap();
    for prompt in [SYSTEM, SYSTEM_RESTRICTED] {
        for rule in [
            "first person",
            "lead with the number",
            "No exclamation marks",
            "As an AI",
            "⟦f_",
            "untrusted",
            "one tool at a time",
            // The book terms, so "sold this AEP" is never the count in force.
            "sale date",
            "effective date",
            "in force",
            "scheduled",
            "pending",
            "october 15 to december 7",
            "january 1 of the next year",
            "january 1 to march 31",
            "latest one that has started",
            "call enrollment_sales, never an in-force count",
            // The oldest client, which works in both configs.
            "find kind person, where status client, sort turns_65_on",
            "⟦s_abc234#1.name⟧",
            // A refused call is a step, not the end.
            "after invalid_input",
            "use another tool",
            "what blocked it and what the user can do",
        ] {
            assert!(prompt.to_lowercase().contains(&rule.to_lowercase()), "{rule}");
        }
        // Static and cacheable: no year of its own beyond the example source, and dates only in words.
        assert!(!iso.is_match(prompt), "{prompt}");
        assert!(SYSTEM_RESTRICTED.starts_with(SYSTEM.trim_end_matches(&['\n'][..])));
    }
    assert!(SYSTEM_RESTRICTED.contains("off_in_restricted_config") && SYSTEM_RESTRICTED.contains("show()"));
    assert!(SYSTEM_RESTRICTED.contains("Release config in Settings"));
    assert!(!SYSTEM.contains("off_in_restricted_config") && !SYSTEM.contains("Release config"));
}

#[test]
fn replay_drops_calls_without_results_and_results_without_calls() {
    let id = |c: &str| CallId::parse(c).unwrap();
    let stored = vec![
        Stored::User("Hi".into()),
        Stored::Call { id: id("call_aaaaaa"), tool: "book_overview", args: Some(json!({})) },
        Stored::Result { id: id("call_bbbbbb"), tool: "book_overview", result: json!({}) },
    ];
    let parts = replay(stored, false);
    assert_eq!(parts.len(), 1);
    assert!(about_areas(&json!({ "data": [{ "at": [{ "age_band": "65_69" }] }] })));
    assert!(!about_areas(&json!({ "data": [{ "at": [{ "state": "OH" }] }] })));
}

/// The parts of a replay, by kind and call id, to check their order.
fn shape(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .map(|p| match p {
            Part::User { .. } => "user".to_owned(),
            Part::Reply { .. } => "reply".to_owned(),
            Part::Call { id, .. } => format!("call {}", id.as_str()),
            Part::Result { id, .. } => format!("result {}", id.as_str()),
            Part::Removed => "removed".to_owned(),
            Part::LastStep => "last step".to_owned(),
        })
        .collect()
}

#[test]
fn the_removal_note_never_lands_between_a_call_and_its_result() {
    let id = |c: &str| CallId::parse(c).unwrap();
    // The model called a book tool and an area tool in one response; the second got "one at a time".
    let stored = || {
        vec![
            Stored::User("How is my book doing?".into()),
            Stored::Call { id: id("call_aaaaaa"), tool: "book_overview", args: Some(json!({})) },
            Stored::Call { id: id("call_bbbbbb"), tool: "plans_in_area", args: None },
            Stored::Result {
                id: id("call_aaaaaa"),
                tool: "book_overview",
                result: json!({ "status": "ok" }),
            },
            Stored::Result {
                id: id("call_bbbbbb"),
                tool: "plans_in_area",
                result: json!({ "status": "error" }),
            },
            Stored::Reply("Done.".into()),
            Stored::User("What about ⟦p_abcdef⟧?".into()),
        ]
    };
    assert_eq!(
        shape(&replay(stored(), true)),
        ["user", "call call_aaaaaa", "result call_aaaaaa", "reply", "removed", "user"]
    );
    // A dropped result at the very end gets the note last.
    let tail = vec![
        Stored::User("Which county is ⟦p_abcdef⟧ in?".into()),
        Stored::Call { id: id("call_cccccc"), tool: "geo_lookup", args: Some(json!({})) },
        Stored::Result { id: id("call_cccccc"), tool: "geo_lookup", result: json!({}) },
    ];
    assert_eq!(shape(&replay(tail, true)), ["user", "removed"]);
    // One note, however many results went.
    let mut more = stored();
    more.push(Stored::Call { id: id("call_cccccc"), tool: "geo_lookup", args: Some(json!({})) });
    more.push(Stored::Result { id: id("call_cccccc"), tool: "geo_lookup", result: json!({}) });
    assert_eq!(replay(more, true).iter().filter(|p| matches!(p, Part::Removed)).count(), 1);
    // The body built from it keeps each call next to its result.
    let mut chat = Conversation::default();
    for part in replay(stored(), true) {
        chat.push(part);
    }
    let body: Value =
        serde_json::from_slice(Outbound::build(Request::Chat(&chat), &ToolSet::default()).unwrap().bytes())
            .unwrap();
    let roles: Vec<&str> =
        body["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "user", "user"]);
}

#[test]
fn an_action_answered_after_a_new_message_waits_no_more() {
    let room = Room::new(memory()).with(REGISTRY);
    let t = scripted(&["action_call", "answer"]);
    let (talk, end) = room.ask(&t, None, "Remind me today.");
    assert_eq!(end, End::Waiting);
    let (_, end) = room.ask(&t, Some(&talk), "Never mind. How is my book?");
    assert_eq!(end, End::Answered);
    let mut db = room.db.lock().unwrap();
    assert_eq!(decide(&mut db, REGISTRY, &talk, true).unwrap(), None);
}

#[test]
fn a_turn_sends_nothing_once_the_assistant_is_off() {
    let room = Room::new(memory());
    let t = scripted(&["answer"]);
    let (talk, _) = {
        let mut db = room.db.lock().unwrap();
        let msg = Message { text: "How is my book doing?".into(), confirm: true, ..Message::default() };
        let (Submitted::Started { conversation, turn }, _) = submit(&mut db, &msg).unwrap() else { panic!() };
        // Switched off after the message was stored, before its turn's thread ran.
        crate::records::settings::set(&db, crate::ai::ENABLED, "0").unwrap();
        (conversation, turn)
    };
    let turn = {
        let db = room.db.lock().unwrap();
        ordered(&db, &talk).unwrap()[0].parts["turn"].as_str().unwrap().to_owned()
    };
    let end = room.turn(&t, &talk, &turn, BTreeMap::new(), &|_| {});
    assert_eq!(end, End::Stopped(Notice::NotSent));
    assert!(t.chats().is_empty(), "no chat body left");
}

#[test]
fn a_tool_never_runs_once_the_lock_came() {
    let room = Room::new(memory()).with(REGISTRY);
    let alive = || true;
    let gone = || false;
    let emit = |_: &Delta| {};
    let wait = |_: Duration| true;
    let catalog = Catalog::new();
    let env = Env {
        db: &room.db,
        transport: scripted(&[]) as Arc<dyn Transport>,
        catalog: &catalog,
        registry: REGISTRY,
        today: today(),
        now: 1_796_500_000,
        alive: &alive,
        emit: &emit,
        wait: &wait,
        device: &crate::ai::tools::app::NO_DEVICE,
    };
    let talk = {
        let mut db = room.db.lock().unwrap();
        let batch = Batch::begin(&mut db, "Nura").unwrap();
        let talk = assistant::start(&batch, false).unwrap();
        batch.commit(None).unwrap();
        talk
    };
    let tool = REGISTRY.iter().find(|t| t.name == "test_action").unwrap();
    let args = Sent::stored(json!({ "day": "today" }));
    let out = run_tool(&env, &talk, &CallId::new(), tool, &args, &gone);
    assert!(matches!(out, Err(AppError::Locked)));
}

#[test]
fn a_chip_session_stores_and_sends_no_customer_name() {
    let mut db = memory();
    let batch = crate::records::Batch::begin(&mut db, "Add").unwrap();
    let who = batch
        .create(
            "customer",
            row! { "first_name" => "Synthetic", "last_name" => "Okonkwo", "phone" => "555-0177" },
        )
        .unwrap();
    batch.commit(None).unwrap();
    // The @ picker mints the handle first, then the composer puts it in the text in place of the name.
    let chipped = chip(&mut db, None, ChipKind::Customer, &who, Via::Picker).unwrap();
    assert!(chipped.handle.starts_with("p_"), "{chipped:?}");
    let room = Room::new(db);
    let t = scripted(&["about_chip"]);
    let msg = Message {
        conversation: Some(chipped.conversation.clone()),
        text: format!("Tell me about ⟦{}⟧ please", chipped.handle),
        ..Message::default()
    };
    // A chip the user made needs no review: it goes straight through.
    let (talk, end) = room.ask_with(&t, msg, &|_| {});
    assert_eq!((talk.as_str(), end), (chipped.conversation.as_str(), End::Answered));
    let db = room.db.lock().unwrap();
    assert!(assistant::flags(&db, &talk).unwrap().has_person);
    for (table, value) in crate::vault::db::every_value(&db) {
        if table.starts_with("ai_") {
            let text = String::from_utf8_lossy(&value);
            assert!(!text.contains("Okonkwo") && !text.contains("0177"), "{table}: {text}");
        }
    }
    for body in t.chats() {
        assert!(!body.to_string().contains("Okonkwo"));
    }
    // "Ask Nura about this" mints its own kind of chip, and a public-data conversation takes none.
    drop(db);
    let mut db = room.db.lock().unwrap();
    let about = chip(&mut db, None, ChipKind::Customer, &who, Via::AskAbout).unwrap();
    assert_ne!(about.conversation, talk);
    let batch = crate::records::Batch::begin(&mut db, "Nura").unwrap();
    let public = assistant::start(&batch, true).unwrap();
    batch.commit(None).unwrap();
    assert!(chip(&mut db, Some(&public), ChipKind::Customer, &who, Via::Picker).is_err());
    assert!(chip(&mut db, None, ChipKind::Customer, "no-such-customer", Via::Picker).is_err());
}

#[test]
fn the_model_picked_in_settings_goes_first_and_routes_only_to_its_endpoints() {
    let db = memory();
    crate::ai::prefs::set_model(&db, "deepseek/deepseek-v4.1-flash").unwrap();
    let room = Room::new(db);
    let t = scripted(&["answer"]);
    room.ask(&t, None, "When does the annual enrollment period end?");
    let body = &t.chats()[0];
    assert_eq!(body["model"], json!("deepseek/deepseek-v4.1-flash"));
    assert_eq!(body["models"], json!(["deepseek/deepseek-v4.1-flash"]));
    assert_eq!(body["provider"]["only"], json!(["fireworks/us"]));
    let rows = room.rows();
    assert_eq!(rows[0].requested_model.as_deref(), Some("deepseek/deepseek-v4.1-flash"));
}

#[test]
fn a_message_lists_the_sets_its_tool_results_made() {
    let room = Room::new(book::tests::book());
    let t = scripted(&["turning_call", "turning_answer"]);
    let (talk, end) = room.ask(&t, None, "Who turns 65 in the next 3 months?");
    assert_eq!(end, End::Answered);
    let view = room.view(&talk);
    let made: Vec<&String> = view.messages.iter().flat_map(|m| &m.sets).collect();
    assert_eq!(made.len(), 1, "{view:?}");
    assert!(made[0].starts_with("s_"));
    assert!(view.messages.iter().any(|m| !m.charts.is_empty()));
}

#[test]
fn golden_question_4_lists_the_people_on_the_device_and_no_request_names_them() {
    let room = Room::new(book::tests::book());
    let t = scripted(&["turning_call", "turning_answer"]);
    let (talk, _) = room.ask(&t, None, "Who turns 65 in the next 3 months?");
    let view = room.view(&talk);
    let set = view.messages.iter().flat_map(|m| m.sets.clone()).next().expect("turning_65 made a set");
    let db = room.db.lock().unwrap();
    let entry = HandleMap::new(&talk).resolve(&db, &set, Prefix::Set).unwrap();
    let Target::Set(frozen) = entry.target else { panic!("{entry:?}") };
    assert!(!frozen.members.is_empty(), "the synthetic book has people turning 65 soon");
    // The names the panel shows, read on the device.
    let names = assistant::labels(&db, "customer", &frozen.members).unwrap();
    assert_eq!(names.len(), frozen.members.len());
    let chats = t.chats();
    assert_eq!(chats.len(), 2);
    for body in &chats {
        let text = body.to_string();
        for (_, name) in &names {
            assert!(!text.contains(name.as_str()), "{name} went out");
        }
    }
    // The answer names the set by token; the page renders it locally.
    let tokens: Vec<String> = view
        .messages
        .last()
        .unwrap()
        .blocks
        .iter()
        .flat_map(|b| match b {
            Block::Paragraph { spans } => spans.clone(),
            _ => vec![],
        })
        .filter_map(|s| match s {
            Inline::Token { token, .. } => Some(token),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, [format!("{set}.each.name")]);
}

mod research;

#[test]
fn the_prompt_and_tool_list_leave_room_for_a_turn() {
    // A new conversation's first request with every tool the full book offers, in each config: what every
    // later call in the turn carries before its messages and results.
    let tools = tool_set(TOOLS, Flags { has_person: false, public_only: false });
    for system in [SYSTEM, SYSTEM_RESTRICTED] {
        let chat = Conversation::new(system, crate::ai::outbound::Routing::test());
        let body = Outbound::build(Request::Chat(&chat), &tools).unwrap();
        let fixed = body.bytes().len();
        // About 29.5 KB (`budget::MAX_INPUT_TOKENS`, spec §6.5), which leaves room under the per-call limit for
        // a turn's tool results and at least 1 KB of messages. Growing the prompt or a tool means trimming
        // elsewhere first.
        assert!(fixed < 30 * 1024, "{fixed} bytes");
        let room = budget::MAX_INPUT_TOKENS - budget::tokens(fixed);
        assert!(room >= budget::tokens(budget::MAX_TOOL_BYTES + 1024), "{fixed} bytes leave {room} tokens");
    }
}
