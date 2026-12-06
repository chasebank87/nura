use std::sync::{Arc, Mutex};

use serde_json::json;

use super::{
    fake::{Fake, Script},
    *,
};
use crate::ai::outbound::{Request, ToolSet};

/// The body is built by `outbound.rs`; the alias keeps this file from writing its struct name before a brace.
type Body = Outbound;

fn body() -> Body {
    Outbound::build(Request::DigestNarration(&[]), &ToolSet::default()).unwrap()
}

fn content(text: &str) -> String {
    json!({ "choices": [{ "index": 0, "delta": { "content": text } }] }).to_string()
}

/// Feeds a stream in the given pieces and returns every value, or the first failure.
fn read(pieces: &[&[u8]]) -> std::result::Result<Vec<Value>, Failure> {
    let mut sse = Sse::default();
    let mut out = vec![];
    for piece in pieces {
        out.extend(sse.feed(piece)?);
    }
    out.extend(sse.finish()?);
    Ok(out)
}

fn run(script: Script) -> Streamed {
    let fake = Fake::new([script]);
    let mut seen = String::new();
    let streamed = stream(&fake, next_id(), &body(), &mut |t| seen.push_str(t));
    assert_eq!(seen, streamed.text, "every piece of text reached the callback");
    streamed
}

#[test]
fn a_chunk_split_mid_line_reads_the_same() {
    let whole = format!("data: {}\n\ndata: {}\r\n\r\ndata: [DONE]\n\n", content("Thirty-"), content("two é"));
    let bytes = whole.as_bytes();
    let expected = read(&[bytes]).unwrap();
    assert_eq!(expected.len(), 2);
    // Every split point, including inside "data:", inside the JSON and inside the two-byte é.
    for at in 1..bytes.len() {
        assert_eq!(read(&[&bytes[..at], &bytes[at..]]).unwrap(), expected, "split at {at}");
    }
    let bytewise: Vec<&[u8]> = bytes.chunks(1).collect();
    assert_eq!(read(&bytewise).unwrap(), expected);
}

#[test]
fn keep_alive_lines_are_skipped() {
    let text = format!(
        ": OPENROUTER PROCESSING\n\n: OPENROUTER PROCESSING\n\ndata: {}\n\n:\n\ndata: [DONE]\n\n",
        content("Hi")
    );
    let values = read(&[text.as_bytes()]).unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(delta_text(&values[0]), Some("Hi"));
}

#[test]
fn a_multi_line_event_joins_its_data() {
    let text = "data: {\"choices\":\ndata: [{\"delta\":{\"content\":\"a\"}}]}\n\ndata: [DONE]\n\n";
    let values = read(&[text.as_bytes()]).unwrap();
    assert_eq!(delta_text(&values[0]), Some("a"));
}

#[test]
fn done_ends_the_stream_and_its_absence_fails() {
    let text = format!("data: {}\n\ndata: [DONE]\n\ndata: {}\n\n", content("a"), content("after"));
    assert_eq!(read(&[text.as_bytes()]).unwrap().len(), 1, "nothing after [DONE] counts");
    let cut = format!("data: {}\n\n", content("a"));
    assert_eq!(read(&[cut.as_bytes()]), Err(Failure::Incomplete));
    // The last event needs no blank line after it.
    assert_eq!(read(&[b"data: [DONE]"]).unwrap(), Vec::<Value>::new());
    let streamed = run(Script::Reply { status: 200, chunks: vec![cut.into_bytes()], retry_after: None });
    assert_eq!((streamed.text.as_str(), streamed.failure), ("a", Some(Failure::Incomplete)));
}

#[test]
fn an_error_event_after_content_fails_and_keeps_the_text() {
    let error = json!({
        "id": "gen-1",
        "error": { "code": "server_error", "message": "Provider disconnected" },
        "choices": [{ "index": 0, "delta": { "content": "" }, "finish_reason": "error" }]
    });
    let streamed = run(Script::events(&[&content("Thirty-two "), &content("clients"), &error.to_string()]));
    assert_eq!(streamed.text, "Thirty-two clients");
    assert_eq!(streamed.failure, Some(Failure::Upstream));
    assert!(streamed.started);
    assert_eq!(streamed.chunks.len(), 2);
    assert!(!format!("{streamed:?}").contains("Provider disconnected"), "the upstream message is dropped");

    // An `event: error` field fails too, with or without data.
    let named = format!("data: {}\n\nevent: error\ndata: {{\"message\":\"x\"}}\n\n", content("a"));
    assert_eq!(read(&[named.as_bytes()]), Err(Failure::Upstream));
    assert_eq!(read(&[b"event: error\n\n"]), Err(Failure::Upstream));
    assert_eq!(read(&[b"data: not json\n\n"]), Err(Failure::Malformed));
}

#[test]
fn a_200_body_with_an_error_and_no_choices_fails() {
    let error = r#"{"error":{"code":502,"message":"Upstream said no"}}"#;
    let streamed = run(Script::body(200, error));
    assert_eq!(streamed.failure, Some(Failure::Upstream));
    assert_eq!(streamed.text, "");
    assert!(!format!("{streamed:?}").contains("Upstream said no"));

    let fake = Fake::new([Script::body(200, error), Script::body(200, r#"{"choices":[],"error":null}"#)]);
    assert_eq!(call(&fake, 1, Route::Chat(&body())), Err(Failure::Upstream));
    assert_eq!(call(&fake, 2, Route::Chat(&body())).unwrap(), json!({ "choices": [], "error": null }));
    let fake = Fake::new([Script::body(200, "<html>")]);
    assert_eq!(call(&fake, 3, Route::Key), Err(Failure::Malformed));
}

#[test]
fn statuses_map_to_fixed_codes() {
    let in_flight = r#"{"error":{"code":402,"metadata":{"limit_source":"openrouter_in_flight_budget"}}}"#;
    let context = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
    for (status, error, failure) in [
        (400, "", Failure::Rejected),
        (401, r#"{"error":{"message":"No auth credentials found"}}"#, Failure::BadKey),
        (402, r#"{"error":{"code":402,"message":"Insufficient credits"}}"#, Failure::NoCredits),
        (402, in_flight, Failure::Busy),
        (403, "", Failure::Forbidden),
        (429, "", Failure::Busy),
        (502, "", Failure::Unavailable),
        (503, "{}", Failure::Unavailable),
        (500, context, Failure::Rejected),
        (500, "", Failure::Upstream),
        (404, "not json", Failure::Upstream),
    ] {
        let streamed = run(Script::body(status, error));
        assert_eq!(streamed.failure, Some(failure), "{status} {error}");
        assert!(!streamed.started, "an error body is not a stream byte");
        let fake = Fake::new([Script::body(status, error)]);
        assert_eq!(call(&fake, 1, Route::Models), Err(failure), "{status} {error}");
    }
    let fake = Fake::new([Script::Reply { status: 429, chunks: vec![], retry_after: Some(7) }]);
    let streamed = stream(&fake, 1, &body(), &mut |_| {});
    assert_eq!((streamed.failure, streamed.retry_after), (Some(Failure::Busy), Some(7)));
    assert!(Failure::Busy.retryable() && Failure::Unavailable.retryable() && !Failure::Upstream.retryable());
}

#[test]
fn swift_failures_pass_through_and_say_whether_anything_left() {
    for failure in [Failure::Timeout, Failure::Redirect, Failure::BodyTooLarge, Failure::NoKey] {
        assert_eq!(run(Script::Fail(failure)).failure, Some(failure));
    }
    assert!(
        Failure::Refused.before_send() && Failure::BodyTooLarge.before_send() && Failure::NoKey.before_send()
    );
    assert!(!Failure::Timeout.before_send() && !Failure::Cancelled.before_send());
}

#[test]
fn only_a_chat_carries_a_body() {
    let out = body();
    let fake = Fake::new([Script::events(&[]), Script::body(200, "{}"), Script::body(200, "{}")]);
    stream(&fake, 1, &out, &mut |_| {});
    call(&fake, 2, Route::Key).unwrap();
    call(&fake, 3, Route::Zdr).unwrap();
    assert_eq!(
        fake.sent(),
        [
            ("POST", "/api/v1/chat/completions", out.bytes().to_vec()),
            ("GET", "/api/v1/key", vec![]),
            ("GET", "/api/v1/endpoints/zdr", vec![]),
        ]
    );
}

fn zdr_list(tag: &str) -> Script {
    let list = json!({ "data": [
        { "model_id": "anthropic/claude-haiku-5.5", "tag": tag, "safety_retention": false,
          "supported_parameters": ["tools", "structured_outputs", "max_tokens"], "pricing": {} },
        { "model_id": "deepseek/deepseek-v4.1-flash", "tag": "wafer/us", "safety_retention": false,
          "supported_parameters": ["tools"] },
        { "model_id": "deepseek/deepseek-v4.1-flash", "tag": "google-vertex/global", "safety_retention": true,
          "supported_parameters": ["tools", "structured_outputs"] },
        { "model_id": "example/model", "tag": "fireworks/spot" },
        { "model_id": "example/model", "tag": "Bad Slug\"" },
        { "model_id": "example/model" }
    ] });
    Script::body(200, &list.to_string())
}

#[test]
fn the_zdr_list_keeps_full_slugs_and_the_safety_retention_flag() {
    let fake = Fake::new([zdr_list("google-vertex/global")]);
    let list = Catalog::new().zdr(&fake, 1_000).unwrap();
    let endpoint = |model: &str, provider: &str, safety_retention, tools, structured| Endpoint {
        model: model.into(),
        provider: provider.into(),
        safety_retention,
        tools,
        structured,
    };
    assert_eq!(
        list,
        [
            endpoint("anthropic/claude-haiku-5.5", "google-vertex/global", false, true, true),
            endpoint("deepseek/deepseek-v4.1-flash", "wafer/us", false, true, false),
            endpoint("deepseek/deepseek-v4.1-flash", "google-vertex/global", true, true, true),
            // A missing flag counts as Safety Retention.
            endpoint("example/model", "fireworks/spot", true, false, false),
        ]
    );
}

#[test]
fn the_zdr_cache_refreshes_after_a_day_and_reports_stale_when_it_cant() {
    let fake = Fake::new([zdr_list("amazon-bedrock")]);
    let mut catalog = Catalog::new();
    let start = 50_000;
    let first = catalog.zdr(&fake, start).unwrap();
    assert_eq!(first[0].provider, "amazon-bedrock");
    // Within the day the cache answers, so the fake, which has no script left, isn't asked.
    assert_eq!(catalog.zdr(&fake, start + CACHE_SECONDS - 1).unwrap(), first);
    assert_eq!(fake.sent().len(), 1);
    // After a day it asks again.
    fake.push(zdr_list("google-vertex/global"));
    let second = catalog.zdr(&fake, start + CACHE_SECONDS).unwrap();
    assert_eq!(second[0].provider, "google-vertex/global");
    assert_eq!(fake.sent().len(), 2);
    // A day later the refresh fails: the list is stale, and routing gets none.
    fake.push(Script::Fail(Failure::Offline));
    assert_eq!(catalog.zdr(&fake, start + 2 * CACHE_SECONDS), Err(NoZdr::Stale(Failure::Offline)));
    // It stays stale, asking each time, until a refresh works.
    fake.push(Script::body(503, ""));
    assert_eq!(catalog.zdr(&fake, start + 2 * CACHE_SECONDS + 60), Err(NoZdr::Stale(Failure::Unavailable)));
    fake.push(zdr_list("amazon-bedrock"));
    assert!(catalog.zdr(&fake, start + 2 * CACHE_SECONDS + 120).is_ok());
    // A clock that went back doesn't keep an old list fresh.
    fake.push(Script::Fail(Failure::Timeout));
    assert_eq!(catalog.zdr(&fake, start), Err(NoZdr::Stale(Failure::Timeout)));

    let never = Fake::new([Script::body(200, r#"{"nope":1}"#)]);
    assert_eq!(Catalog::new().zdr(&never, start), Err(NoZdr::Unfetched(Failure::Malformed)));
}

#[test]
fn the_model_list_keeps_prices_and_stays_shown_when_stale() {
    let list = json!({ "data": [
        { "id": "anthropic/claude-haiku-5.5", "name": "Anthropic: Claude Haiku 5.5", "context_length": 1_000_000,
          "pricing": { "prompt": "0.0000001", "completion": "0.0000005" },
          "supported_parameters": ["tools", "structured_outputs"] },
        { "id": "openrouter/auto", "name": "Auto", "pricing": { "prompt": "-1", "completion": "-1" } },
        { "id": "example/free", "name": "Free", "pricing": { "prompt": "0", "completion": "0" } }
    ] });
    let fake = Fake::new([Script::body(200, &list.to_string())]);
    let mut catalog = Catalog::new();
    let listed = catalog.models(&fake, 10).unwrap();
    assert_eq!(listed.stale, None);
    assert_eq!(
        listed.list[0],
        Model {
            id: "anthropic/claude-haiku-5.5".into(),
            name: "Anthropic: Claude Haiku 5.5".into(),
            context: 1_000_000,
            prompt: 0.0000001,
            completion: 0.0000005,
            tools: true,
            structured: true,
        }
    );
    assert_eq!(
        listed.list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["anthropic/claude-haiku-5.5", "example/free"]
    );
    fake.push(Script::Fail(Failure::Offline));
    let stale = catalog.models(&fake, 10 + CACHE_SECONDS).unwrap();
    assert_eq!((stale.list, stale.stale), (listed.list, Some(Failure::Offline)));
    assert_eq!(Catalog::new().models(&Fake::default(), 0), Err(Failure::Offline));
}

fn collect() -> (Arc<Mutex<Vec<Delta>>>, impl Fn(&Delta) + Send + 'static) {
    let seen = Arc::new(Mutex::new(vec![]));
    let sink = Arc::clone(&seen);
    (seen, move |d: &Delta| sink.lock().unwrap().push(d.clone()))
}

#[test]
fn a_turn_streams_on_its_own_thread_and_can_be_read_again() {
    let fake = Arc::new(Fake::new([Script::events(&[&content("Thirty-two "), &content("clients.")])]));
    let (seen, emit) = collect();
    let caller = std::thread::current().id();
    let handle = start(fake, "c-turn".into(), body(), move |d| {
        assert_ne!(std::thread::current().id(), caller, "the turn runs on its own thread");
        emit(d);
    });
    let streamed = handle.join().unwrap();
    assert_eq!(streamed.text, "Thirty-two clients.");
    let seen = seen.lock().unwrap().clone();
    let delta = |seq, text: &str, done| Delta {
        conversation: "c-turn".into(),
        seq,
        text: text.into(),
        done,
        failure: None,
    };
    assert_eq!(seen, [delta(1, "Thirty-two ", false), delta(2, "clients.", false), delta(3, "", true)]);
    assert_eq!(
        view("c-turn"),
        Some(TurnView { seq: 3, text: "Thirty-two clients.".into(), done: true, failure: None })
    );
    assert_eq!(view("c-none"), None);
    let event = serde_json::to_value(&seen[0]).unwrap();
    assert_eq!(
        event,
        json!({ "conversation": "c-turn", "seq": 1, "text": "Thirty-two ", "done": false, "failure": null })
    );
}

#[test]
fn cancelling_mid_stream_stops_the_deltas() {
    let pieces: Vec<String> = (0..10).map(|i| content(&format!("{i} "))).collect();
    let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
    let fake = Arc::new(Fake::new([Script::events(&refs)]));
    let (seen, emit) = collect();
    let handle = start(fake, "c-cancel".into(), body(), move |d| {
        emit(d);
        if d.seq == 2 {
            cancel("c-cancel");
        }
    });
    let streamed = handle.join().unwrap();
    assert_eq!(streamed.failure, Some(Failure::Cancelled));
    assert_eq!(streamed.text, "0 1 ");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), ["0 ", "1 ", ""]);
    assert_eq!(seen.last().unwrap().failure, Some(Failure::Cancelled));
    assert!(seen.last().unwrap().done);
}

#[test]
fn a_new_turn_cancels_the_one_before_and_cancel_all_stops_every_turn() {
    let first = Arc::new(Fake::default());
    let id = u64::MAX - 1;
    turns().insert(
        "c-again".into(),
        Turn { id, transport: Arc::clone(&first) as Arc<dyn Transport>, view: TurnView::default() },
    );
    let second = Arc::new(Fake::new([Script::events(&[])]));
    let handle = start(second, "c-again".into(), body(), |_| {});
    handle.join().unwrap();
    assert!(first.is_cancelled(id), "the earlier turn was cancelled");

    let other = Arc::new(Fake::default());
    turns().insert(
        "c-all".into(),
        Turn { id: 7, transport: Arc::clone(&other) as Arc<dyn Transport>, view: TurnView::default() },
    );
    let done = TurnView { done: true, ..TurnView::default() };
    turns().insert(
        "c-done".into(),
        Turn { id: 8, transport: Arc::clone(&other) as Arc<dyn Transport>, view: done },
    );
    cancel_all();
    assert!(other.is_cancelled(7));
    assert!(!other.is_cancelled(8));
    assert_eq!(view("c-done"), None, "a finished turn is forgotten");
    assert!(view("c-all").is_some(), "a running turn stays until its thread ends");
}
