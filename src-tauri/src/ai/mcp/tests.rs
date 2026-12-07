//! The MCP relay on a synthetic book (`book::tests`), with a scripted pairing dialog. The socket tests run
//! Nura's end on a temporary folder and the helper's end in process, and speak MCP to it as a client would.
//! Nothing here reaches a network.

use std::sync::{
    Arc, LazyLock, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{
    ai::{
        tools::{book, schema},
        wire::{Outcome, Period, Public, sanitize},
    },
    records::{assistant, settings},
};

const TODAY: (i32, u32, u32) = (2026, 12, 5);

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(TODAY.0, TODAY.1, TODAY.2).unwrap()
}

fn noon() -> i64 {
    app::noon(today())
}

fn clock() -> (i64, NaiveDate) {
    (noon(), today())
}

/// The synthetic book with the assistant and the relay on.
fn vault() -> Connection {
    let db = book::tests::book();
    settings::set(&db, crate::ai::ENABLED, "1").unwrap();
    turn(&db, true).unwrap();
    db
}

/// The pairing dialog, answered the same way every time.
struct Answers {
    allow: bool,
    asked: AtomicUsize,
    prompts: Mutex<Vec<String>>,
}

impl Answers {
    fn new(allow: bool) -> Arc<Self> {
        Arc::new(Answers { allow, asked: AtomicUsize::new(0), prompts: Mutex::new(vec![]) })
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl Ask for Answers {
    fn pair(&self, prompt: &str) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.prompts.lock().unwrap().push(prompt.to_owned());
        self.allow
    }
}

fn claude() -> Hello {
    Hello {
        signer: Some(Signer {
            team: "TEAMCLAUDE1".into(),
            id: "com.example.claude".into(),
            name: "Claude".into(),
            org: Some("Example AI".into()),
        }),
        path: "/Applications/Claude.app".into(),
    }
}

fn verified() -> Session {
    Session::new(Client::of(&claude(), true, "s1"))
}

/// Runs one call at the test's noon.
fn ask(
    db: &Mutex<Connection>,
    ask: &dyn Ask,
    limits: &Limits,
    session: &mut Session,
    name: &str,
    args: Value,
) -> Reply {
    let at = Call { registry: tools::TOOLS, ask, limits, now: noon(), today: today() };
    call(db, &at, session, name, args)
}

fn json_of(reply: &Reply) -> Value {
    serde_json::from_str(&reply.text).unwrap()
}

/// The `ai_egress` rows, newest first.
fn rows(db: &Mutex<Connection>) -> Vec<ai_sent::Listed> {
    ai_sent::list(&db.lock().unwrap(), false, 500, 0).unwrap()
}

#[test]
fn tools_list_is_exactly_the_yes_and_counts_only_tools() {
    let names: Vec<String> = listed().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
    let marked: Vec<&str> = tools::TOOLS.iter().filter(|t| t.mcp != Mcp::No).map(|t| t.name).collect();
    assert_eq!(names, marked);
    for needed in ["plan_search", "plan_service_area", "market_summary", "rank_plans", "figure_math"] {
        assert!(names.iter().any(|n| n == needed), "{needed} is listed");
    }
    for left_out in
        ["find", "describe", "rows", "show", "app_status", "plan_tasks", "compare_plans_for", "web_research"]
    {
        assert!(!names.iter().any(|n| n == left_out), "{left_out} isn't listed");
    }
    for action in tools::TOOLS.iter().filter(|t| !t.read_only) {
        assert!(!names.iter().any(|n| n == action.name), "{} is an action", action.name);
    }
    for tool in listed() {
        assert_eq!(tool["annotations"]["readOnlyHint"], json!(true));
        assert!(
            tool["inputSchema"].is_object() && tool["description"].as_str().is_some_and(|d| !d.is_empty())
        );
    }
    let schema =
        |name: &str| listed().into_iter().find(|t| t["name"] == name).unwrap()["inputSchema"].clone();
    let breakdown = schema("book_breakdown");
    assert!(breakdown["properties"].get("in").is_none(), "no in: set");
    assert_eq!(breakdown["properties"]["filter"]["maxItems"], json!(1));
    assert!(
        !schema("market_news")["properties"]["scope"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("my_areas"))
    );
}

#[test]
fn red_team_18_describe_is_refused_and_logged() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let mut session = verified();
    let reply = ask(
        &db,
        answers.as_ref(),
        &Limits::default(),
        &mut session,
        "describe",
        json!({ "handle": "p_aaaaaa" }),
    );
    assert!(reply.is_error);
    assert_eq!(json_of(&reply), json!({ "status": "error", "error": "unknown_tool" }));
    assert_eq!(answers.asked(), 0, "no dialog for a tool that isn't offered");
    let logged = rows(&db);
    assert_eq!(logged.len(), 1);
    assert_eq!(
        (logged[0].path.as_str(), logged[0].destination.as_str(), logged[0].status.as_str()),
        ("describe", "Claude (signed by Example AI)", "sent")
    );
    for name in
        ["find", "rows", "show", "app_status", "plan_tasks", "create_tasks", "web_research", "nonsense"]
    {
        let reply = ask(&db, answers.as_ref(), &Limits::default(), &mut session, name, json!({}));
        assert_eq!(json_of(&reply)["error"], json!("unknown_tool"), "{name}");
    }
}

#[test]
fn turning_65_gives_counts_and_no_set_handle() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let reply = ask(
        &db,
        answers.as_ref(),
        &Limits::default(),
        &mut verified(),
        "turning_65",
        json!({ "months_ahead": 3 }),
    );
    assert!(!reply.is_error, "{}", reply.text);
    let out = json_of(&reply);
    assert_eq!(out["data"]["months"]["total"]["value"], json!(27), "the in-app count");
    assert!(out["data"].get("set").is_none());
    assert!(!reply.text.contains("\"s_"), "{}", reply.text);
    let logged = rows(&db);
    assert_eq!((logged[0].path.as_str(), logged[0].status.as_str()), ("turning_65", "sent"));
    // Its result went to the client's conversation of the day, whose ledger and snapshot it now holds.
    assert_eq!(
        logged[0].conversation.as_deref(),
        Some(ai_mcp::conversation_id("TEAMCLAUDE1:com.example.claude", "2026-12-05").as_str())
    );
    // attention_summary drops its review sets too.
    let reply =
        ask(&db, answers.as_ref(), &Limits::default(), &mut verified(), "attention_summary", json!({}));
    assert!(!reply.is_error && !reply.text.contains("\"s_"), "{}", reply.text);
}

#[test]
fn a_two_filter_breakdown_gets_the_fixed_code_and_ytd_snaps_to_the_plan_year() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let two = json!({
        "measure": "customers",
        "filter": [{ "dim": "state", "value": "OH" }, { "dim": "plan_category", "value": "ma" }],
    });
    let reply = ask(&db, answers.as_ref(), &limits, &mut verified(), "book_breakdown", two);
    assert_eq!(json_of(&reply), json!({ "status": "error", "error": "too_many_filters" }));
    let with_set = json!({ "measure": "customers", "in": "s_aaaaaa" });
    let reply = ask(&db, answers.as_ref(), &limits, &mut verified(), "book_breakdown", with_set);
    assert_eq!(json_of(&reply)["error"], json!("invalid_input"));
    let reply =
        ask(&db, answers.as_ref(), &limits, &mut verified(), "market_news", json!({ "scope": "my_areas" }));
    assert_eq!(json_of(&reply)["error"], json!("invalid_input"));
    let one =
        json!({ "measure": "customers", "filter": [{ "dim": "state", "value": "OH" }], "period": "ytd" });
    let reply = ask(&db, answers.as_ref(), &limits, &mut verified(), "book_breakdown", one);
    assert!(!reply.is_error, "{}", reply.text);
    assert_eq!(json_of(&reply)["as_of"], json!({ "plan_year": 2026 }));
    assert_eq!(
        restrict("book_overview", json!({ "period": "ytd" }), today()),
        Ok(json!({ "period": { "plan_year": 2026 } }))
    );
    assert_eq!(restrict("book_overview", json!([1]), today()), Err(Code::InvalidInput));
}

#[test]
fn the_201st_aggregate_call_of_a_day_is_refused() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let key = "TEAMCLAUDE1:com.example.claude";
    let conversation = ai_mcp::conversation_id(key, "2026-12-05");
    {
        let db = db.lock().unwrap();
        for _ in 0..199 {
            let row = ai_sent::New {
                at: noon(),
                month: "2026-12",
                destination: "Claude (signed by Example AI)",
                path: "book_overview",
                body: Some("{}"),
                routing: None,
                requested_model: None,
                status: "sent",
                code: None,
                suppressed: 0,
                redactions: "{}",
                reserve: 0.0,
                retry: false,
                conversation: Some(&conversation),
                turn: None,
            };
            ai_sent::record(&db, &row).unwrap();
        }
    }
    let reply = ask(&db, answers.as_ref(), &limits, &mut verified(), "book_overview", json!({}));
    assert!(!reply.is_error, "the 200th runs: {}", reply.text);
    let reply = ask(&db, answers.as_ref(), &limits, &mut verified(), "book_overview", json!({}));
    assert_eq!(json_of(&reply), json!({ "status": "error", "error": "daily_limit" }), "the 201st");
    let reply = ask(
        &db,
        answers.as_ref(),
        &limits,
        &mut verified(),
        "funnel",
        json!({ "from": "2026-10", "to": "2026-11" }),
    );
    assert_eq!(json_of(&reply)["error"], json!("daily_limit"), "every aggregate tool counts");
    let reply = ask(&db, answers.as_ref(), &limits, &mut verified(), "enrollment_calendar", json!({}));
    assert!(!reply.is_error, "public tools aren't aggregates: {}", reply.text);
    // A new day is a new ledger.
    let tomorrow = Call {
        registry: tools::TOOLS,
        ask: answers.as_ref(),
        limits: &limits,
        now: noon() + 86_400,
        today: today().succ_opt().unwrap(),
    };
    let reply = call(&db, &tomorrow, &mut verified(), "book_overview", json!({}));
    assert!(!reply.is_error, "{}", reply.text);
}

#[test]
fn the_61st_call_in_a_minute_is_refused() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let mut session = verified();
    for n in 0..60 {
        let reply = ask(&db, answers.as_ref(), &limits, &mut session, "enrollment_calendar", json!({}));
        assert!(!reply.is_error, "call {n}: {}", reply.text);
    }
    let reply = ask(&db, answers.as_ref(), &limits, &mut session, "enrollment_calendar", json!({}));
    assert_eq!(json_of(&reply), json!({ "status": "error", "error": "too_many_calls" }));
    // Another app has its own minute, and a minute later this one may call again.
    let other =
        Hello { signer: Some(Signer { team: "TEAMOTHER1".into(), ..claude().signer.unwrap() }), ..claude() };
    let reply = ask(
        &db,
        answers.as_ref(),
        &limits,
        &mut Session::new(Client::of(&other, true, "s2")),
        "enrollment_calendar",
        json!({}),
    );
    assert!(!reply.is_error);
    let later = Call {
        registry: tools::TOOLS,
        ask: answers.as_ref(),
        limits: &limits,
        now: noon() + 61,
        today: today(),
    };
    assert!(!call(&db, &later, &mut session, "enrollment_calendar", json!({})).is_error);
}

#[test]
fn calls_to_tools_mcp_does_not_offer_count_toward_the_minute_and_refusals_log_once() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let mut session = verified();
    for n in 0..60 {
        let reply = ask(&db, answers.as_ref(), &limits, &mut session, "describe", json!({}));
        assert_eq!(json_of(&reply)["error"], json!("unknown_tool"), "call {n}");
    }
    for _ in 0..5 {
        let reply = ask(&db, answers.as_ref(), &limits, &mut session, "describe", json!({}));
        assert_eq!(json_of(&reply), json!({ "status": "error", "error": "too_many_calls" }));
    }
    let reply = ask(&db, answers.as_ref(), &limits, &mut session, "enrollment_calendar", json!({}));
    assert_eq!(json_of(&reply)["error"], json!("too_many_calls"), "the minute is shared by every tool");
    // 60 refusals and one row for the minute's limit: calling on writes nothing more.
    let logged = rows(&db);
    assert_eq!(logged.len(), 61);
    assert_eq!(logged.iter().filter(|r| r.path == "describe").count(), 61);
    // A minute later the client may call again.
    let later =
        |now| Call { registry: tools::TOOLS, ask: answers.as_ref(), limits: &limits, now, today: today() };
    assert!(!call(&db, &later(noon() + 61), &mut session, "enrollment_calendar", json!({})).is_error);
    assert_eq!(answers.asked(), 1, "the pairing is asked about only for an offered tool");
}

#[test]
fn every_unverified_app_shares_one_ledger_and_its_limits() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let unsigned = Hello { signer: None, path: "/usr/local/bin/node".into() };
    let shared = ai_mcp::conversation_id(UNVERIFIED, "2026-12-05");
    let mut first = Session::new(Client::of(&unsigned, true, "s1"));
    assert!(!ask(&db, answers.as_ref(), &limits, &mut first, "book_overview", json!({})).is_error);
    assert_eq!(rows(&db)[0].conversation.as_deref(), Some(shared.as_str()));
    {
        let db = db.lock().unwrap();
        for _ in 0..199 {
            let row = ai_sent::New {
                at: noon(),
                month: "2026-12",
                destination: "Unverified app (/usr/local/bin/node)",
                path: "book_overview",
                body: Some("{}"),
                routing: None,
                requested_model: None,
                status: "sent",
                code: None,
                suppressed: 0,
                redactions: "{}",
                reserve: 0.0,
                retry: false,
                conversation: Some(&shared),
                turn: None,
            };
            ai_sent::record(&db, &row).unwrap();
        }
    }
    // A new session, as after reconnecting, is asked again but doesn't get a new daily cap.
    let mut again = Session::new(Client::of(&unsigned, true, "s2"));
    let reply = ask(&db, answers.as_ref(), &limits, &mut again, "book_overview", json!({}));
    assert_eq!(json_of(&reply)["error"], json!("daily_limit"));
    assert_eq!(answers.asked(), 2);
    // A verified app keeps its own.
    assert!(!ask(&db, answers.as_ref(), &limits, &mut verified(), "book_overview", json!({})).is_error);
    // The minute is shared too.
    let fresh = Limits::default();
    for n in 0..60 {
        let mut session = Session::new(Client::of(&unsigned, true, &format!("m{n}")));
        let reply = ask(&db, answers.as_ref(), &fresh, &mut session, "enrollment_calendar", json!({}));
        assert!(!reply.is_error, "call {n}: {}", reply.text);
    }
    let mut last = Session::new(Client::of(&unsigned, true, "m60"));
    let reply = ask(&db, answers.as_ref(), &fresh, &mut last, "enrollment_calendar", json!({}));
    assert_eq!(json_of(&reply)["error"], json!("too_many_calls"));
}

#[test]
fn a_pairing_follows_the_signer_and_never_an_unverified_app() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let mut first = verified();
    assert!(!ask(&db, answers.as_ref(), &limits, &mut first, "enrollment_calendar", json!({})).is_error);
    assert_eq!(answers.asked(), 1);
    assert_eq!(
        answers.prompts.lock().unwrap()[0],
        "Claude (signed by Example AI) wants to read your book's totals and public plan data. It sends what it \
         reads to its own AI provider, which may keep it."
    );
    // A new session of the same signer matches the stored pairing.
    assert!(!ask(&db, answers.as_ref(), &limits, &mut verified(), "enrollment_calendar", json!({})).is_error);
    assert_eq!(answers.asked(), 1);
    let stored = ai_mcp::clients(&db.lock().unwrap()).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        (stored[0].signer.as_str(), stored[0].allowed, stored[0].last_used),
        ("TEAMCLAUDE1:com.example.claude", true, Some(noon()))
    );

    // The same claim from a helper Nura can't verify, or no signer at all, is an unverified app.
    let untrusted = Client::of(&claude(), false, "s9");
    assert_eq!(
        (untrusted.verified, untrusted.name.as_str()),
        (false, "Unverified app (/Applications/Claude.app)")
    );
    let unsigned = Hello { signer: None, path: "/usr/local/bin/node".into() };
    for (n, client) in [untrusted, Client::of(&unsigned, true, "s10")].into_iter().enumerate() {
        let mut session = Session::new(client);
        assert!(
            !ask(&db, answers.as_ref(), &limits, &mut session, "enrollment_calendar", json!({})).is_error
        );
        assert!(
            !ask(&db, answers.as_ref(), &limits, &mut session, "enrollment_calendar", json!({})).is_error
        );
        assert_eq!(answers.asked(), 2 + n, "asked once a session, never matched to the stored pairing");
    }
    assert_eq!(ai_mcp::clients(&db.lock().unwrap()).unwrap().len(), 1, "an unverified app is never stored");
    assert_eq!(Client::of(&unsigned, true, "s11").name, "Unverified app (/usr/local/bin/node)");

    // A denied app is refused until the user removes it in Settings.
    let deny = Answers::new(false);
    let other =
        Hello { signer: Some(Signer { team: "TEAMOTHER1".into(), ..claude().signer.unwrap() }), ..claude() };
    let mut session = Session::new(Client::of(&other, true, "s3"));
    assert_eq!(
        ask(&db, deny.as_ref(), &limits, &mut session, "enrollment_calendar", json!({})),
        Reply::error(DENIED)
    );
    assert_eq!(
        ask(&db, deny.as_ref(), &limits, &mut session, "enrollment_calendar", json!({})),
        Reply::error(DENIED)
    );
    assert_eq!(deny.asked(), 1);
    ai_mcp::forget(&db.lock().unwrap(), "TEAMOTHER1:com.example.claude").unwrap();
    assert!(!ask(&db, answers.as_ref(), &limits, &mut session, "enrollment_calendar", json!({})).is_error);
}

/// A vault that is locked.
struct Locked;

impl Db for Locked {
    fn write<T>(&self, _: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        Err(AppError::Locked)
    }
}

#[test]
fn locked_or_switched_off_every_call_gets_the_fixed_text() {
    let answers = Answers::new(true);
    let limits = Limits::default();
    let at =
        Call { registry: tools::TOOLS, ask: answers.as_ref(), limits: &limits, now: noon(), today: today() };
    for name in ["book_overview", "enrollment_calendar", "describe", "turning_65"] {
        let reply = call(&Locked, &at, &mut verified(), name, json!({}));
        assert_eq!(
            reply,
            Reply { is_error: true, text: "Open Nura and unlock it to use these tools.".into() }
        );
    }
    // The relay off, or the assistant off: the same answer, and nothing is logged.
    let db = Mutex::new(vault());
    turn(&db.lock().unwrap(), false).unwrap();
    assert_eq!(call(&db, &at, &mut verified(), "book_overview", json!({})), Reply::closed());
    turn(&db.lock().unwrap(), true).unwrap();
    settings::set(&db.lock().unwrap(), crate::ai::ENABLED, "0").unwrap();
    assert_eq!(call(&db, &at, &mut verified(), "book_overview", json!({})), Reply::closed());
    assert!(rows(&db).is_empty());
    assert_eq!(answers.asked(), 0);
}

/// Copies a customer's name into a result, as a careless tool might.
fn copy_name(ctx: &Ctx, _: Value) -> Result<Sent> {
    let names = assistant::labels(ctx.db(), "customer", &["a00".to_owned()])?;
    let name = names.first().map(|(_, name)| name.clone()).unwrap_or_default();
    Ok(ctx.envelope(Outcome::Ok, Period::Ytd, Some(sanitize(Public::Name, &name))))
}

static LEAKY: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    vec![Tool {
        name: "copy_name",
        phase: 5,
        read_only: true,
        open_world: false,
        mcp: Mcp::Yes,
        needs: &[],
        input: || schema::object(&[], &[]),
        output: || json!({}),
        run: copy_name,
    }]
});

#[test]
fn a_seeded_leak_is_blocked_before_it_reaches_the_socket() {
    let db = Mutex::new(vault());
    let answers = Answers::new(true);
    let limits = Limits::default();
    let at = Call { registry: &LEAKY, ask: answers.as_ref(), limits: &limits, now: noon(), today: today() };
    let reply = call(&db, &at, &mut verified(), "copy_name", json!({}));
    assert_eq!(reply, Reply { is_error: true, text: BLOCKED.into() });
    assert!(!reply.text.contains("Synthetic"));
    let logged = rows(&db);
    assert_eq!((logged[0].status.as_str(), logged[0].code.as_deref()), ("blocked", Some("tripwire_name")));
    assert_eq!(ai_sent::body(&db.lock().unwrap(), logged[0].id).unwrap(), None, "no bytes are kept");
}

#[test]
fn settings_list_the_paired_apps_and_the_helper_path() {
    let db = vault();
    ai_mcp::decide(&db, "TEAMCLAUDE1:com.example.claude", "Claude (signed by Example AI)", true).unwrap();
    let shown = status(&db).unwrap();
    assert!(shown.available && shown.on);
    assert_eq!(shown.clients.len(), 1);
    assert!(shown.helper.ends_with("/nura-mcp"), "{}", shown.helper);
    turn(&db, false).unwrap();
    assert!(!status(&db).unwrap().on);
    // The switch stays on this device.
    let setting = crate::sync::classes::table("setting").unwrap();
    assert!(!setting.syncs_key(ENABLED));
}

// MARK: over the socket

mod wire {
    use std::{os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc};

    use rmcp::ServiceExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    use super::*;
    use crate::ai::mcp::{
        helper::Relay,
        socket::{self, Peers, Server},
    };

    /// A peer check with a fixed answer.
    struct Fixed(bool);

    impl Peers for Fixed {
        fn ours(&self, _: std::os::unix::io::RawFd) -> bool {
            self.0
        }
    }

    /// Nura's end on a temporary folder, serving the synthetic vault.
    fn app(db: Connection, ask: Arc<Answers>) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let listener = socket::bind(dir.path()).unwrap();
        let server = Server {
            db: Arc::new(Mutex::new(db)),
            ask,
            peers: Arc::new(Fixed(true)),
            limits: Limits::default(),
            registry: tools::TOOLS,
            clock,
        };
        socket::serve(listener, Arc::new(server));
        let path = socket::path(dir.path());
        (dir, path)
    }

    #[test]
    fn the_socket_is_0600_in_a_0700_folder() {
        let dir = tempfile::tempdir().unwrap();
        // A folder an earlier build left open is closed again.
        std::fs::create_dir(socket::folder(dir.path())).unwrap();
        std::fs::set_permissions(socket::folder(dir.path()), std::fs::Permissions::from_mode(0o755)).unwrap();
        let listener = socket::bind(dir.path()).unwrap();
        let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(socket::folder(dir.path())), 0o700);
        assert_eq!(mode(socket::path(dir.path())), 0o600);
        // A second bind, as after a crash, replaces the old socket.
        drop(listener);
        assert!(socket::bind(dir.path()).is_ok());
        assert_eq!(socket::app_dir().unwrap().file_name().unwrap(), socket::IDENTIFIER);
        let config: Value = serde_json::from_str(include_str!("../../../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], json!(socket::IDENTIFIER), "the helper looks in the app's folder");
    }

    /// Speaks to the helper as an MCP client: sends each message and reads a reply for each request.
    fn exchange(relay: Relay, messages: Vec<Value>) -> Vec<Value> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async move {
            let (server_end, client_end) = tokio::io::duplex(1 << 20);
            let serving = tokio::spawn(async move {
                if let Ok(running) = relay.serve(server_end).await {
                    let _ = running.waiting().await;
                }
            });
            let (read, mut write) = tokio::io::split(client_end);
            let mut lines = BufReader::new(read).lines();
            let mut out = vec![];
            for message in messages {
                write.write_all(format!("{message}\n").as_bytes()).await.unwrap();
                if message.get("id").is_some() {
                    let line = lines.next_line().await.unwrap().expect("a reply");
                    out.push(serde_json::from_str(&line).unwrap());
                }
            }
            drop(write);
            serving.abort();
            out
        })
    }

    fn names(listed: &Value) -> Vec<String> {
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn text(reply: &Value) -> Value {
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn mcp_names() -> Vec<String> {
        listed().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn a_2025_11_25_client_initializes_lists_and_calls() {
        let answers = Answers::new(true);
        let (_dir, path) = app(vault(), Arc::clone(&answers));
        let replies = exchange(
            Relay::new(Some(path), claude()),
            vec![
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                    "protocolVersion": "2025-11-25", "capabilities": {},
                    "clientInfo": { "name": "Claude Desktop", "version": "1.0.0" } } }),
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
                json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
                json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
                    "name": "turning_65", "arguments": { "months_ahead": 3 } } }),
                json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
                    "name": "describe", "arguments": { "handle": "p_aaaaaa" } } }),
            ],
        );
        assert_eq!(replies[0]["result"]["protocolVersion"], json!("2025-11-25"));
        assert_eq!(replies[0]["result"]["serverInfo"]["name"], json!("nura"));
        assert_eq!(names(&replies[1]), mcp_names());
        assert_eq!(replies[2]["result"]["isError"], json!(false));
        let out = text(&replies[2]);
        assert_eq!(out["data"]["months"]["total"]["value"], json!(27));
        assert!(out["data"].get("set").is_none());
        assert_eq!(replies[3]["result"]["isError"], json!(true));
        assert_eq!(text(&replies[3])["error"], json!("unknown_tool"));
        assert_eq!(answers.asked(), 1);
    }

    /// The request metadata a 2026-07-28 client sends with every request.
    fn meta(client: &str) -> Value {
        json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": client, "version": "1.0.0" },
            "io.modelcontextprotocol/clientCapabilities": {},
        })
    }

    fn modern(client: &str) -> Vec<Value> {
        vec![
            json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": { "_meta": meta(client) } }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": { "_meta": meta(client) } }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
                "_meta": meta(client), "name": "book_overview", "arguments": {} } }),
        ]
    }

    #[test]
    fn a_2026_07_28_client_discovers_and_sends_meta_with_each_request() {
        let answers = Answers::new(true);
        let (_dir, path) = app(vault(), Arc::clone(&answers));
        let replies = exchange(Relay::new(Some(path.clone()), claude()), modern("Claude Desktop"));
        let found = &replies[0]["result"];
        assert!(found["supportedVersions"].as_array().unwrap().contains(&json!("2026-07-28")), "{found}");
        assert!(found["supportedVersions"].as_array().unwrap().contains(&json!("2025-11-25")));
        assert!(found["capabilities"]["tools"].is_object());
        assert_eq!(names(&replies[1]), mcp_names());
        assert_eq!(replies[2]["result"]["isError"], json!(false), "{}", replies[2]);
        assert_eq!(text(&replies[2])["data"]["in_force"]["value"], json!(57));
        // Another session with a new clientInfo name and the same signer matches the pairing.
        let replies = exchange(Relay::new(Some(path), claude()), modern("Renamed Client"));
        assert_eq!(replies[2]["result"]["isError"], json!(false));
        assert_eq!(answers.asked(), 1);
    }

    #[test]
    fn with_nura_closed_every_call_gets_the_fixed_text() {
        let dir = tempfile::tempdir().unwrap();
        let replies =
            exchange(Relay::new(Some(socket::path(dir.path())), claude()), modern("Claude Desktop"));
        assert_eq!(names(&replies[1]), mcp_names(), "the list needs no app");
        assert_eq!(replies[2]["result"]["isError"], json!(true));
        assert_eq!(replies[2]["result"]["content"][0]["text"], json!(CLOSED));
    }

    #[test]
    fn a_locked_vault_closes_the_socket_answers_too() {
        let db = vault();
        settings::set(&db, crate::ai::ENABLED, "0").unwrap();
        let answers = Answers::new(true);
        let (_dir, path) = app(db, Arc::clone(&answers));
        let replies = exchange(Relay::new(Some(path), claude()), modern("Claude Desktop"));
        assert_eq!(replies[2]["result"]["content"][0]["text"], json!(CLOSED));
        assert_eq!(answers.asked(), 0);
    }
}
