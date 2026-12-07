//! The narrated digest on synthetic findings, a fixed clock and a fake transport with canned replies,
//! malformed and hostile ones included. No request leaves the machine.

use std::sync::Mutex;

use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{
    ai::{
        outbound::{Detector, NARRATOR as PROMPT},
        structured::testing::{self, chats, lists, reply, reply_text, with},
        transport::fake::Fake,
    },
    records::{Batch, ai_sent, assistant, settings},
    vault::db::memory,
};

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

const TODAY: &str = "2026-12-09";

fn finding(detector: Detector, actions: &[Action], released: Value) -> Finding {
    Finding {
        id: crate::ai::outbound::detector_id(detector),
        detector,
        score: super::super::score(detector),
        text: format!("Template text for {detector:?}."),
        figures: Default::default(),
        chart: None,
        set: Some(super::super::Members { kind: super::super::Kind::Customer, ids: vec!["c0001".into()] }),
        actions: actions.to_vec(),
        button: "See the 1 person".into(),
        link: None,
        released: vec![released],
        compare: None,
        news: vec![],
    }
}

/// This week's findings: renewal exposure with a hidden count, lapses with a breakdown, and a Federal
/// Register item.
fn findings() -> Vec<Finding> {
    let mut renewal = finding(
        Detector::RenewalExposure,
        &[Action::OpenSet, Action::ComparePlans, Action::CreateTasks],
        json!({ "measure": "renewal_exposure", "status": "ok", "data": { "cells": [], "total": { "lt": 11 }, "unknown": null } }),
    );
    renewal.compare = Some(super::super::Compare { county: "39061".into(), year: 2027 });
    let turning = finding(
        Detector::TurningSixtyFive,
        &[Action::OpenSet, Action::CreateTasks],
        json!({ "measure": "turning_65", "status": "ok", "data": {
            "cells": [{ "at": [{ "county": "39061" }], "value": 14 }, { "at": [{ "county": "39165" }], "value": { "lt": 11 } }],
            "total": 19, "unknown": 0 } }),
    );
    let mut rules = finding(
        Detector::FederalRules,
        &[Action::OpenSource],
        json!({ "measure": "federal_rules", "status": "ok", "data": { "items": 1 } }),
    );
    rules.set = None;
    rules.news = vec![super::super::NewsRef {
        source: "federal_register".into(),
        published: "2026-12-04".into(),
        states: vec!["OH".into()],
        counties: vec![],
    }];
    vec![renewal, turning, rules]
}

/// A vault with the assistant on, this device the narrator, and this week's digest stored.
fn vault(narrator_here: bool) -> Mutex<Connection> {
    vault_with(narrator_here, &findings())
}

fn vault_with(narrator_here: bool, findings: &[Finding]) -> Mutex<Connection> {
    let mut db = memory();
    settings::set(&db, crate::ai::ENABLED, "1").unwrap();
    let me = ai_sent::device(&db).unwrap();
    let narrator = if narrator_here { me } else { "00000000000000ab".to_owned() };
    settings::set(&db, NARRATOR, &narrator).unwrap();
    let week = week_of(agg::week_cut(day(TODAY)));
    let batch = Batch::begin(&mut db, "Nura's week").unwrap();
    assistant::add_digest(&batch, &week, &serde_json::to_value(findings).unwrap()).unwrap();
    batch.commit(None).unwrap();
    Mutex::new(db)
}

fn item(id: &str, rank: u32, action: &str) -> Value {
    json!({ "finding_id": id, "rank": rank, "headline": "Plans in your counties change next year", "why": "Some clients' plans leave or change.", "action": action })
}

fn stored(db: &Mutex<Connection>) -> assistant::Week {
    let db = db.lock().unwrap();
    assistant::digest(&db, &week_of(agg::week_cut(day(TODAY)))).unwrap().unwrap()
}

#[test]
fn the_input_is_released_cells_by_finding_id_with_no_template_or_news_text() {
    let sent = serde_json::to_value(input(&findings())).unwrap();
    assert_eq!(
        sent,
        json!([
            { "finding_id": "renewal_exposure", "cells": [{ "measure": "renewal_exposure", "total": { "lt": 11 } }] },
            { "finding_id": "turning_sixty_five", "cells": [{ "measure": "turning_65", "total": 19, "unknown": 0,
                "groups": [{ "at": [{ "county": "39061" }], "value": 14 }, { "at": [{ "county": "39165" }], "value": { "lt": 11 } }] }] },
            { "finding_id": "federal_rules", "items": [
                { "source": "federal_register", "published": "2026-12-04", "tags": { "states": ["OH"], "counties": [] } }
            ] },
        ])
    );
    assert!(!sent.to_string().contains("Template text"));
}

#[test]
fn the_narrator_sends_one_call_and_attaches_the_narration_to_the_week() {
    let db = vault(true);
    let answer = json!({ "items": [item("turning_sixty_five", 2, "open_set"), item("renewal_exposure", 1, "compare_plans")] });
    let fake = Fake::new(lists().into_iter().chain([reply(&answer)]));
    assert!(with(&db, &fake, day(TODAY), |env| narrate(env, None)).unwrap());
    let sent = chats(&fake);
    assert_eq!(sent.len(), 1);
    let body = &sent[0];
    assert!(body.get("tools").is_none());
    assert_eq!(body["stream"], json!(false));
    assert_eq!(body["messages"][0]["content"], json!(PROMPT));
    assert_eq!(testing::input(body)["findings"], serde_json::to_value(input(&findings())).unwrap());
    let schema = &body["response_format"]["json_schema"];
    assert_eq!(schema["strict"], json!(true));
    assert_eq!(
        schema["schema"]["properties"]["items"]["items"]["properties"]["finding_id"]["enum"],
        json!(["renewal_exposure", "turning_sixty_five", "federal_rules"])
    );
    let text = body.to_string();
    assert!(!text.contains("Template text") && !text.contains("c0001"), "{text}");

    let week = stored(&db);
    let me = ai_sent::device(&db.lock().unwrap()).unwrap();
    assert_eq!(week.narrated_by.as_deref(), Some(me.as_str()));
    let items: Vec<Narrated> = serde_json::from_value(week.narration.unwrap()["items"].clone()).unwrap();
    assert_eq!(
        items.iter().map(|n| (n.finding_id.as_str(), n.rank)).collect::<Vec<_>>(),
        [("renewal_exposure", 1), ("turning_sixty_five", 2)]
    );
    {
        let db = db.lock().unwrap();
        assert_eq!(ai_sent::list(&db, false, 10, 0).unwrap().len(), 1, "one ai_egress row");
        assert_eq!(ai_sent::spend(&db, "2026-12").unwrap().requests, 1, "it counts toward ai_usage");
    }
    // A narrated week isn't sent again.
    let again = Fake::new(lists());
    assert!(!with(&db, &again, day(TODAY), |env| narrate(env, None)).unwrap());
    assert!(chats(&again).is_empty());
}

#[test]
fn a_narration_item_with_an_unknown_finding_id_or_a_disallowed_action_is_dropped() {
    let reply = json!({ "items": [
        item("renewal_exposure", 3, "create_tasks"),
        item("lapses", 1, "open_set"),
        item("turning_sixty_five", 2, "compare_plans"),
        item("federal_rules", 1, "delete_everything"),
        item("federal_rules", 2, "open_source"),
        item("renewal_exposure", 1, "open_set"),
    ] });
    let kept = check(&reply, &findings(), day(TODAY)).unwrap();
    // Lapses isn't in this run, turning 65 can't compare plans, the made-up action isn't one, and the second
    // renewal item repeats a finding.
    assert_eq!(
        kept.iter().map(|n| (n.finding_id.as_str(), n.rank, n.action)).collect::<Vec<_>>(),
        [("federal_rules", 1, Action::OpenSource), ("renewal_exposure", 2, Action::CreateTasks)]
    );
    // An extra property or a headline over 90 characters drops the item; a reply of another shape drops
    // the narration.
    let mut extra = item("renewal_exposure", 1, "open_set");
    extra["text"] = json!("More");
    let mut long = item("renewal_exposure", 1, "open_set");
    long["headline"] = json!("a".repeat(91));
    assert_eq!(check(&json!({ "items": [extra, long] }), &findings(), day(TODAY)), Some(vec![]));
    assert_eq!(check(&json!({ "items": [], "note": "x" }), &findings(), day(TODAY)), None);
    assert_eq!(check(&json!(["renewal_exposure"]), &findings(), day(TODAY)), None);
}

#[test]
fn on_february_1_create_tasks_on_detector_2_is_removed() {
    let reply = json!({ "items": [item("renewal_exposure", 1, "create_tasks"), item("turning_sixty_five", 2, "create_tasks")] });
    let kept = check(&reply, &findings(), day("2027-02-01")).unwrap();
    assert_eq!(kept[0].action, Action::None, "outreach is removed from detector 2 in the MA OEP");
    assert_eq!(kept[1].action, Action::CreateTasks, "detector 3 keeps it");
    let kept = check(&reply, &findings(), day("2027-04-01")).unwrap();
    assert_eq!(kept[0].action, Action::CreateTasks);
    // A removed action shows no button.
    let narration = json!({ "items": check(&reply, &findings(), day("2027-02-01")).unwrap() });
    let shown = shown(&narration, &findings()).unwrap();
    assert_eq!(shown[0].button, None);
    assert_eq!(shown[1].button.as_deref(), Some("Plan follow-ups"));
}

#[test]
fn buttons_come_from_local_templates_and_bare_numbers_are_labelled() {
    let mut steer = item("renewal_exposure", 1, "compare_plans");
    steer["headline"] = json!("12 clients lose their plan");
    let narration = json!({ "items": check(&json!({ "items": [steer, item("turning_sixty_five", 2, "open_set")] }), &findings(), day(TODAY)).unwrap() });
    let shown = shown(&narration, &findings()).unwrap();
    assert_eq!(shown[0].button.as_deref(), Some("Compare plans in Hamilton County, OH"));
    assert_eq!(shown[0].link.as_deref(), Some("/plans/compare?county=39061&year=2027"));
    assert_eq!(
        shown[0].headline,
        vec![
            Inline::Unchecked { text: "12".into(), label: figures::UNCHECKED, bold: false },
            Inline::Text { text: " clients lose their plan".into(), bold: false },
        ]
    );
    assert_eq!(shown[1].button.as_deref(), Some("See the 1 person"));
}

#[test]
fn a_device_that_isnt_the_narrator_sends_nothing_and_shows_the_synced_narration() {
    let db = vault(false);
    let fake = Fake::new(lists());
    assert!(!with(&db, &fake, day(TODAY), |env| narrate(env, None)).unwrap());
    assert!(fake.sent().is_empty(), "no request at all");
    // The narrator's narration arrives through sync.
    let narration = json!({ "items": [{ "finding_id": "renewal_exposure", "rank": 1, "headline": "Plans change next year", "why": "Some plans leave.", "action": "open_set" }] });
    {
        let mut db = db.lock().unwrap();
        let week = week_of(agg::week_cut(day(TODAY)));
        let batch = Batch::begin(&mut db, "Sync").unwrap();
        assistant::set_narration(&batch, &week, &narration, "00000000000000ab").unwrap();
        batch.commit(None).unwrap();
        let page = super::super::get(&mut db, None, day(TODAY)).unwrap();
        let shown = page.current.unwrap().narration.unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].finding_id, "renewal_exposure");
        assert_eq!(
            shown[0].headline,
            vec![Inline::Text { text: "Plans change next year".into(), bold: false }]
        );
    }
    // With the assistant off, the narrator sends nothing either.
    let db = vault(true);
    settings::set(&db.lock().unwrap(), crate::ai::ENABLED, "0").unwrap();
    let fake = Fake::new(lists());
    assert!(!with(&db, &fake, day(TODAY), |env| narrate(env, None)).unwrap());
    assert!(fake.sent().is_empty());
}

#[test]
fn a_malformed_reply_stores_no_items_and_a_failed_call_tries_again() {
    let db = vault(true);
    // Offline: nothing is stored, so the next load tries again.
    let fake = Fake::new(lists());
    assert!(!with(&db, &fake, day(TODAY), |env| narrate(env, None)).unwrap());
    assert_eq!(stored(&db).narration, None);
    let fake = Fake::new(lists().into_iter().chain([reply_text("Here is your digest!")]));
    assert!(with(&db, &fake, day(TODAY), |env| narrate(env, None)).unwrap());
    assert_eq!(stored(&db).narration, Some(json!({ "items": [] })));
    // The page then shows the template text.
    let page = super::super::get(&mut db.lock().unwrap(), None, day(TODAY)).unwrap();
    assert_eq!(page.current.unwrap().narration, Some(vec![]));
}

#[test]
fn a_narration_the_tripwire_stops_stores_no_items_and_isnt_tried_again() {
    // A carrier group whose name is also a person in the vault, stored in this week's digest.
    let mut all = findings();
    all[1].released = vec![json!({ "measure": "turning_65", "status": "ok", "data": {
        "cells": [{ "at": [{ "carrier": { "cms": { "text": "Marigold Quentin" } } }], "value": 14 }],
        "total": 19, "unknown": 0 } })];
    let db = vault_with(true, &all);
    {
        let mut db = db.lock().unwrap();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        batch.create("customer", crate::row! { "name" => "Marigold Quentin", "status" => "client" }).unwrap();
        batch.commit(None).unwrap();
    }
    let fake = Fake::new(lists());
    assert!(with(&db, &fake, day(TODAY), |env| narrate(env, None)).unwrap());
    assert!(chats(&fake).is_empty(), "nothing left the device");
    assert_eq!(stored(&db).narration, Some(json!({ "items": [] })));
    let again = Fake::new(lists());
    assert!(!with(&db, &again, day(TODAY), |env| narrate(env, None)).unwrap());
    assert!(again.sent().is_empty());
}

#[test]
fn one_narration_runs_at_a_time() {
    let first = Narrating::take().expect("free at first");
    assert!(Narrating::take().is_none(), "a second window waits");
    drop(first);
    assert!(Narrating::take().is_some(), "free again once the first is done");
}
