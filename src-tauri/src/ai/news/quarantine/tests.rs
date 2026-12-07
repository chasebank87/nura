//! The news quarantine on synthetic news items and a fake transport with canned replies, malformed and
//! hostile ones included. No request leaves the machine.

use std::sync::Mutex;

use chrono::NaiveDate;
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{
    ai::{
        structured::testing::{chats, input, lists, reply, reply_text, with},
        transport::fake::Fake,
    },
    records::{
        ai_sent,
        market::{self, Tags},
        settings,
    },
    vault::db::memory,
};

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
}

/// `n` synthetic newsroom items, newest first, all from the past week.
fn items(n: usize) -> Vec<market::NewsItem> {
    (0..n)
        .map(|i| market::NewsItem {
            source: "cms_newsroom".into(),
            kind: "press_release".into(),
            url: format!("https://www.cms.gov/newsroom/press-releases/example-{i:02}"),
            title: format!("CMS example release {i}"),
            published: today() - chrono::Days::new((i % 7) as u64),
            summary: "An invented summary about Medicare Advantage in Ohio.".into(),
            effective: None,
            comments_close: None,
            tags: Tags::default(),
        })
        .collect()
}

fn cache_with(news: &[market::NewsItem]) -> Cache {
    let cache = Cache::memory().unwrap();
    cache.put_news(news, today()).unwrap();
    cache
}

fn vault() -> Mutex<Connection> {
    let db = memory();
    settings::set(&db, crate::ai::ENABLED, "1").unwrap();
    Mutex::new(db)
}

/// A reply with one valid entry per item.
fn entries(n: usize) -> Value {
    let one = json!({
        "topics": ["ma_penetration"], "states": ["OH"], "counties": ["39061"], "carriers": ["Humana"],
        "summary": "CMS published new Medicare Advantage figures for Ohio.",
    });
    json!({ "items": vec![one; n] })
}

#[test]
fn twenty_five_new_items_go_out_as_three_calls() {
    let news = items(25);
    let cache = cache_with(&news);
    let db = vault();
    let fake =
        Fake::new(lists().into_iter().chain([reply(&entries(10)), reply(&entries(10)), reply(&entries(5))]));
    let ran = with(&db, &fake, today(), |env| run(env, &cache)).unwrap();
    assert_eq!(ran, Ran { calls: 3, summarized: 25, dropped: 0 });
    let sent = chats(&fake);
    assert_eq!(
        sent.iter().map(|b| input(b)["items"].as_array().unwrap().len()).collect::<Vec<_>>(),
        [10, 10, 5]
    );
    for body in &sent {
        assert!(body.get("tools").is_none(), "no tools: {body}");
        assert_eq!(body["stream"], json!(false));
        assert_eq!(body["response_format"]["json_schema"]["strict"], json!(true));
        assert_eq!(body["messages"][0]["content"], json!(SUMMARIZER));
    }
    let sessions: std::collections::BTreeSet<_> = sent.iter().map(|b| b["session_id"].to_string()).collect();
    assert_eq!(sessions.len(), 3, "each call has its own session");
    // Each call wrote its row and counts toward this month's spend.
    let db = db.lock().unwrap();
    let rows = ai_sent::list(&db, false, 10, 0).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.status == "response_received" && r.cost == Some(0.0004)), "{rows:?}");
    assert_eq!(ai_sent::spend(&db, "2026-12").unwrap().requests, 3);
    // Every item now has the quarantine's summary, and nothing is sent again.
    let first = cache.summary(&news[0].url).unwrap().unwrap();
    assert_eq!(first.summary, "CMS published new Medicare Advantage figures for Ohio.");
    assert_eq!(
        (first.states, first.counties, first.topics),
        (vec!["OH".into()], vec!["39061".into()], vec!["ma_penetration".into()])
    );
    assert!(cache.unsummarized(today() - chrono::Days::new(DAYS)).unwrap().is_empty());
}

#[test]
fn a_summary_of_301_characters_or_an_extra_property_fails_and_the_batch_is_dropped() {
    let long = entries(1);
    let mut too_long = long.clone();
    too_long["items"][0]["summary"] = json!("a".repeat(301));
    let mut exactly = long.clone();
    exactly["items"][0]["summary"] = json!("a".repeat(300));
    let mut extra = long.clone();
    extra["items"][0]["body"] = json!("More text.");
    let mut extra_top = long.clone();
    extra_top["note"] = json!("More text.");
    let mut no_state = long.clone();
    no_state["items"][0]["states"] = json!(["ZZ"]);
    let mut no_county = long.clone();
    no_county["items"][0]["counties"] = json!(["99999"]);
    let mut topic = long.clone();
    topic["items"][0]["topics"] = json!(["find_people"]);
    assert!(check(&long, 1).is_some());
    assert!(check(&exactly, 1).is_some());
    for bad in [&too_long, &extra, &extra_top, &no_state, &no_county, &topic] {
        assert_eq!(check(bad, 1), None, "{bad}");
    }
    assert_eq!(check(&entries(2), 1), None, "one entry per item");
    assert_eq!(check(&entries(1), 2), None, "one entry per item");

    for bad in [too_long, extra] {
        let news = items(3);
        let cache = cache_with(&news);
        let db = vault();
        let fake = Fake::new(lists().into_iter().chain([reply(&{
            let mut all = entries(3);
            all["items"][1] = bad["items"][0].clone();
            all
        })]));
        let ran = with(&db, &fake, today(), |env| run(env, &cache)).unwrap();
        assert_eq!(ran, Ran { calls: 1, summarized: 0, dropped: 3 });
        // The whole batch shows with the publisher's summary, and isn't sent again.
        assert!(news.iter().all(|i| cache.summary(&i.url).unwrap().is_none()));
        let again = Fake::new(lists());
        with(&db, &again, today(), |env| run(env, &cache)).unwrap();
        assert!(chats(&again).is_empty());
    }
    // A reply that isn't JSON at all is dropped the same way.
    let cache = cache_with(&items(2));
    let fake = Fake::new(lists().into_iter().chain([reply_text("Sure! Here are the summaries.")]));
    let ran = with(&vault(), &fake, today(), |env| run(env, &cache)).unwrap();
    assert_eq!(ran, Ran { calls: 1, summarized: 0, dropped: 2 });
}

#[test]
fn a_quarantine_body_holds_no_handle_cell_or_book_figure() {
    // A vault with a person in it, and a Federal Register item that names a county.
    let db = vault();
    {
        let mut db = db.lock().unwrap();
        let batch = crate::records::Batch::begin(&mut db, "Add").unwrap();
        batch
            .create(
                "customer",
                crate::row! { "name" => "Synthetic Person", "county_fips" => "39061", "status" => "client" },
            )
            .unwrap();
        batch.commit(None).unwrap();
    }
    let mut news = items(2);
    news[1].source = "federal_register".into();
    news[1].kind = "RULE".into();
    news[1].summary = "Changes to Medicare Advantage in Hamilton County, Ohio, effective 2027.".into();
    let cache = cache_with(&news);
    let fake = Fake::new(lists().into_iter().chain([reply(&entries(2))]));
    with(&db, &fake, today(), |env| run(env, &cache)).unwrap();
    let body = &chats(&fake)[0];
    let sent = input(body);
    // Only titles and summaries, each as untrusted public text. No number, so no cell or book figure.
    for item in sent["items"].as_array().unwrap() {
        let keys: Vec<&String> = item.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["summary", "title"]);
        for text in ["title", "summary"] {
            assert_eq!(item[text].as_object().unwrap().len(), 2);
            assert_eq!(item[text]["untrusted"], json!(true));
            assert!(item[text]["text"].is_string());
        }
    }
    let text = body["messages"].to_string();
    assert!(!text.contains("\\\"lt\\\""), "no hidden cell: {text}");
    assert!(Regex::new(r"\b[a-z]{1,3}_[a-z2-7]{6}\b").unwrap().find(&text).is_none(), "no handle: {text}");
    assert!(!text.contains("Synthetic Person") && !text.contains("client"), "nothing from the book: {text}");
    assert_eq!(body["messages"].as_array().unwrap().len(), 2, "the prompt and the items only");
}

#[test]
fn with_the_assistant_off_or_for_old_and_kff_items_nothing_is_sent() {
    let mut news = items(3);
    news[1].published = today() - chrono::Days::new(DAYS + 1);
    news[2].source = "kff".into();
    let cache = cache_with(&news);
    let db = vault();
    settings::set(&db.lock().unwrap(), crate::ai::ENABLED, "0").unwrap();
    let fake = Fake::new(lists());
    assert_eq!(with(&db, &fake, today(), |env| run(env, &cache)).unwrap(), Ran::default());
    assert!(fake.sent().is_empty(), "nothing at all is asked with the assistant off");
    settings::set(&db.lock().unwrap(), crate::ai::ENABLED, "1").unwrap();
    let fake = Fake::new(lists().into_iter().chain([reply(&entries(1))]));
    assert_eq!(with(&db, &fake, today(), |env| run(env, &cache)).unwrap().summarized, 1);
    assert_eq!(input(&chats(&fake)[0])["items"].as_array().unwrap().len(), 1, "only the new government item");
    assert!(cache.summary(&news[1].url).unwrap().is_none() && cache.summary(&news[2].url).unwrap().is_none());
}

#[test]
fn a_call_that_fails_keeps_its_items_for_the_next_run() {
    let news = items(12);
    let cache = cache_with(&news);
    let db = vault();
    // The first batch works, then the network goes.
    let fake = Fake::new(lists().into_iter().chain([reply(&entries(10))]));
    let ran = with(&db, &fake, today(), |env| run(env, &cache)).unwrap();
    assert_eq!(ran, Ran { calls: 1, summarized: 10, dropped: 0 });
    assert_eq!(cache.unsummarized(today() - chrono::Days::new(DAYS)).unwrap().len(), 2);
    // At the cap nothing is sent.
    ai_sent::add_spend(&db.lock().unwrap(), "2026-12", 5.0);
    let fake = Fake::new(lists());
    assert_eq!(with(&db, &fake, today(), |env| run(env, &cache)).unwrap().calls, 0);
    assert!(chats(&fake).is_empty());
}

#[test]
fn a_batch_the_tripwire_stops_is_dropped_and_later_batches_still_go() {
    // A public item that happens to carry a name from the vault. The tripwire stops its batch every time.
    let db = vault();
    {
        let mut db = db.lock().unwrap();
        let batch = crate::records::Batch::begin(&mut db, "Add").unwrap();
        batch.create("customer", crate::row! { "name" => "Marigold Quentin", "status" => "client" }).unwrap();
        batch.commit(None).unwrap();
    }
    let mut news = items(12);
    news[0].title = "Marigold Quentin named to a CMS advisory panel".into();
    let cache = cache_with(&news);
    let fake = Fake::new(lists().into_iter().chain([reply(&entries(2))]));
    let ran = with(&db, &fake, today(), |env| run(env, &cache)).unwrap();
    assert_eq!(ran, Ran { calls: 1, summarized: 2, dropped: 10 });
    assert_eq!(chats(&fake).len(), 1, "only the second batch left the device");
    assert!(!chats(&fake)[0].to_string().contains("Marigold"));
    // The blocked batch shows the publisher's summary and isn't tried again.
    assert!(cache.summary(&news[0].url).unwrap().is_none());
    assert!(cache.unsummarized(today() - chrono::Days::new(DAYS)).unwrap().is_empty());
    let blocked = ai_sent::list(&db.lock().unwrap(), false, 10, 0).unwrap();
    assert_eq!(blocked.iter().filter(|r| r.status == "blocked").count(), 1, "{blocked:?}");
}
