use std::sync::{Arc, Barrier, Mutex};

use super::*;
use crate::{
    ai::{
        sent::{
            self, Attempt, Held, Stage as Delivery,
            tests::{answered, body, call, day, go, prices, rows},
        },
        transport::{
            Failure,
            fake::{Fake, Script},
        },
    },
    records::ai_sent,
    vault::{crypto::Key, db},
};

#[test]
fn the_cap_is_five_dollars_until_set_from_one_to_a_hundred() {
    let conn = db::memory();
    assert_eq!(cap(&conn).unwrap(), 5.0);
    assert_eq!(set_cap(&conn, 12.345).unwrap(), 12.35);
    for bad in [0.99, 100.01, f64::NAN, f64::INFINITY, -5.0] {
        assert!(set_cap(&conn, bad).is_err(), "{bad}");
    }
    assert_eq!(cap(&conn).unwrap(), 12.35);
    assert_eq!(set_cap(&conn, 1.0).unwrap(), 1.0);
    assert_eq!(set_cap(&conn, 100.0).unwrap(), 100.0);
    settings::set(&conn, CAP, "250").unwrap();
    assert_eq!(cap(&conn).unwrap(), 5.0, "a stored value out of range is the default");
    let setting = crate::sync::classes::table("setting").unwrap();
    assert!(!setting.syncs_key(CAP), "each device has its own cap");
}

#[test]
fn the_cap_resets_on_the_first_of_next_month() {
    let on = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    assert_eq!(resets_on(on(2026, 12, 20)), on(2027, 1, 1));
    assert_eq!(resets_on(on(2027, 1, 31)), on(2027, 2, 1));
    assert_eq!(resets_on(on(2028, 2, 29)), on(2028, 3, 1));
    assert_eq!(month_of(on(2026, 12, 20)), "2026-12");
    let status = status(&db::memory(), on(2026, 12, 20)).unwrap();
    assert_eq!((status.resets_on.as_str(), status.cap, status.reached), ("2027-01-01", 5.0, false));
}

#[test]
fn the_reserve_is_input_plus_max_output_plus_search_fees_at_the_dearest_model() {
    let prices = prices();
    let ask = |models: &[&str], searches| Ask {
        models: models.iter().map(|m| (*m).to_owned()).collect(),
        max_tokens: 1500,
        web_searches: searches,
    };
    let near = |a: Option<f64>, b: f64| (a.unwrap() - b).abs() < 1e-12;
    assert!(near(reserve(1000, &ask(&["test/cheap"], 0), &prices), 0.03));
    // 1,000 × $0.000001 + 1,500 × $0.00005.
    assert!(near(reserve(1000, &ask(&["test/cheap", "test/dear"], 0), &prices), 0.001 + 0.075));
    assert!(near(reserve(1000, &ask(&["test/cheap"], 2), &prices), 0.03 + 0.04));
    assert_eq!(reserve(1000, &ask(&["test/cheap", "test/missing"], 0), &prices), None);
    assert_eq!(reserve(1000, &ask(&[], 0), &prices), None);
    let unbounded = Ask { max_tokens: 0, ..ask(&["test/cheap"], 0) };
    assert_eq!(reserve(1000, &unbounded, &prices), None, "a call with no output limit has no worst case");
    assert_eq!(tokens(3000), 1000);
    assert_eq!(tokens(3001), 1001);
}

#[test]
fn a_call_that_would_pass_the_cap_is_refused() {
    let conn = sent::tests::db();
    ai_sent::add_spend(&conn.lock().unwrap(), "2026-12", 4.99);
    let fake = Fake::new([answered(0.01)]);
    let outcome = go(&conn, &fake, true);
    assert!(matches!(outcome, Attempt::Held(Held::OverBudget)), "{outcome:?}");
    assert!(fake.sent().is_empty() && rows(&conn).is_empty());
    let status = status(&conn.lock().unwrap(), day()).unwrap();
    assert!(!status.reached, "a smaller call could still fit");
    // At $4.98 the $0.02 reserve lands on the cap, which is allowed.
    let conn = sent::tests::db();
    ai_sent::add_spend(&conn.lock().unwrap(), "2026-12", 4.98);
    let outcome = go(&conn, &fake, true);
    assert_eq!(outcome.status(), Some(Delivery::ResponseReceived));
}

#[test]
fn two_concurrent_calls_cant_both_reserve_past_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let key = Key::random();
    let first = db::create(&path, &key).unwrap();
    ai_sent::add_spend(&first, "2026-12", 4.97);
    let second = db::open(&path, &key).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = [first, second]
        .into_iter()
        .map(|conn| {
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let conn = Mutex::new(conn);
                let fake = Fake::new([answered(0.02)]);
                barrier.wait();
                let outcome = go(&conn, &fake, true);
                (outcome.status(), fake.sent().len())
            })
        })
        .collect();
    let mut results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    results.sort_by_key(|(status, _)| status.is_some());
    assert_eq!(results, [(None, 0), (Some(Delivery::ResponseReceived), 1)]);
}

#[test]
fn an_unknown_delivery_keeps_its_reserve_in_the_month() {
    let conn = sent::tests::db();
    ai_sent::add_spend(&conn.lock().unwrap(), "2026-12", 4.95);
    let fake = Fake::new([Script::Fail(Failure::Timeout), answered(0.01), answered(0.01)]);
    assert_eq!(go(&conn, &fake, true).status(), Some(Delivery::DeliveryUnknown));
    let status = status_of(&conn);
    assert_eq!((ai_sent::micros(status.spent), ai_sent::micros(status.held)), (4_950_000, 20_000));
    // $4.95 + $0.02 held + a $0.02 reserve fits. The reply settles at $0.01, and the timeout keeps its $0.02.
    assert_eq!(go(&conn, &fake, true).status(), Some(Delivery::ResponseReceived));
    let status = status_of(&conn);
    assert_eq!((ai_sent::micros(status.spent), ai_sent::micros(status.held)), (4_960_000, 20_000));
    // $4.98 with $0.01 more is $4.99, and a $0.02 reserve would pass the cap.
    ai_sent::add_spend(&conn.lock().unwrap(), "2026-12", 0.01);
    assert!(matches!(go(&conn, &fake, true), Attempt::Held(Held::OverBudget)));
    assert_eq!(fake.sent().len(), 2);
}

fn status_of(conn: &Mutex<rusqlite::Connection>) -> Spending {
    status(&conn.lock().unwrap(), day()).unwrap()
}

#[test]
fn restored_rows_from_another_device_dont_count_here() {
    let conn = sent::tests::db();
    ai_sent::add_spend(&conn.lock().unwrap(), "2026-12", 4.5);
    let fake = Fake::new([Script::Fail(Failure::Timeout)]);
    go(&conn, &fake, true);
    assert_eq!(ai_sent::micros(status_of(&conn).spent + status_of(&conn).held), 4_520_000);
    // The same rows, as a backup restored from another device brings them.
    ai_sent::hand_to_other_device(&conn.lock().unwrap(), "00000000000000aa");
    let status = status_of(&conn);
    assert_eq!((status.spent, status.held, status.requests), (0.0, 0.0, 0));
    let fake = Fake::new([answered(0.01)]);
    assert_eq!(go(&conn, &fake, true).status(), Some(Delivery::ResponseReceived));
    assert!(rows(&conn)[0].other_device);
}

#[test]
fn a_ninth_model_call_stops_the_turn_and_retries_dont_count() {
    let conn = sent::tests::db();
    let busy = || Script::Reply { status: 429, chunks: vec![], retry_after: Some(0) };
    let mut scripts = vec![];
    for at in 0..8 {
        if at == 2 || at == 5 {
            scripts.push(busy());
        }
        scripts.push(answered(0.001));
    }
    let fake = Fake::new(scripts);
    let mut steps = Steps::default();
    for _ in 0..8 {
        steps.call().unwrap();
        let outcome = sent::send_with_retries(
            &conn,
            &fake,
            &prices(),
            &call(),
            Ok(&body()),
            &|| true,
            &mut |_| true,
            &mut |_| {},
        );
        assert_eq!(outcome.status(), Some(Delivery::ResponseReceived));
    }
    assert_eq!(steps.calls(), 8);
    assert_eq!(rows(&conn).len(), 10, "8 calls and 2 retries, each with its row");
    assert_eq!(rows(&conn).iter().filter(|r| r.retry).count(), 2);
    assert_eq!(steps.call(), Err(Limit::Calls));
    assert_eq!(STOPPED, "I stopped after 8 steps. Here's what I found so far.");
    assert_eq!(fake.sent().len(), 10, "the ninth call sent nothing");
}

#[test]
fn tool_results_and_input_have_their_limits() {
    let mut steps = Steps::default();
    steps.tool_result(30 * 1024).unwrap();
    steps.tool_result(10 * 1024).unwrap();
    assert_eq!(steps.tool_result(1), Err(Limit::ToolResults));
    assert_eq!(check_input(24_000), Ok(()));
    assert_eq!(check_input(24_001), Err(Limit::InputTokens));
}

#[test]
fn a_body_over_the_input_limit_is_stopped_before_it_is_logged() {
    let conn = sent::tests::db();
    let fake = Fake::new([]);
    let big = crate::ai::outbound::chat_saying(&"x".repeat(80_000));
    let outcome = sent::send(&conn, &fake, &prices(), &call(), Ok(&big), false, &|| true, &mut |_| {});
    assert!(matches!(outcome, Attempt::Held(Held::Stopped { limit: Limit::InputTokens })), "{outcome:?}");
    assert!(fake.sent().is_empty() && rows(&conn).is_empty());
}

#[test]
fn structured_calls_are_batched_under_the_limits() {
    let items: Vec<u64> = vec![100; 25];
    let sizes: Vec<usize> = batches(&items, NEWS_BATCH, 500, |t| *t).iter().map(|b| b.len()).collect();
    assert_eq!(sizes, [10, 10, 5]);
    let items: Vec<u64> = vec![10_000, 10_000, 10_000, 30_000, 1];
    let sizes: Vec<usize> = batches(&items, NEWS_BATCH, 1_000, |t| *t).iter().map(|b| b.len()).collect();
    assert_eq!(sizes, [2, 1, 1, 1], "each call within 24,000 tokens; one too large alone goes alone");
    assert!(batches::<u64>(&[], NEWS_BATCH, 0, |t| *t).is_empty());
}
