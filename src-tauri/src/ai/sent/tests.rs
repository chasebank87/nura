use std::{
    cell::Cell as Counter,
    sync::{Mutex, atomic::AtomicUsize, atomic::Ordering},
};

use chrono::NaiveDate;
use serde_json::json;

use super::*;
use crate::{
    ai::{
        outbound::Match,
        transport::fake::{Fake, Script},
    },
    records::ai_sent::{self, Listed},
    vault::db::memory,
};

/// A test price table: input free, output $0.00002 a token, so 1,000 output tokens reserve $0.02.
pub(crate) fn prices() -> Vec<Model> {
    vec![
        Model {
            id: "test/cheap".into(),
            name: "Cheap".into(),
            context: 100_000,
            prompt: 0.0,
            completion: 0.000_02,
            tools: true,
            structured: true,
        },
        Model {
            id: "test/dear".into(),
            name: "Dear".into(),
            context: 100_000,
            prompt: 0.000_001,
            completion: 0.000_05,
            tools: true,
            structured: true,
        },
    ]
}

pub(crate) fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()
}

/// A call to the cheap model with 1,000 output tokens: a $0.02 reserve.
pub(crate) fn call() -> Call<'static> {
    Call {
        ask: Ask { models: vec!["test/cheap".into()], max_tokens: 1000, web_searches: 0 },
        routing: Some(json!({ "zdr": true, "only": ["test/vertex"] })),
        redactions: BTreeMap::from([("name", 2), ("phone", 1)]),
        conversation: Some("conv-1"),
        turn: Some("turn-1"),
        today: day(),
        at: 1_797_000_000,
    }
}

/// A small chat body. Only `outbound.rs` makes one.
pub(crate) use crate::ai::outbound::test_body as body;

/// A whole streamed answer that cost `cost`.
pub(crate) fn answered(cost: f64) -> Script {
    Script::events(&[
        r#"{"id":"gen-5ynth","model":"test/cheap","provider":"Test Cloud","choices":[{"delta":{"content":"Done."}}]}"#,
        &format!(r#"{{"id":"gen-5ynth","choices":[],"usage":{{"cost":{cost}}}}}"#),
    ])
}

pub(crate) fn db() -> Mutex<Connection> {
    Mutex::new(memory())
}

pub(crate) fn rows(db: &Mutex<Connection>) -> Vec<Listed> {
    let mut all = ai_sent::list(&db.lock().unwrap(), false, 100, 0).unwrap();
    all.reverse();
    all
}

pub(crate) fn go(db: &Mutex<Connection>, fake: &Fake, current: bool) -> Attempt {
    send(db, fake, &prices(), &call(), Ok(&body()), false, &|| current, &mut |_| {})
}

#[test]
fn every_status_has_its_copy() {
    for status in Stage::ALL {
        let want = if matches!(status, Stage::Blocked | Stage::FailedBeforeSend) {
            "Nothing was sent."
        } else {
            "Nura can't tell whether OpenRouter got this request."
        };
        assert_eq!(status.copy(), want, "{status:?}");
        assert_eq!(Stage::parse(status.as_str()), Some(status));
        assert_eq!(json!(status), json!(status.as_str()));
    }
}

#[test]
fn every_failure_code_is_its_name() {
    use Failure::*;
    for failure in [
        Refused,
        BodyTooLarge,
        NoKey,
        Offline,
        Timeout,
        Redirect,
        ResponseTooLarge,
        Cancelled,
        Rejected,
        BadKey,
        NoCredits,
        Forbidden,
        Failure::Blocked,
        Busy,
        Unavailable,
        Upstream,
        Malformed,
        Incomplete,
    ] {
        assert_eq!(json!(failure), json!(failure.code()));
    }
}

#[test]
fn an_answer_is_logged_before_it_is_sent_and_settled_after() {
    let db = db();
    let fake = Fake::new([answered(0.004)]);
    let outcome = go(&db, &fake, true);
    let Attempt::Attempted { id, status, cost, ref streamed } = outcome else { panic!("{outcome:?}") };
    assert_eq!((status, cost, streamed.text.as_str()), (Stage::ResponseReceived, Some(0.004), "Done."));
    assert_eq!(outcome.copy(), CANT_TELL);
    let sent = fake.sent();
    assert_eq!(sent.len(), 1);
    let [row] = &rows(&db)[..] else { panic!() };
    assert_eq!((row.id, row.status.as_str()), (id, "response_received"));
    assert_eq!(row.bytes as usize, sent[0].2.len());
    assert_eq!(row.path, "/api/v1/chat/completions");
    assert_eq!(row.destination, "openrouter");
    assert_eq!(row.requested_model.as_deref(), Some("test/cheap"));
    assert_eq!(row.served_model.as_deref(), Some("test/cheap"));
    assert_eq!(row.provider.as_deref(), Some("Test Cloud"));
    assert_eq!(row.generation.as_deref(), Some("gen-5ynth"));
    assert_eq!(row.redactions, r#"{"name":2,"phone":1}"#);
    assert_eq!((row.cost, row.reserve), (Some(0.004), 0.02));
    assert_eq!((row.conversation.as_deref(), row.turn.as_deref()), (Some("conv-1"), Some("turn-1")));
    assert!(!row.other_device);
    let stored = ai_sent::body(&db.lock().unwrap(), row.id).unwrap().unwrap();
    assert_eq!(stored.as_bytes(), &sent[0].2[..], "the exact bytes");
    let spend = ai_sent::spend(&db.lock().unwrap(), "2026-12").unwrap();
    assert_eq!((spend.settled, spend.held, spend.requests), (0.004, 0.0, 1));
}

#[test]
fn a_failing_insert_sends_nothing_and_says_so() {
    let db = db();
    ai_sent::refuse_inserts(&db.lock().unwrap());
    let fake = Fake::new([answered(0.004)]);
    let outcome = go(&db, &fake, true);
    assert!(matches!(outcome, Attempt::Held(Held::Unlogged)), "{outcome:?}");
    assert!(fake.sent().is_empty(), "the transport got no bytes");
    assert!(outcome.nothing_sent());
    assert_eq!(outcome.copy(), "Nothing was sent.");
}

#[test]
fn a_row_that_cant_be_marked_sent_sends_nothing() {
    let db = db();
    ai_sent::refuse_updates(&db.lock().unwrap());
    let fake = Fake::new([answered(0.004)]);
    let outcome = go(&db, &fake, true);
    assert!(matches!(outcome, Attempt::Held(Held::Unlogged)), "{outcome:?}");
    assert!(fake.sent().is_empty());
    assert_eq!(outcome.copy(), NOTHING_SENT);
    // The row couldn't change either, so it stays `prepared`, which never claims nothing was sent.
    assert_eq!(rows(&db)[0].status, "prepared");
}

#[test]
fn a_tripwire_block_writes_its_kind_and_no_bytes() {
    let db = db();
    let fake = Fake::new([answered(0.004)]);
    let blocked = Blocked::Tripwire(Match::Phone);
    let outcome = send(&db, &fake, &prices(), &call(), Err(blocked), false, &|| true, &mut |_| {});
    assert!(matches!(outcome, Attempt::Blocked { id: Some(_), .. }), "{outcome:?}");
    assert!(fake.sent().is_empty());
    assert_eq!(
        outcome.copy(),
        "Nura stopped this request because it held a customer's details. Nothing was sent."
    );
    let [row] = &rows(&db)[..] else { panic!() };
    assert_eq!((row.status.as_str(), row.code.as_deref()), ("blocked", Some("tripwire_phone")));
    assert_eq!(row.bytes, 0);
    assert_eq!(row.reserve, 0.0);
    assert_eq!(ai_sent::body(&db.lock().unwrap(), row.id).unwrap(), None);
    let blocked = ai_sent::list(&db.lock().unwrap(), true, 10, 0).unwrap();
    assert_eq!(blocked.len(), 1, "the blocked filter finds it");
}

#[test]
fn the_blocked_filter_keeps_only_blocked_rows() {
    let db = db();
    let fake = Fake::new([answered(0.001)]);
    go(&db, &fake, true);
    send(&db, &fake, &prices(), &call(), Err(Blocked::Tripwire(Match::Name)), false, &|| true, &mut |_| {});
    let conn = db.lock().unwrap();
    assert_eq!(ai_sent::list(&conn, false, 10, 0).unwrap().len(), 2);
    let blocked = ai_sent::list(&conn, true, 10, 0).unwrap();
    assert_eq!(blocked.iter().map(|r| r.status.as_str()).collect::<Vec<_>>(), ["blocked"]);
}

#[test]
fn a_cancel_after_the_handoff_is_unknown_and_keeps_its_reserve() {
    let db = db();
    let fake = Fake::new([Script::Fail(Failure::Cancelled)]);
    let outcome = go(&db, &fake, false);
    assert_eq!(outcome.status(), Some(Stage::DeliveryUnknown));
    assert_eq!(fake.sent().len(), 1);
    assert_eq!(outcome.copy(), "Nura can't tell whether OpenRouter got this request.");
    let [row] = &rows(&db)[..] else { panic!() };
    assert_eq!(
        (row.status.as_str(), row.code.as_deref(), row.cost),
        ("delivery_unknown", Some("cancelled"), None)
    );
    assert_eq!(ai_sent::spend(&db.lock().unwrap(), "2026-12").unwrap().held, 0.02);
}

#[test]
fn a_stream_that_breaks_off_is_unknown_and_not_retried() {
    let db = db();
    let broken = Script::Reply {
        status: 200,
        chunks: vec![
            br#"data: {"choices":[{"delta":{"content":"Half"}}]}

"#
            .to_vec(),
        ],
        retry_after: None,
    };
    let fake = Fake::new([broken, answered(0.001)]);
    let waited = Counter::new(0);
    let outcome = send_with_retries(
        &db,
        &fake,
        &prices(),
        &call(),
        Ok(&body()),
        &|| true,
        &mut |_| {
            waited.set(waited.get() + 1);
            true
        },
        &mut |_| {},
    );
    assert_eq!(outcome.status(), Some(Stage::DeliveryUnknown));
    assert_eq!((fake.sent().len(), waited.get()), (1, 0));
    let Attempt::Attempted { streamed, .. } = outcome else { panic!() };
    assert_eq!(streamed.text, "Half", "the partial answer stays");
}

#[test]
fn a_reply_after_a_lock_is_discarded() {
    let db = db();
    let fake = Fake::new([answered(0.003)]);
    let outcome = go(&db, &fake, false);
    assert_eq!(outcome.status(), Some(Stage::ResponseDiscarded));
    let [row] = &rows(&db)[..] else { panic!() };
    assert_eq!((row.status.as_str(), row.cost), ("response_discarded", Some(0.003)));
}

#[test]
fn a_settle_the_lock_refused_is_written_at_the_next_unlock() {
    /// Refuses every write after the first `allowed`, as a vault that locked mid-call does.
    struct Locking {
        db: Mutex<Connection>,
        allowed: usize,
        writes: AtomicUsize,
    }
    impl Db for Locking {
        fn write<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
            if self.writes.fetch_add(1, Ordering::SeqCst) >= self.allowed {
                return Err(crate::error::AppError::Locked);
            }
            self.db.write(work)
        }
    }
    let locking = Locking { db: db(), allowed: 2, writes: AtomicUsize::new(0) };
    let fake = Fake::new([answered(0.003)]);
    let outcome = send(&locking, &fake, &prices(), &call(), Ok(&body()), false, &|| false, &mut |_| {});
    assert_eq!(outcome.status(), Some(Stage::ResponseDiscarded));
    assert_eq!(rows(&locking.db)[0].status, "sent");
    let mut conn = locking.db.lock().unwrap();
    recover(&mut conn, 1_797_000_010).unwrap();
    let row = &ai_sent::list(&conn, false, 1, 0).unwrap()[0];
    assert_eq!((row.status.as_str(), row.cost), ("response_discarded", Some(0.003)));
}

#[test]
fn each_retry_gets_its_own_row() {
    let db = db();
    let busy = Script::Reply {
        status: 429,
        chunks: vec![br#"{"error":{"code":429,"message":"synthetic upstream text 5ynth"}}"#.to_vec()],
        retry_after: Some(1),
    };
    let fake = Fake::new([busy, answered(0.002)]);
    let mut waits = vec![];
    let outcome = send_with_retries(
        &db,
        &fake,
        &prices(),
        &call(),
        Ok(&body()),
        &|| true,
        &mut |d| {
            waits.push(d);
            true
        },
        &mut |_| {},
    );
    assert_eq!(outcome.status(), Some(Stage::ResponseReceived));
    assert_eq!(waits, [Duration::from_secs(1)], "Retry-After is honored");
    let all = rows(&db);
    let seen: Vec<_> = all.iter().map(|r| (r.status.as_str(), r.code.as_deref(), r.cost, r.retry)).collect();
    assert_eq!(
        seen,
        [
            ("response_received", Some("busy"), Some(0.0), false),
            ("response_received", None, Some(0.002), true)
        ]
    );
    // The upstream error body is read for its code and dropped.
    let values = crate::vault::db::every_value(&db.lock().unwrap());
    for (table, value) in values {
        assert!(!value.windows(10).any(|w| w == b"synthetic "), "{table} holds the upstream text");
    }
}

#[test]
fn retries_stop_after_two() {
    let db = db();
    let busy = || Script::Reply { status: 503, chunks: vec![], retry_after: None };
    let fake = Fake::new([busy(), busy(), busy(), answered(0.001)]);
    let mut waits = vec![];
    let outcome = send_with_retries(
        &db,
        &fake,
        &prices(),
        &call(),
        Ok(&body()),
        &|| true,
        &mut |d| {
            waits.push(d.as_secs());
            true
        },
        &mut |_| {},
    );
    assert_eq!(outcome.status(), Some(Stage::ResponseReceived));
    let Attempt::Attempted { streamed, .. } = outcome else { panic!() };
    assert_eq!(streamed.failure, Some(Failure::Unavailable));
    assert_eq!(waits, [1, 2], "exponential backoff");
    assert_eq!(fake.sent().len(), 3);
    assert_eq!(rows(&db).len(), 3);
}

#[test]
fn swift_refusing_before_a_connection_says_nothing_was_sent() {
    let db = db();
    let fake = Fake::new([Script::Fail(Failure::NoKey)]);
    let outcome = go(&db, &fake, true);
    assert_eq!(outcome.status(), Some(Stage::FailedBeforeSend));
    assert_eq!(outcome.copy(), NOTHING_SENT);
    let spend = ai_sent::spend(&db.lock().unwrap(), "2026-12").unwrap();
    assert_eq!(spend.total(), 0.0, "the reserve is released");
}

#[test]
fn an_unpriced_model_or_a_large_body_is_held() {
    let db = db();
    let fake = Fake::new([]);
    let mut unpriced = call();
    unpriced.ask.models = vec!["test/unknown".into()];
    let outcome = send(&db, &fake, &prices(), &unpriced, Ok(&body()), false, &|| true, &mut |_| {});
    assert!(matches!(outcome, Attempt::Held(Held::Unpriced)));
    assert!(fake.sent().is_empty() && rows(&db).is_empty());
}

#[test]
fn rows_count_withheld_cells_and_the_tools_called() {
    let body = json!({ "a": [{ "lt": 11 }, { "value": 4 }], "b": { "c": { "lt": 11 } }, "lt": 3 });
    assert_eq!(suppressed(&body), 2);
    let chunks = vec![
        json!({ "choices": [{ "delta": { "tool_calls": [{ "function": { "name": "book_overview" } }] } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "function": { "name": "Not A Tool; drop" } }] } }] }),
        json!({ "choices": [{ "message": { "tool_calls": [{ "function": { "name": "turning_65" } }] } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "function": { "name": "book_overview" } }] } }] }),
    ];
    assert_eq!(tools_called(&chunks), ["book_overview", "turning_65"]);
}

#[test]
fn rows_from_another_device_are_marked_and_old_rows_expire() {
    let db = db();
    let fake = Fake::new([answered(0.001)]);
    go(&db, &fake, true);
    let conn = db.lock().unwrap();
    ai_sent::hand_to_other_device(&conn, "00000000000000ff");
    assert!(ai_sent::list(&conn, false, 10, 0).unwrap()[0].other_device);
    let id = ai_sent::list(&conn, false, 10, 0).unwrap()[0].id;
    // 13 months by default.
    let now = 1_797_000_000;
    ai_sent::set_at(&conn, id, now - 12 * 31 * 86_400);
    assert_eq!(purge(&conn, now).unwrap(), 0);
    ai_sent::set_at(&conn, id, now - 14 * 31 * 86_400);
    assert_eq!(purge(&conn, now).unwrap(), 1);
    assert_eq!(months(&conn).unwrap(), 13);
    settings::set(&conn, MONTHS, "25").unwrap();
    assert_eq!(months(&conn).unwrap(), 13);
    settings::set(&conn, MONTHS, "1").unwrap();
    assert_eq!(months(&conn).unwrap(), 1);
    let setting = crate::sync::classes::table("setting").unwrap();
    assert!(!setting.syncs_key(MONTHS), "retention stays on this device");
}

#[test]
fn an_answer_sums_its_requests() {
    let db = db();
    let fake = Fake::new([
        Script::Reply { status: 429, chunks: vec![], retry_after: Some(0) },
        answered(0.002),
        answered(0.003),
    ]);
    send_with_retries(&db, &fake, &prices(), &call(), Ok(&body()), &|| true, &mut |_| true, &mut |_| {});
    go(&db, &fake, true);
    let answer = answer(&db.lock().unwrap(), "turn-1").unwrap();
    assert_eq!(answer.requests.len(), 3);
    assert!((answer.cost - 0.005).abs() < 1e-12);
    assert_eq!(answer.bytes as usize, 3 * body().bytes().len());
    assert_eq!(answer.requests[0].delivery, CANT_TELL);
}

#[test]
fn a_reply_without_a_cost_keeps_its_reserve() {
    let db = db();
    let fake = Fake::new([Script::events(&[r#"{"id":"gen-5ynth","choices":[{"delta":{"content":"Hi"}}]}"#])]);
    let outcome = go(&db, &fake, true);
    assert_eq!(outcome.status(), Some(Stage::ResponseReceived));
    assert_eq!(ai_sent::spend(&db.lock().unwrap(), "2026-12").unwrap().held, 0.02);
}
