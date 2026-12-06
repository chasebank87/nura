//! Small builders for the closed JSON Schemas (2020-12) of tool inputs and outputs. Every object they make
//! sets `additionalProperties: false`.

use serde_json::{Map, Value, json};

/// A closed object. `required` names the properties that must be there.
pub fn object(properties: &[(&str, Value)], required: &[&str]) -> Value {
    let props: Map<String, Value> = properties.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

/// A closed object whose properties are all required.
pub fn record(properties: &[(&str, Value)]) -> Value {
    let names: Vec<&str> = properties.iter().map(|(k, _)| *k).collect();
    object(properties, &names)
}

pub fn array(items: Value, most: usize) -> Value {
    json!({ "type": "array", "items": items, "maxItems": most })
}

pub fn nullable(schema: Value) -> Value {
    json!({ "anyOf": [schema, { "type": "null" }] })
}

/// One of a closed set of strings.
pub fn one_of(values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values })
}

pub fn text(most: usize) -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": most })
}

pub fn pattern(regex: &str) -> Value {
    json!({ "type": "string", "pattern": regex })
}

pub fn boolean() -> Value {
    json!({ "type": "boolean" })
}

pub fn integer(least: i64, most: i64) -> Value {
    json!({ "type": "integer", "minimum": least, "maximum": most })
}

pub fn number() -> Value {
    json!({ "type": "number" })
}

/// A plan or contract year.
pub fn year() -> Value {
    integer(2000, 2099)
}

pub fn fips() -> Value {
    pattern("^[0-9]{5}$")
}

pub fn usps() -> Value {
    pattern("^[A-Z]{2}$")
}

pub fn plan_id() -> Value {
    pattern("^[A-Z][0-9]{4}-[0-9]{3}-[0-9]{3}$")
}

pub fn month() -> Value {
    pattern("^[0-9]{4}-(0[1-9]|1[0-2])$")
}

/// A handle of one kind, such as `z` for a typed ZIP.
pub fn handle(prefix: &str) -> Value {
    pattern(&format!("^{prefix}_[a-z2-7]{{6}}$"))
}

/// Public text, marked untrusted.
pub fn ref_text() -> Value {
    record(&[
        ("text", json!({ "type": "string", "maxLength": 400 })),
        ("untrusted", json!({ "const": true })),
    ])
}

/// A released value: a number, or `{"lt": 11}` when it is hidden.
pub fn cell() -> Value {
    json!({ "anyOf": [number(), record(&[("lt", json!({ "const": 11 }))])] })
}

/// A number with its figure handle.
pub fn num() -> Value {
    record(&[("id", handle("f")), ("value", cell())])
}

/// The time a result covers, as `Period` writes it.
pub fn period() -> Value {
    super::super::wire::Period::schema()
}

/// The §7 envelope around a tool's data.
pub fn envelope(data: Value) -> Value {
    let source = record(&[
        ("id", handle("src")),
        ("kind", one_of(&["cms_landscape", "report", "news", "web"])),
        ("tier", one_of(&["gov", "carrier", "trade_press", "press_release"])),
        ("label", ref_text()),
    ]);
    let refused = record(&[("status", json!({ "const": "error" })), ("error", one_of(super::CODES))]);
    let done = record(&[
        ("status", one_of(&["ok", "unavailable", "stale", "suppressed", "error"])),
        ("as_of", period()),
        ("data", nullable(data)),
        ("sources", array(source, 64)),
        ("warnings", array(warning(), 8)),
    ]);
    json!({ "oneOf": [done, refused] })
}

/// A warning: a fixed code and a count.
pub fn warning() -> Value {
    let codes = [
        "unknown_county",
        "missing_birth_date",
        "commission_missing",
        "commission_undated",
        "commission_estimated",
    ];
    record(&[("code", one_of(&codes)), ("count", cell())])
}
