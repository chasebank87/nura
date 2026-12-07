//! The registry: closed schemas, fixed refusal codes and the enrollment calendar. Synthetic data only.

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{records::Batch, vault::db::memory};

/// The registry's own checker, which the agent loop uses on every call.
pub(in crate::ai::tools) fn valid(schema: &Value, value: &Value) -> bool {
    super::schema::valid(schema, value)
}

/// Each object schema that is not closed, by path.
fn open_objects(schema: &Value, path: &str, out: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            if map.get("type") == Some(&json!("object"))
                && map.get("additionalProperties") != Some(&json!(false))
            {
                out.push(path.to_owned());
            }
            for (key, value) in map {
                open_objects(value, &format!("{path}/{key}"), out);
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                open_objects(item, &format!("{path}/{i}"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn every_tool_has_closed_schemas_and_its_hints() {
    let mut names = vec![];
    for tool in TOOLS {
        let mut open = vec![];
        open_objects(&(tool.input)(), "input", &mut open);
        open_objects(&(tool.output)(), "output", &mut open);
        assert_eq!(open, Vec::<String>::new(), "{}", tool.name);
        // Only web research reaches past the device, once the user confirms its scope.
        assert_eq!(tool.open_world, tool.name == "web_research", "{}", tool.name);
        // An action waits for the user and is never offered over MCP.
        assert!(tool.read_only || (tool.mcp == Mcp::No && tool.phase >= 2), "{}", tool.name);
        assert!(tool.needs.iter().all(|n| super::tool(n).is_some()), "{}", tool.name);
        names.push(tool.name);
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each name once");
    assert!(names.contains(&"enrollment_calendar") && names.contains(&"rank_plans"));
    assert_eq!(super::tool("market_stats").unwrap().phase, 3);
    let mcp = |name: &str| super::tool(name).unwrap().mcp;
    for name in ["turning_65", "renewal_exposure", "attention_summary"] {
        assert_eq!(mcp(name), Mcp::CountsOnly, "{name}");
    }
    assert_eq!(mcp("event_performance"), Mcp::No);
    // Figures and a chart only, no set handle: `figure_set` makes the set, and MCP doesn't offer it.
    assert_eq!(mcp("enrollment_sales"), Mcp::Yes);
    assert!(TOOLS.iter().filter(|t| t.mcp == Mcp::Yes).all(|t| t.name != "event_performance"));
    // The record tools of ticket 22 are phase 1 and not on MCP, apart from `figure_math`.
    for name in ["find", "describe", "rows", "show", "figure_set", "figure_math"] {
        assert_eq!(super::tool(name).unwrap().phase, 1, "{name}");
    }
    for name in ["find", "describe", "rows", "show", "figure_set"] {
        assert_eq!(mcp(name), Mcp::No, "{name}");
    }
    let status = super::tool("app_status").unwrap();
    assert_eq!((status.phase, status.mcp), (1, Mcp::No));
}

/// A conversation, and the result of one call in it, as JSON. Handle codes count up from the start.
pub(in crate::ai::tools) fn run_on(
    db: &mut Connection,
    conversation: &str,
    name: &str,
    args: Value,
) -> Value {
    let batch = Batch::begin(db, "Nura").unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
    let ctx = Ctx::counted(&batch, conversation, "call-1", today).unwrap();
    let sent = call(&ctx, name, args).unwrap();
    drop(ctx);
    batch.commit(None).unwrap();
    serde_json::to_value(&sent).unwrap()
}

/// `run_on` on a device that knows its app folder, for the tools that read the public market cache.
pub(in crate::ai::tools) fn run_with(
    db: &mut Connection,
    conversation: &str,
    name: &str,
    args: Value,
    device: &dyn app::Device,
) -> Value {
    let batch = Batch::begin(db, "Nura").unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
    let ctx = Ctx::counted(&batch, conversation, "call-1", today).unwrap().on(app::noon(today), device);
    let sent = call(&ctx, name, args).unwrap();
    drop(ctx);
    batch.commit(None).unwrap();
    serde_json::to_value(&sent).unwrap()
}

pub(in crate::ai::tools) fn conversation(db: &mut Connection) -> String {
    let batch = Batch::begin(db, "Start").unwrap();
    let id = assistant::start(&batch, false).unwrap();
    batch.commit(None).unwrap();
    id
}

#[test]
fn bad_input_gets_a_fixed_code_and_nothing_it_sent() {
    let mut db = memory();
    let talk = conversation(&mut db);
    let canary = "CANARY_7F3A_INPUT";
    let refused = json!({ "status": "error", "error": "invalid_input" });
    for (name, args) in [
        ("plans_in_area", json!({ "county_fips": canary, "year": 2027 })),
        ("plans_in_area", json!({ "county_fips": "39165", "year": 2027, "note": canary })),
        ("plan_search", json!({ "text": canary.repeat(5), "year": 2027 })),
        ("plan_details", json!({ "plan_ids": [canary], "year": 2027 })),
        ("geo_lookup", json!({ "county_name": canary.repeat(4) })),
        ("enrollment_calendar", json!({ "on": canary })),
        ("data_freshness", json!(canary)),
    ] {
        let out = run_on(&mut db, &talk, name, args);
        assert_eq!(out, refused, "{name}");
        assert!(!out.to_string().contains(canary));
    }
    let unknown = run_on(&mut db, &talk, "find_everyone", json!({}));
    assert_eq!(unknown, json!({ "status": "error", "error": "unknown_tool" }));
}

#[test]
fn golden_10_the_calendar_has_the_aep_the_october_1_start_and_the_scope_of_appointment_rule() {
    let mut db = memory();
    let talk = conversation(&mut db);
    let out = run_on(&mut db, &talk, "enrollment_calendar", json!({}));
    assert!(valid(&(super::tool("enrollment_calendar").unwrap().output)(), &out), "{out}");
    assert_eq!(out["as_of"], json!({ "month": "2026-12" }));
    let data = &out["data"];
    let current = data["current"].as_array().unwrap();
    let aep = current.iter().find(|w| w["key"] == "aep").unwrap();
    assert_eq!(
        (&aep["starts"], &aep["ends"], &aep["citation"]),
        (&json!("2026-10-15"), &json!("2026-12-07"), &json!("42 CFR 422.62(a)(2)(iii)"))
    );
    let marketing = current.iter().find(|w| w["key"] == "next_year_marketing").unwrap();
    assert_eq!(
        (&marketing["starts"], &marketing["citation"]),
        (&json!("2026-10-01"), &json!("42 CFR 422.2263(a)"))
    );
    let next = data["next"].as_array().unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!((&next[0]["key"], &next[0]["citation"]), (&json!("ma_oep"), &json!("42 CFR 422.62(a)(3)(i)")));
    for window in current.iter().chain(next) {
        assert!(window["citation"].as_str().is_some_and(|c| !c.is_empty()));
    }
    let rules = data["rules"].as_array().unwrap();
    assert!(rules.contains(&json!({
        "rule": "scope_of_appointment_before_personal_marketing_appointment",
        "citation": "42 CFR 422.2264(c)(3)(i)"
    })));
    assert!(rules.iter().any(|r| r["rule"] == "scope_of_appointment_valid_12_months"));
    let person = data["person_windows"].as_array().unwrap();
    assert!(person.iter().any(|w| w["key"] == "iep" && w["citation"] == "42 CFR 407.14(a)(1)"));
    assert!(
        person.iter().any(|w| w["key"] == "new_enrollee_oep" && w["citation"] == "42 CFR 422.62(a)(3)(ii)")
    );
}

#[test]
fn money_goes_only_while_the_commission_setting_is_unset_or_on() {
    let db = memory();
    assert!(Config::read(&db).unwrap().commission);
    for (value, on) in [("1", true), ("0", false), ("off", false), ("", false)] {
        settings::set(&db, crate::ai::egress::COMMISSION, value).unwrap();
        assert_eq!(Config::read(&db).unwrap().commission, on, "{value:?}");
    }
}

#[test]
fn every_tool_has_a_description_and_the_public_set_has_no_book_tool() {
    for tool in TOOLS {
        let text = description(tool.name);
        assert!(!text.is_empty() && text.ends_with('.') && !text.contains('!'), "{}", tool.name);
    }
    for name in PUBLIC {
        assert!(super::tool(name).is_some(), "{name}");
    }
    for name in [
        "book_overview",
        "book_breakdown",
        "book_trend",
        "funnel",
        "retention",
        "turning_65",
        "renewal_exposure",
        "attention_summary",
        "event_performance",
        "book_areas",
        "enrollment_sales",
    ] {
        assert!(super::tool(name).is_some() && !PUBLIC.contains(&name), "{name}");
    }
    assert!(AREA_TOOLS.iter().all(|t| PUBLIC.contains(t)));
    assert!(!PUBLIC.contains(&"compare_plans_for"), "a public_only conversation has no person");
}

#[test]
fn the_checker_refuses_what_it_doesnt_know() {
    assert!(valid(&json!({ "type": "string", "maxLength": 3 }), &json!("abc")));
    assert!(!valid(&json!({ "type": "string", "maxLength": 3 }), &json!("abcd")));
    assert!(!valid(&json!({ "type": "string", "format": "email" }), &json!("a@b")), "unknown keyword");
    assert!(!valid(&json!({ "pattern": "([" }), &json!("x")), "a bad pattern");
    assert!(!valid(&json!("not a schema"), &json!(1)));
    let closed = schema::object(&[("a", schema::boolean())], &["a"]);
    assert!(valid(&closed, &json!({ "a": true })));
    assert!(!valid(&closed, &json!({ "a": true, "b": 1 })));
    assert!(!valid(&closed, &json!({})));
}
