//! Small builders for the closed JSON Schemas (2020-12) of tool inputs and outputs. Every object they make
//! sets `additionalProperties: false`.

use serde_json::{Map, Value, json};

/// Whether a value fits a schema built here. It knows the keywords these builders use, and a schema with
/// any other keyword fits nothing, so an unknown rule never lets a value through.
pub fn valid(schema: &Value, value: &Value) -> bool {
    if schema == &json!(true) {
        return true;
    }
    let Some(rules) = schema.as_object() else { return false };
    let count = |arg: &Value| arg.as_u64();
    rules.iter().all(|(rule, arg)| match rule.as_str() {
        "oneOf" => arg.as_array().is_some_and(|all| all.iter().filter(|s| valid(s, value)).count() == 1),
        "anyOf" => arg.as_array().is_some_and(|all| all.iter().any(|s| valid(s, value))),
        "const" => value == arg,
        "enum" => arg.as_array().is_some_and(|all| all.contains(value)),
        "type" => match arg.as_str() {
            Some("object") => value.is_object(),
            Some("array") => value.is_array(),
            Some("string") => value.is_string(),
            Some("boolean") => value.is_boolean(),
            Some("null") => value.is_null(),
            Some("number") => value.is_number(),
            Some("integer") => value.is_i64() || value.is_u64(),
            _ => false,
        },
        "pattern" => match (arg.as_str().map(regex::Regex::new), value.as_str()) {
            (Some(Ok(pattern)), Some(text)) => pattern.is_match(text),
            (Some(Ok(_)), None) => true,
            _ => false,
        },
        "minLength" => {
            count(arg).is_some_and(|n| value.as_str().is_none_or(|t| t.chars().count() as u64 >= n))
        }
        "maxLength" => {
            count(arg).is_some_and(|n| value.as_str().is_none_or(|t| t.chars().count() as u64 <= n))
        }
        "minimum" => arg.as_f64().is_some_and(|n| value.as_f64().is_none_or(|v| v >= n)),
        "maximum" => arg.as_f64().is_some_and(|n| value.as_f64().is_none_or(|v| v <= n)),
        "items" => value.as_array().is_none_or(|items| items.iter().all(|v| valid(arg, v))),
        "minItems" => count(arg).is_some_and(|n| value.as_array().is_none_or(|a| a.len() as u64 >= n)),
        "maxItems" => count(arg).is_some_and(|n| value.as_array().is_none_or(|a| a.len() as u64 <= n)),
        "uniqueItems" => value.as_array().is_none_or(|a| (1..a.len()).all(|i| !a[..i].contains(&a[i]))),
        "required" => value.as_object().is_none_or(|object| {
            arg.as_array()
                .is_some_and(|keys| keys.iter().all(|k| k.as_str().is_some_and(|k| object.contains_key(k))))
        }),
        "properties" => value.as_object().is_none_or(|object| {
            object.iter().all(|(key, v)| arg.get(key).is_none_or(|schema| valid(schema, v)))
        }),
        "additionalProperties" => {
            let known = rules.get("properties").and_then(Value::as_object);
            match arg {
                Value::Bool(false) => value
                    .as_object()
                    .is_none_or(|object| object.keys().all(|k| known.is_some_and(|p| p.contains_key(k)))),
                Value::Bool(true) => true,
                _ => false,
            }
        }
        // Annotations.
        "description" | "title" | "$schema" => true,
        _ => false,
    })
}

/// A closed object. `required` names the properties that must be there.
pub fn object(properties: &[(&str, Value)], required: &[&str]) -> Value {
    let props: Map<String, Value> = properties.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
    let mut out = json!({ "type": "object", "properties": props, "additionalProperties": false });
    // An empty list says nothing, and every request carries these.
    if !required.is_empty() {
        out["required"] = json!(required);
    }
    out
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
