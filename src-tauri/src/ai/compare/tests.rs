//! Plan comparison on invented CMS data and synthetic clients, with a fixed clock and the fake transport.
//! Every name, plan and number is made up. Today is Saturday 2026-12-05 unless a test says otherwise, so a
//! comparison is for 2027.

use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::json;

use super::*;
use crate::{
    ai::{
        agent::{
            self, ChipKind, End, Via,
            tests::{Play, Room, Scripted, play},
        },
        handles::Minter,
        tools::{self, RELEASE_CONFIG, TOOLS},
        transport::Route,
    },
    records::{self, Batch, cms::fixture, render_draft, render_show, render_token, settings},
    sync::fake_cloud::{FakeCloud, Replica, settle, shared_keys},
    vault::db::memory,
};

const HAMILTON: &str = "39061";
const BUTLER: &str = "39017";
/// A ZIP in Clermont, Hamilton and Warren counties.
const SHARED_ZIP: &str = "45140";

fn sat() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
}

/// An invented plan: id, name, carrier, kind, type, SNP type, premium, MOOP, stars and dental maximum.
struct Invented {
    id: &'static str,
    name: &'static str,
    carrier: &'static str,
    kind: &'static str,
    plan_type: &'static str,
    snp: Option<&'static str>,
    premium: i64,
    moop: Option<i64>,
    stars: i64,
    dental: Option<i64>,
}

const fn ma(
    id: &'static str,
    name: &'static str,
    carrier: &'static str,
    premium: i64,
    moop: i64,
) -> Invented {
    Invented {
        id,
        name,
        carrier,
        kind: "advantage",
        plan_type: "HMO",
        snp: None,
        premium,
        moop: Some(moop),
        stars: 40,
        dental: None,
    }
}

/// The plans sold in Hamilton County, OH in 2027. Valley Care's contract is low-performing; Bridge Duo is a
/// D-SNP with the lowest MOOP of all, so it would lead the list if special needs plans weren't left out.
fn plans() -> Vec<Invented> {
    vec![
        Invented {
            stars: 45,
            dental: Some(150_000),
            ..ma("H1001-001-000", "Sample Harbor Gold", "Harbor Health", 0, 340_000)
        },
        Invented {
            dental: Some(100_000),
            ..ma("H1001-002-000", "Sample Harbor Silver", "Harbor Health", 0, 520_000)
        },
        Invented {
            plan_type: "Local PPO",
            stars: 35,
            dental: Some(200_000),
            ..ma("H1002-001-000", "Sample Lake Choice", "Lake Mutual", 2500, 450_000)
        },
        Invented { stars: 30, ..ma("H1002-002-000", "Sample Lake Basic", "Lake Mutual", 0, 670_000) },
        Invented {
            dental: Some(50_000),
            ..ma("H1003-001-000", "Sample River Plus", "River Care", 1500, 390_000)
        },
        Invented {
            stars: 35,
            dental: Some(1),
            ..ma("H1003-002-000", "Sample River Value", "River Care", 0, 600_000)
        },
        Invented {
            plan_type: "Local PPO",
            stars: 50,
            dental: Some(250_000),
            ..ma("H1004-001-000", "Sample Summit Prime", "Summit Plans", 4200, 410_000)
        },
        Invented {
            dental: Some(75_000),
            ..ma("H1004-002-000", "Sample Summit Core", "Summit Plans", 900, 550_000)
        },
        Invented {
            stars: 25,
            dental: Some(120_000),
            ..ma("H1005-001-000", "Sample Valley Care", "Valley Health", 3000, 360_000)
        },
        Invented {
            snp: Some("D-SNP"),
            dental: Some(300_000),
            ..ma("H1006-001-000", "Sample Bridge Duo", "Bridge Health", 0, 0)
        },
        Invented {
            kind: "drug",
            plan_type: "Medicare Prescription Drug Plan",
            moop: None,
            ..ma("S2001-001-000", "Sample Drug Saver", "Saver Rx", 1200, 0)
        },
    ]
}

fn key(id: &str) -> [&str; 3] {
    [&id[..5], &id[6..9], &id[10..]]
}

/// The 2027 data, and the earlier Star Ratings that make Valley Care's contract low-performing.
fn cms(db: &Connection) {
    fixture::dataset(db, 2027, "2027-09", true);
    for p in plans() {
        let id = key(p.id);
        fixture::plan(db, 2027, id, p.name, p.carrier, p.kind, Some(p.premium), p.plan_type, p.snp);
        fixture::area(db, 2027, id, HAMILTON);
        let figure =
            |k: &str, kind: &str, low: Option<i64>| fixture::figure(db, 2027, id, k, kind, low, None);
        figure("premium_total", "amount", Some(p.premium));
        match p.moop {
            Some(m) => figure("moop_in", "amount", Some(m)),
            None => figure("moop_in", "none", None),
        }
        figure("stars_overall", "stars", Some(p.stars));
        figure("stars_c", "stars", Some(p.stars));
        match p.dental {
            Some(1) => figure("dental_max", "yes", None),
            Some(d) => figure("dental_max", "amount", Some(d)),
            None => figure("dental_max", "not_covered", None),
        }
    }
    for year in [2025, 2026] {
        fixture::dataset(db, year, &format!("{year}-09"), false);
        let id = key("H1005-001-000");
        fixture::plan(
            db,
            year,
            id,
            "Sample Valley Care",
            "Valley Health",
            "advantage",
            Some(3000),
            "HMO",
            None,
        );
        fixture::figure(db, year, id, "stars_c", "stars", Some(25), None);
    }
}

/// John Doe and what a test adds about him: his county or ZIP, and his plan.
#[derive(Clone, Copy)]
struct John {
    county: Option<&'static str>,
    zip: Option<&'static str>,
    plan: Option<&'static str>,
}

const IN_HAMILTON: John = John { county: Some(HAMILTON), zip: None, plan: Some("H1001-002-000") };

fn vault(john: John) -> Connection {
    let mut db = memory();
    cms(&db);
    let b = Batch::begin(&mut db, "Add").unwrap();
    b.create(
        "customer",
        row! {
            "id" => "john", "first_name" => "John", "last_name" => "Doe", "status" => "client",
            "county_fips" => john.county, "zip" => john.zip,
        },
    )
    .unwrap();
    if let Some(plan) = john.plan {
        b.create(
            "policy",
            row! {
                "customer_id" => "john", "plan_name" => "Sample Plan", "plan_type" => "Medicare Advantage",
                "carrier" => "Harbor Health", "cms_id" => plan, "plan_year" => 2027, "status" => "active",
                "effective_date" => "2027-01-01", "ever_active" => 1,
            },
        )
        .unwrap();
    }
    b.commit(None).unwrap();
    db
}

/// A comparison as `compare_plans_for` stores it, for a client in a conversation, with no criteria.
pub(crate) fn queued(db: &mut Connection, conversation: &str, customer: &str) -> String {
    let batch = Batch::begin(db, "Nura").unwrap();
    let id = assistant::new_comparison_id();
    let criteria = json!({});
    let new = assistant::NewComparison {
        id: &id,
        conversation,
        handle: "cmp_aaaaaa",
        customer,
        year: 2027,
        criteria: &criteria,
    };
    assistant::add_comparison(&batch, &new).unwrap();
    batch.commit(None).unwrap();
    id
}

fn start(db: &mut Connection) -> String {
    let b = Batch::begin(db, "Start").unwrap();
    let talk = assistant::start(&b, false).unwrap();
    b.commit(None).unwrap();
    talk
}

/// A chip for John in a new conversation, as the @ picker makes it.
fn chip(db: &mut Connection) -> (String, String) {
    let made = agent::chip(db, None, ChipKind::Customer, "john", Via::Picker).unwrap();
    (made.conversation, made.handle)
}

/// Runs a tool directly, in its own batch, with handle codes in order.
fn run(db: &mut Connection, talk: &str, name: &str, args: Value) -> Value {
    let batch = Batch::begin(db, "Nura").unwrap();
    let ctx = tools::Ctx::counted(&batch, talk, "call-1", sat()).unwrap();
    let sent = tools::call(&ctx, name, args).unwrap();
    drop(ctx);
    batch.commit(None).unwrap();
    serde_json::to_value(&sent).unwrap()
}

/// Asks for a comparison of John's plans and returns the stored row's id.
fn compared(db: &mut Connection, wants: &[&str]) -> (String, String) {
    let (talk, p) = chip(db);
    let out = run(db, &talk, "compare_plans_for", json!({ "person": p, "wants": wants }));
    assert_eq!(out["status"], "shown", "{out}");
    let handle = out["comparison"].as_str().unwrap();
    let id = render_show::comparison_of(db, &HandleMap::new(&talk), handle).unwrap().unwrap();
    (talk, id)
}

fn calls(name: &str, args: Value) -> Play {
    let arguments = args.to_string();
    Play::Events(
        json!([{ "id": "gen-synth-c", "model": "anthropic/claude-haiku-5.5", "choices": [{ "delta": {
        "tool_calls": [{ "index": 0, "id": "toolu_c", "type": "function",
                         "function": { "name": name, "arguments": arguments } }]
    }, "finish_reason": "tool_calls" }], "usage": { "cost": 0.0001 } }]),
    )
}

fn says(text: &str) -> Play {
    Play::Events(json!([{ "id": "gen-synth-c", "model": "anthropic/claude-haiku-5.5", "choices": [{
        "delta": { "content": text }, "finish_reason": "stop" }], "usage": { "cost": 0.0001 } }]))
}

/// Golden 19 on the fake transport: the chat turn's requests, and the conversation.
fn golden_19(db: Connection) -> (Room, Arc<Scripted>, String, End) {
    let mut db = db;
    let (talk, p) = chip(&mut db);
    let room = Room::new(db);
    let t = Scripted::new(vec![
        play("zdr"),
        play("models"),
        calls("compare_plans_for", json!({ "person": "{{p}}", "wants": ["low_moop", "dental"] })),
        says("Here's the comparison ⟦{{cmp}}⟧. It runs on your device, so I can't see the plans."),
    ]);
    let (talk, end) =
        room.ask(&t, Some(&talk), &format!("Compare plans for ⟦{p}⟧; he wants low MOOP and dental."));
    (room, t, talk, end)
}

use std::sync::Arc;

/// The text of a request's messages, without the tool definitions every request carries.
fn messages(body: &Value) -> String {
    body["messages"].to_string()
}

/// What no request may hold: John's county, any plan's id, name or carrier, or a special needs field.
fn private_words() -> Vec<String> {
    let mut out: Vec<String> =
        vec![HAMILTON.into(), "Hamilton".into(), "45140".into(), "snp".into(), "SNP".into(), "D-SNP".into()];
    for p in plans() {
        out.extend([p.id.to_owned(), key(p.id)[0].to_owned(), p.name.to_owned(), p.carrier.to_owned()]);
    }
    out
}

fn the_card(db: &mut Connection, id: &str) -> Card {
    card(db, id, sat()).unwrap()
}

#[test]
fn golden_19_the_card_ranks_plans_with_sources_and_reasons_and_no_request_holds_a_plan_or_county() {
    let (room, t, talk, end) = golden_19(vault(IN_HAMILTON));
    assert_eq!(end, End::Answered, "the message isn't blocked");
    let chats = t.chats();
    assert_eq!(chats.len(), 2, "the chat turn's own two requests");
    let only_chat: Vec<&str> =
        t.paths().into_iter().filter(|p| *p != Route::Zdr.path() && *p != Route::Models.path()).collect();
    assert_eq!(only_chat, [Route::CHAT_PATH, Route::CHAT_PATH]);
    for body in &chats {
        let text = messages(body);
        for word in private_words() {
            assert!(!text.contains(&word), "{word} was sent: {text}");
        }
        // The only criteria sent are the two the model passed.
        for c in Criterion::ALL.iter().filter(|c| !matches!(c, Criterion::LowMoop | Criterion::Dental)) {
            assert!(!text.contains(c.name()), "{} was sent", c.name());
        }
    }
    let result = chats[1]["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap();
    let sent: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
    assert_eq!(sent["status"], "shown");
    assert_eq!(sent.as_object().unwrap().len(), 2, "{sent}");
    // The answer's token renders the card on the device.
    let mut db = room.db.lock().unwrap();
    let handle = sent["comparison"].as_str().unwrap();
    let crate::records::render_token::Rendered::Comparison { id } =
        render_token::render(&db, &talk, handle).unwrap()
    else {
        panic!("not a card")
    };
    let shown = the_card(&mut db, &id);
    assert_eq!(shown.state, CardState::Ranked);
    assert_eq!(shown.plans.len(), MOST);
    assert!(shown.plans.iter().all(|p| !p.reasons.is_empty() && !p.figures.is_empty()));
    assert!(
        shown.plans.iter().all(|p| p.reasons.iter().all(|r| r.sources.iter().all(|s| s.starts_with("src_"))))
    );
    assert_eq!(
        shown.header,
        "Ranked on CMS figures for Hamilton County, OH, without drugs, doctors or pharmacies."
    );
    assert_eq!(shown.criteria, ["Low MOOP", "Dental"]);
}

#[test]
fn on_a_fixture_county_the_reasons_say_lowest_moop_of_the_8_and_every_figure_has_a_source_and_year() {
    let mut db = vault(IN_HAMILTON);
    let (talk, id) = compared(&mut db, &["low_moop", "dental"]);
    let shown = the_card(&mut db, &id);
    assert_eq!(shown.plans.len(), 8);
    let gold = shown.plans.iter().find(|p| p.id == "H1001-001-000").unwrap();
    let reasons: Vec<&str> = gold.reasons.iter().map(|r| r.text.as_str()).collect();
    assert!(reasons.contains(&"Lowest MOOP of the 8: $3,400"), "{reasons:?}");
    // The D-SNP has a lower MOOP, but special needs plans are left out until the card turns them on.
    assert!(shown.plans.iter().all(|p| !p.snp));
    assert_eq!(shown.hidden_snp, 1);
    for plan in &shown.plans {
        for f in &plan.figures {
            assert!(f.source.starts_with("src_"), "{f:?}");
            assert_eq!(f.year, 2027);
            let chip = render_token::render(&db, &talk, &f.source).unwrap();
            assert!(matches!(chip, render_token::Rendered::Source { .. }), "{chip:?}");
        }
        for r in &plan.reasons {
            assert_eq!(r.year, 2027);
        }
        assert!(plan.figures.iter().any(|f| f.key == "dental_max"));
    }
    // John's plan is Harbor Silver: the card says so, and how the others differ from it.
    let silver = shown.plans.iter().find(|p| p.id == "H1001-002-000").unwrap();
    assert_eq!(silver.change, ["Current plan"]);
    assert!(gold.change.contains(&"$1,800 lower MOOP than the current plan".to_owned()), "{:?}", gold.change);
    // "Include special needs plans" ranks the D-SNP first.
    let with = include_snp(&mut db, &id, true, sat()).unwrap();
    assert_eq!(with.plans[0].id, "H1006-001-000");
    assert!(with.include_snp);
}

#[test]
fn the_reasons_follow_the_local_templates() {
    let mut db = vault(IN_HAMILTON);
    let (_, id) = compared(&mut db, &["low_premium", "high_stars"]);
    let shown = the_card(&mut db, &id);
    let all: Vec<String> =
        shown.plans.iter().flat_map(|p| p.reasons.iter().map(|r| r.text.clone())).collect();
    assert!(all.contains(&"5 stars, the highest here".to_owned()), "{all:?}");
    assert!(all.contains(&"$0 premium; 3 others also have $0".to_owned()), "{all:?}");
    assert_eq!(money(340_000), "$3,400");
    assert_eq!(money(1250), "$12.50");
}

/// The chat bodies of one golden 19 turn, with every random draw in order.
fn bodies_for(john: John, delay: Option<Duration>) -> (Vec<Value>, Duration, Room, String) {
    crate::ai::draw_in_order();
    SCORING_DELAY.with(|d| d.set(delay));
    let started = Instant::now();
    let (room, t, talk, end) = golden_19(vault(john));
    let took = started.elapsed();
    assert_eq!(end, End::Answered);
    SCORING_DELAY.with(|d| d.set(None));
    (t.chats(), took, room, talk)
}

fn card_of(room: &Room, talk: &str) -> Card {
    let mut db = room.db.lock().unwrap();
    let id = assistant::comparison_in(&db, talk, "john").unwrap().unwrap();
    the_card(&mut db, &id)
}

#[test]
fn compare_plans_for_says_the_same_bytes_for_a_card_a_picker_no_plans_a_d_snp_and_slow_scoring() {
    let (card_bodies, _, room, talk) = bodies_for(IN_HAMILTON, None);
    assert_eq!(card_of(&room, &talk).state, CardState::Ranked);
    let picker = John { county: None, zip: Some(SHARED_ZIP), plan: None };
    let (picker_bodies, _, room, talk) = bodies_for(picker, None);
    // The tool answered while the county picker still waits for the user.
    let waiting = card_of(&room, &talk);
    assert_eq!(waiting.state, CardState::PickCounty);
    assert_eq!(waiting.counties.len(), 3);
    let nothing = John { county: Some(BUTLER), zip: None, plan: None };
    let (nothing_bodies, _, room, talk) = bodies_for(nothing, None);
    assert_eq!(card_of(&room, &talk).state, CardState::NoPlans);
    let dual = John { plan: Some("H1006-001-000"), ..IN_HAMILTON };
    let (dual_bodies, _, _, _) = bodies_for(dual, None);
    let pause = Duration::from_secs(2);
    let (slow_bodies, took, room, talk) = bodies_for(IN_HAMILTON, Some(pause));
    // The tool answered before any scoring: the turn never ran it, so the row has no ranking yet.
    let unranked = assistant::comparison_in(&room.db.lock().unwrap(), &talk, "john").unwrap().unwrap();
    assert!(assistant::comparison(&room.db.lock().unwrap(), &unranked).unwrap().unwrap().ranked.is_none());
    let _ = took;
    for (what, bodies) in [
        ("picker", &picker_bodies),
        ("no plans", &nothing_bodies),
        ("D-SNP", &dual_bodies),
        ("slow", &slow_bodies),
    ] {
        assert_eq!(bodies, &card_bodies, "{what}");
    }
    // The pause is in scoring, which runs when the card is shown.
    SCORING_DELAY.with(|d| d.set(Some(pause)));
    let started = Instant::now();
    assert_eq!(card_of(&room, &talk).state, CardState::Ranked);
    assert!(started.elapsed() >= pause);
    SCORING_DELAY.with(|d| d.set(None));
}

#[test]
fn include_snp_and_a_tool_minted_person_get_fixed_codes() {
    let mut db = vault(IN_HAMILTON);
    let (talk, p) = chip(&mut db);
    let with_snp = json!({ "person": p, "include_snp": true });
    assert!(!tools::schema::valid(&(COMPARE_PLANS_FOR.input)(), &with_snp));
    let out = run(&mut db, &talk, "compare_plans_for", with_snp);
    assert_eq!(out, json!({ "status": "error", "error": "invalid_input" }));
    // A p_ a tool made, as no tool may: written straight into the handle table.
    let batch = Batch::begin(&mut db, "Nura").unwrap();
    let row = row! {
        "conversation_id" => talk.clone(), "handle" => "p_toolaa", "kind" => "p", "origin" => "tool",
        "records" => json!(["john"]).to_string(),
    };
    assistant::add_handle(&batch, row).unwrap();
    batch.commit(None).unwrap();
    let out = run(&mut db, &talk, "compare_plans_for", json!({ "person": "p_toolaa" }));
    assert_eq!(out, json!({ "status": "error", "error": "user_only" }));
    // An unknown criterion is bad input, and nothing is stored.
    let out = run(&mut db, &talk, "compare_plans_for", json!({ "person": p, "wants": ["insulin"] }));
    assert_eq!(out, json!({ "status": "error", "error": "invalid_input" }));
    assert_eq!(assistant::comparison_in(&db, &talk, "john").unwrap(), None);
}

#[test]
fn two_devices_with_the_same_vault_rank_the_same_order_with_the_same_reasons() {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    let make = |db: &mut Connection| {
        let b = Batch::begin(db, "Add").unwrap();
        b.create(
            "customer",
            row! { "id" => "john", "first_name" => "John", "last_name" => "Doe", "county_fips" => HAMILTON },
        )
        .unwrap();
        b.commit(None).unwrap();
    };
    make(&mut a.db);
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        cms(&replica.db);
    }
    let (_, id) = compared(&mut a.db, &["low_moop", "dental", "low_premium"]);
    settle(&mut [&mut a, &mut b]);
    // Each device ranks on its own before either ranking syncs.
    let on_a = the_card(&mut a.db, &id);
    let on_b = the_card(&mut b.db, &id);
    let order = |c: &Card| {
        c.plans
            .iter()
            .map(|p| (p.id.clone(), p.reasons.iter().map(|r| r.text.clone()).collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&on_a), order(&on_b));
    assert_eq!(on_a.plans.len(), 8);
    settle(&mut [&mut a, &mut b]);
    assert_eq!(order(&the_card(&mut b.db, &id)), order(&on_a));
}

#[test]
fn the_card_is_the_same_in_the_restricted_and_the_full_config() {
    let mut db = vault(IN_HAMILTON);
    let (_, id) = compared(&mut db, &["low_moop", "dental"]);
    assert_eq!(settings::get(&db, RELEASE_CONFIG).unwrap(), None, "restricted by default");
    let restricted = the_card(&mut db, &id);
    settings::set(&db, RELEASE_CONFIG, "full").unwrap();
    assert_eq!(the_card(&mut db, &id), restricted);
    assert_eq!(restricted.state, CardState::Ranked);
}

#[test]
fn ask_about_plans_opens_an_empty_public_only_conversation_with_no_book_tool() {
    let mut db = vault(IN_HAMILTON);
    let talk = public_conversation(&mut db).unwrap();
    let flags = assistant::flags(&db, &talk).unwrap();
    assert!(flags.public_only && !flags.has_person);
    assert!(assistant::messages(&db, &talk).unwrap().is_empty());
    let offered = agent::tool_set(TOOLS, flags).names();
    for gone in
        ["find", "describe", "rows", "compare_plans_for", "book_overview", "book_breakdown", "plan_tasks"]
    {
        assert!(!offered.contains(&gone), "{gone}");
    }
    assert!(offered.contains(&"rank_plans") && offered.contains(&"plans_in_area"));
    // No chip, so no person, can be made in it.
    assert!(agent::chip(&mut db, Some(&talk), ChipKind::Customer, "john", Via::Picker).is_err());
}

#[test]
fn save_to_the_record_prefills_quick_log_writes_nothing_until_save_and_undo_takes_it_back() {
    let mut db = vault(IN_HAMILTON);
    let (talk, id) = compared(&mut db, &["low_moop", "dental"]);
    let shown = the_card(&mut db, &id);
    let log = shown.log.clone().unwrap();
    assert_eq!(log.type_id, "at-plan-comparison");
    assert_eq!(log.type_name, "Plan comparison");
    assert_eq!(log.customer, "john");
    assert!(log.notes.ends_with(
        "\nPreparation only, not discussed with the client. Drugs, doctors and pharmacies not checked."
    ));
    assert!(
        log.notes.contains("County: Hamilton County, OH") && log.notes.contains("Criteria: Low MOOP, Dental")
    );
    assert!(log.notes.contains("1. "), "{}", log.notes);
    let activities = |db: &Connection| records::ids(db, "activity", "customer_id", "john").unwrap();
    assert!(compare::activity_type_id(&db).unwrap().is_none(), "the type is made only when the user saves");
    assert_eq!(activities(&db), Vec::<String>::new(), "nothing is written until Save");
    // Save, as Quick Log does with the template notes.
    let patch = row! { "type_id" => log.type_id.clone(), "date" => log.date.clone(), "notes" => log.notes.clone(), "customer_id" => "john" };
    let receipt = records::activities::save_as(&mut db, None, patch, None, None, true).unwrap();
    assert_eq!(compare::activity_type_id(&db).unwrap().as_deref(), Some("at-plan-comparison"));
    let activity = receipt.id.clone().unwrap();
    assert_eq!(activities(&db), std::slice::from_ref(&activity));
    // find(activity, of: p_, type: at_) finds it.
    drop(talk);
    let (talk, person) = chip(&mut db);
    let batch = Batch::begin(&mut db, "Chip").unwrap();
    let at = HandleMap::new(&talk)
        .mint(&batch, Minter::Chip, Prefix::ActivityType, Target::Record("at-plan-comparison".into()))
        .unwrap();
    batch.commit(None).unwrap();
    settings::set(&db, RELEASE_CONFIG, "full").unwrap();
    let found = run(
        &mut db,
        &talk,
        "find",
        json!({ "kind": "activity", "of": person, "where": [{ "type": at.to_string() }] }),
    );
    let set = found["data"]["set"].as_str().unwrap();
    let Ok(entry) = HandleMap::new(&talk).resolve(&db, set, Prefix::Set) else { panic!("{found}") };
    let Target::Set(members) = entry.target else { panic!() };
    assert_eq!(members.members, std::slice::from_ref(&activity));
    // Undo takes back the activity and the type it made.
    records::undo(&mut db, &receipt.batch).unwrap();
    assert_eq!(activities(&db), Vec::<String>::new());
    assert!(compare::activity_type_id(&db).unwrap().is_none());
}

/// A vault ready to draft: the agent's details, the TPMO counts for Hamilton, and John's email permission.
fn draftable(db: &mut Connection) {
    for (k, v) in [
        (render_draft::AGENT_NAME, "Pat Agent"),
        (render_draft::AGENT_PHONE, "513-555-0142"),
        (render_draft::AGENT_EMAIL, "pat@agent.example"),
    ] {
        settings::set(db, k, v).unwrap();
    }
    let b = Batch::begin(db, "Permission").unwrap();
    let patch = row! { "permission" => "granted", "permission_channels" => r#"["email"]"#, "email" => "john@doe.example" };
    b.update("customer", "john", &patch, None).unwrap();
    b.commit(None).unwrap();
    render_draft::set_count(db, HAMILTON, 3, 12, false).unwrap();
}

fn follow_up(shown: &Card) -> render_draft::Request {
    let f = shown.follow_up.clone().unwrap();
    render_draft::Request {
        ids: f.ids,
        channel: f.channel,
        purpose: f.purpose,
        template: f.template.into(),
        comparison: Some(f.comparison),
    }
}

#[test]
fn a_fresh_compared_plans_draft_after_october_1_with_a_low_performing_plan_passes_every_block() {
    let mut db = vault(IN_HAMILTON);
    draftable(&mut db);
    let (_, id) = compared(&mut db, &["low_moop", "dental"]);
    let shown = the_card(&mut db, &id);
    let valley = shown.plans.iter().find(|p| p.id == "H1005-001-000").expect("Valley Care is ranked");
    assert!(valley.low_performing);
    let drafts = render_draft::render(&db, &follow_up(&shown), sat()).unwrap();
    assert_eq!(drafts.setup, Vec::<String>::new());
    let d = &drafts.drafts[0];
    assert_eq!(d.blocks, vec![], "{}", d.body);
    assert!(
        d.body.contains(
            "Sample Valley Care (HMO), offered by Valley Health, contract and plan ID H1005-001-000"
        )
    );
    assert!(d.body.contains("Overall Star Rating: 4.5 out of 5 stars for contract year 2027"));
    assert!(d.body.contains("Low-performing notice"));
    assert!(d.body.contains("Monthly premium: $0.00 (CMS plan data, contract year 2027)"), "{}", d.body);
    assert!(d.marketing.is_some() && d.disclaimer.is_some());
    // The table holds no word the model wrote: it is the same for any conversation.
    let table = table(&db, &id).unwrap().unwrap();
    assert!(d.body.contains(&table.text));
}

#[test]
fn a_compared_plans_draft_on_september_15_with_2027_plans_is_blocked_by_the_october_1_rule() {
    let mut db = vault(IN_HAMILTON);
    draftable(&mut db);
    let (_, id) = compared(&mut db, &["low_moop"]);
    let shown = the_card(&mut db, &id);
    let september = NaiveDate::from_ymd_opt(2026, 9, 15).unwrap();
    let drafts = render_draft::render(&db, &follow_up(&shown), september).unwrap();
    let d = &drafts.drafts[0];
    assert!(d.blocks.iter().any(|f| f.rule == lint::Rule::NextYear), "{:?}", d.blocks);
    assert_eq!(d.marketing, Some(lint::version(september).marketing_label));
}

#[test]
fn compared_plans_needs_plan_information_and_the_comparisons_person() {
    let mut db = vault(IN_HAMILTON);
    let b = Batch::begin(&mut db, "Add").unwrap();
    b.create(
        "customer",
        row! { "id" => "mary", "first_name" => "Mary", "last_name" => "Roe", "county_fips" => HAMILTON },
    )
    .unwrap();
    b.commit(None).unwrap();
    let (talk, p) = chip(&mut db);
    let out = run(&mut db, &talk, "compare_plans_for", json!({ "person": p }));
    assert_eq!(out["status"], "shown");
    let mary = agent::chip(&mut db, Some(&talk), ChipKind::Customer, "mary", Via::Picker).unwrap().handle;
    let draft = |target: &str, purpose: &str| {
        json!({ "target": target, "channel": "email", "purpose": purpose,
                "template": "Hi {first_name},\n\n{compared_plans}" })
    };
    let refused = json!({ "status": "error", "error": "compared_plans_refused" });
    assert_eq!(run(&mut db, &talk, "draft_message", draft(&mary, "plan_information")), refused);
    assert_eq!(run(&mut db, &talk, "draft_message", draft(&p, "follow_up")), refused);
    let fine = run(&mut db, &talk, "draft_message", draft(&p, "plan_information"));
    assert_eq!(fine["status"], "ready", "{fine}");
    // The renderer holds to the same rule, whatever the page sends.
    let id = assistant::comparison_in(&db, &talk, "john").unwrap().unwrap();
    let mut asked = render_draft::Request {
        ids: vec!["john".into()],
        channel: lint::Channel::Email,
        purpose: lint::Purpose::FollowUp,
        template: "Hi {first_name},\n\n{compared_plans}".into(),
        comparison: Some(id),
    };
    assert!(render_draft::render(&db, &asked, sat()).is_err());
    asked.purpose = lint::Purpose::PlanInformation;
    asked.ids = vec!["mary".into()];
    assert!(render_draft::render(&db, &asked, sat()).unwrap().drafts.is_empty());
}

#[test]
fn deleting_the_conversation_trashes_its_comparisons_on_every_device_and_a_saved_activity_stays() {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    let batch = Batch::begin(&mut a.db, "Add").unwrap();
    batch
        .create(
            "customer",
            row! { "id" => "john", "first_name" => "John", "last_name" => "Doe", "county_fips" => HAMILTON },
        )
        .unwrap();
    batch.commit(None).unwrap();
    cms(&a.db);
    cms(&b.db);
    let (talk, id) = compared(&mut a.db, &["low_moop"]);
    let shown = the_card(&mut a.db, &id);
    let log = shown.log.unwrap();
    let patch =
        row! { "type_id" => log.type_id, "date" => log.date, "notes" => log.notes, "customer_id" => "john" };
    let saved = records::activities::save_as(&mut a.db, None, patch, None, None, true).unwrap().id.unwrap();
    settle(&mut [&mut a, &mut b]);
    assert!(assistant::comparison(&b.db, &id).unwrap().is_some());
    assistant::delete_conversation(&mut a.db, &talk).unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        let row = records::image(&replica.db, "ai_comparison", &id).unwrap();
        assert!(!row["deleted_at"].is_null(), "{}", replica.name);
        assert!(assistant::comparison(&replica.db, &id).unwrap().is_none());
        assert!(assistant::is_live(&replica.db, "activity", &saved).unwrap(), "{}", replica.name);
    }
}

#[test]
fn a_comparison_made_on_one_device_while_another_deletes_its_conversation_goes_to_trash_with_it() {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    let batch = Batch::begin(&mut a.db, "Add").unwrap();
    batch
        .create(
            "customer",
            row! { "id" => "john", "first_name" => "John", "last_name" => "Doe", "county_fips" => HAMILTON },
        )
        .unwrap();
    batch.commit(None).unwrap();
    let (talk, _) = compared(&mut a.db, &["low_moop"]);
    settle(&mut [&mut a, &mut b]);
    // The iPhone stores a new comparison in the conversation the Mac deletes at the same time.
    let late = queued(&mut b.db, &talk, "john");
    assistant::delete_conversation(&mut a.db, &talk).unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        let row = records::image(&replica.db, "ai_comparison", &late).unwrap();
        assert!(
            !row["deleted_at"].is_null(),
            "{}: a comparison can't outlive its conversation",
            replica.name
        );
    }
}

#[test]
fn ranking_again_keeps_the_source_handles_instead_of_minting_more() {
    let mut db = vault(IN_HAMILTON);
    let (talk, id) = compared(&mut db, &["low_moop"]);
    let handles =
        |db: &Connection| records::ids_any(db, "ai_handle", "conversation_id", &talk).unwrap().len();
    let first = the_card(&mut db, &id);
    let after_first = handles(&db);
    let on = include_snp(&mut db, &id, true, sat()).unwrap();
    let off = include_snp(&mut db, &id, false, sat()).unwrap();
    assert_eq!(handles(&db), after_first, "toggling special needs plans mints no handle");
    let sources = |c: &Card| c.plans[0].figures.iter().map(|f| f.source.clone()).collect::<BTreeSet<_>>();
    assert_eq!(sources(&on), sources(&first));
    assert_eq!(sources(&off), sources(&first));
}

#[test]
fn the_strip_says_a_scope_of_appointment_is_on_file_only_for_an_ma_soa_within_12_months() {
    let mut db = vault(IN_HAMILTON);
    let (_, id) = compared(&mut db, &["low_moop"]);
    let none = the_card(&mut db, &id);
    assert!(!none.strip.soa_on_file);
    assert_eq!(none.strip.soa, SOA_MISSING);
    assert_eq!(
        none.strip.preparation,
        "For your preparation. Before you discuss plans with John, a Scope of Appointment covering these plan types must be on file."
    );
    assert!(none.strip.not_advice.starts_with("This isn't a recommendation to send."));
    assert_eq!(none.strip.checklist.len(), 8);
    let b = Batch::begin(&mut db, "SOA").unwrap();
    b.create(
        "appointment_proof",
        row! { "customer_id" => "john", "date" => "2024-06-01", "plan_type_ids" => r#"["pt-advantage"]"# },
    )
    .unwrap();
    b.commit(None).unwrap();
    assert!(!the_card(&mut db, &id).strip.soa_on_file, "older than 12 months");
    let b = Batch::begin(&mut db, "SOA").unwrap();
    b.create(
        "appointment_proof",
        row! { "customer_id" => "john", "date" => "2026-06-01", "plan_type_ids" => r#"["pt-advantage"]"# },
    )
    .unwrap();
    b.commit(None).unwrap();
    let on = the_card(&mut db, &id);
    assert!(on.strip.soa_on_file);
    assert_eq!(on.strip.soa, SOA_ON_FILE);
}

#[test]
fn a_picked_county_ranks_the_card_and_a_trashed_client_is_unavailable() {
    let mut db = vault(John { county: None, zip: Some(SHARED_ZIP), plan: None });
    let (_, id) = compared(&mut db, &[]);
    let waiting = the_card(&mut db, &id);
    assert_eq!(waiting.state, CardState::PickCounty);
    let names: Vec<&str> = waiting.counties.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Clermont County, OH", "Hamilton County, OH", "Warren County, OH"]);
    let picked = pick_county(&mut db, &id, HAMILTON, sat()).unwrap();
    assert_eq!(picked.state, CardState::Ranked);
    assert_eq!(picked.criteria, ["Low premium", "Low MOOP", "High Star Rating"], "the defaults");
    let b = Batch::begin(&mut db, "Delete").unwrap();
    b.trash("customer", "john").unwrap();
    b.commit(None).unwrap();
    let gone = the_card(&mut db, &id);
    assert_eq!(gone.state, CardState::Unavailable);
    assert!(gone.plans.is_empty() && gone.log.is_none() && gone.follow_up.is_none());
}

#[test]
fn rank_plans_ranks_a_county_without_a_person_and_is_blocked_once_there_is_one() {
    let mut db = vault(IN_HAMILTON);
    let talk = start(&mut db);
    let out = run(
        &mut db,
        &talk,
        "rank_plans",
        json!({ "county_fips": HAMILTON, "year": 2027, "wants": ["low_moop", "dental"] }),
    );
    assert_eq!(out["status"], "ok", "{out}");
    assert!(tools::schema::valid(&(cms::RANK_PLANS.output)(), &out), "{out}");
    let ranked = out["data"]["plans"].as_array().unwrap();
    assert_eq!(ranked.len(), 8);
    assert!(ranked[0]["best_for"].as_array().is_some());
    assert!(ranked.iter().any(|p| p["best_for"].as_array().unwrap().contains(&json!("low_moop"))));
    // A typed ZIP works without a person.
    let batch = Batch::begin(&mut db, "Zip").unwrap();
    let z = HandleMap::new(&talk)
        .mint(&batch, Minter::Redactor, Prefix::Zip, Target::Value(SHARED_ZIP.into()))
        .unwrap();
    batch.commit(None).unwrap();
    let zipped = run(
        &mut db,
        &talk,
        "rank_plans",
        json!({ "zip": z.to_string(), "year": 2027, "wants": ["low_moop"] }),
    );
    assert_eq!(zipped["data"]["candidates"].as_array().unwrap().len(), 3, "{zipped}");
    // Once the conversation is about a person, any arguments get the fixed code.
    agent::chip(&mut db, Some(&talk), ChipKind::Customer, "john", Via::Picker).unwrap();
    let blocked = json!({ "status": "error", "error": "has_person_blocks_filter" });
    for args in [
        json!({ "zip": z.to_string(), "year": 2027, "wants": ["low_moop"] }),
        json!({ "county_fips": HAMILTON, "year": 2027, "wants": ["low_moop", "dental"] }),
        json!({ "county_fips": "39165", "year": 2026, "wants": [] }),
        json!({ "nonsense": true }),
    ] {
        assert_eq!(run(&mut db, &talk, "rank_plans", args), blocked);
    }
}

#[test]
fn ranking_is_deterministic_and_breaks_ties_by_plan_id() {
    let tie = |id: &str| Candidate {
        id: id.into(),
        year: 2027,
        name: "Same".into(),
        carrier: "Same".into(),
        kind: "advantage".into(),
        plan_type: Some("HMO".into()),
        snp: None,
        drugs: Some(true),
        low_performing: false,
        figures: BTreeMap::new(),
    };
    let ranked =
        rank(vec![tie("H3-002-000"), tie("H2-001-000"), tie("H3-001-000")], &Criteria::default(), None);
    let ids: Vec<&str> = ranked.plans.iter().map(|p| p.plan.id.as_str()).collect();
    assert_eq!(ids, ["H2-001-000", "H3-001-000", "H3-002-000"]);
    assert!(ranked.plans.iter().all(|p| p.best_for.is_empty()), "no best when all are alike");
}
