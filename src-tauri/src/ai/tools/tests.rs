//! The registry: closed schemas, fixed refusal codes and the enrollment calendar. Synthetic data only.

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{records::Batch, vault::db::memory};

/// Checks a value against the parts of JSON Schema the tool schemas use.
pub(in crate::ai::tools) fn valid(schema: &Value, value: &Value) -> bool {
    if schema == &json!(false) {
        return false;
    }
    let Some(rules) = schema.as_object() else { panic!("not a schema: {schema}") };
    rules.iter().all(|(rule, arg)| match rule.as_str() {
        "oneOf" => arg.as_array().unwrap().iter().filter(|s| valid(s, value)).count() == 1,
        "anyOf" => arg.as_array().unwrap().iter().any(|s| valid(s, value)),
        "const" => value == arg,
        "enum" => arg.as_array().unwrap().contains(value),
        "type" => match arg.as_str().unwrap() {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            other => panic!("{other}"),
        },
        "pattern" => {
            value.as_str().is_none_or(|text| regex::Regex::new(arg.as_str().unwrap()).unwrap().is_match(text))
        }
        "minLength" => value.as_str().is_none_or(|t| t.chars().count() as u64 >= arg.as_u64().unwrap()),
        "maxLength" => value.as_str().is_none_or(|t| t.chars().count() as u64 <= arg.as_u64().unwrap()),
        "minimum" => value.as_f64().is_none_or(|n| n >= arg.as_f64().unwrap()),
        "maximum" => value.as_f64().is_none_or(|n| n <= arg.as_f64().unwrap()),
        "items" => value.as_array().is_none_or(|items| items.iter().all(|v| valid(arg, v))),
        "minItems" => value.as_array().is_none_or(|a| a.len() as u64 >= arg.as_u64().unwrap()),
        "maxItems" => value.as_array().is_none_or(|a| a.len() as u64 <= arg.as_u64().unwrap()),
        "uniqueItems" => value.as_array().is_none_or(|a| (1..a.len()).all(|i| !a[..i].contains(&a[i]))),
        "required" => value.as_object().is_none_or(|object| {
            arg.as_array().unwrap().iter().all(|key| object.contains_key(key.as_str().unwrap()))
        }),
        "properties" => value.as_object().is_none_or(|object| {
            object.iter().all(|(key, v)| arg.get(key).is_none_or(|schema| valid(schema, v)))
        }),
        "additionalProperties" => {
            let known = rules["properties"].as_object().unwrap();
            value.as_object().is_none_or(|object| object.keys().all(|k| known.contains_key(k)))
        }
        other => panic!("the checker doesn't know {other}"),
    })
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
        assert!(tool.read_only && !tool.open_world, "{}", tool.name);
        assert!(tool.needs.iter().all(|n| super::tool(n).is_some()), "{}", tool.name);
        names.push(tool.name);
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each name once");
    assert!(names.contains(&"enrollment_calendar") && !names.contains(&"rank_plans"));
    assert_eq!(super::tool("market_stats").unwrap().phase, 3);
    let mcp = |name: &str| super::tool(name).unwrap().mcp;
    for name in ["turning_65", "renewal_exposure", "attention_summary"] {
        assert_eq!(mcp(name), Mcp::CountsOnly, "{name}");
    }
    assert_eq!(mcp("event_performance"), Mcp::No);
    assert!(TOOLS.iter().filter(|t| t.mcp == Mcp::Yes).all(|t| t.name != "event_performance"));
    // Phase 1 tools come with ticket 22.
    for later in ["find", "describe", "rows", "show", "figure_set", "figure_math", "app_status"] {
        assert!(super::tool(later).is_none(), "{later}");
    }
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
