//! The palette's pinned and recent records. Each list is a draft holding `[{kind, id, name, at}]`.
//!
//! Reading and writing happen here in one transaction each, so a record removed for good or moved
//! to Trash meanwhile can't come back with a list the page held from before.

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::{
    app::{App, write},
    error::{AppError, Reason, Result, invalid},
};

/// The draft keys of both lists. Purging a record takes it out of each.
pub const KEYS: [&str; 2] = ["pins:v1", "recent:v1"];
/// Kinds a list may hold. Each is also the record's table.
const KINDS: [&str; 6] = ["customer", "policy", "plan", "event", "task", "document"];
/// Both lists keep at most this many records, as the page does.
const CAP: usize = 20;

fn key(which: &str) -> Result<&'static str> {
    match which {
        "pins" => Ok(KEYS[0]),
        "recent" => Ok(KEYS[1]),
        _ => invalid("which", Reason::NotAllowed),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    a["kind"] == b["kind"] && a["id"] == b["id"]
}

/// True when the entry names a record that exists and isn't in Trash.
fn alive(db: &Connection, entry: &Value) -> Result<bool> {
    let (Some(kind), Some(id)) = (entry["kind"].as_str(), entry["id"].as_str()) else { return Ok(false) };
    if !KINDS.contains(&kind) {
        return Ok(false);
    }
    match super::live(db, kind, id) {
        Ok(_) => Ok(true),
        Err(AppError::NotFound) => Ok(false),
        Err(error) => Err(error),
    }
}

fn stored(db: &Connection, key: &str) -> Result<Vec<Value>> {
    let body: Option<String> =
        db.query_row("SELECT body FROM draft WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    // A list that doesn't parse reads as empty, and the next write replaces it.
    Ok(match body.map(|b| serde_json::from_str::<Value>(&b)) {
        Some(Ok(Value::Array(list))) => list,
        _ => vec![],
    })
}

fn store(db: &Connection, key: &str, list: &[Value]) -> Result<()> {
    if list.is_empty() {
        db.execute("DELETE FROM draft WHERE key = ?1", [key])?;
    } else {
        let body = Value::Array(list.to_vec()).to_string();
        db.execute(
            "INSERT INTO draft VALUES (?1, ?2, unixepoch())
             ON CONFLICT (key) DO UPDATE SET body = excluded.body, at = excluded.at",
            [key, &body],
        )?;
    }
    Ok(())
}

fn live_only(db: &Connection, list: Vec<Value>) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        if out.len() < CAP && alive(db, &entry)? {
            out.push(entry);
        }
    }
    Ok(out)
}

/// The stored list without records that are gone or in Trash. Stores what is left if that differs.
pub fn load(db: &mut Connection, which: &str) -> Result<Vec<Value>> {
    let key = key(which)?;
    let tx = db.transaction()?;
    let before = stored(&tx, key)?;
    let list = live_only(&tx, before.clone())?;
    if list != before {
        store(&tx, key, &list)?;
    }
    tx.commit()?;
    Ok(list)
}

/// Stores `list` and returns what was stored. `before` is the list as the page last read or wrote
/// it. Records in `before` that are no longer stored were removed meanwhile, so they stay out, as do
/// records that are gone or in Trash.
pub fn save(db: &mut Connection, which: &str, list: Vec<Value>, before: &[Value]) -> Result<Vec<Value>> {
    let key = key(which)?;
    let tx = db.transaction()?;
    let now = stored(&tx, key)?;
    let lost: Vec<&Value> = before.iter().filter(|v| !now.iter().any(|s| same(s, v))).collect();
    let list: Vec<Value> = list.into_iter().filter(|v| !lost.iter().any(|l| same(l, v))).collect();
    let list = live_only(&tx, list)?;
    store(&tx, key, &list)?;
    tx.commit()?;
    Ok(list)
}

#[tauri::command]
pub async fn visits_load(shared: App<'_>, which: String) -> Result<Vec<Value>> {
    write(&shared, move |db| load(db, &which)).await
}

#[tauri::command]
pub async fn visits_save(
    shared: App<'_>,
    which: String,
    list: Vec<Value>,
    before: Vec<Value>,
) -> Result<Vec<Value>> {
    write(&shared, move |db| save(db, &which, list, &before)).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{records::Batch, row, vault::db::memory};

    fn customer(db: &mut Connection, name: &str) -> String {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create("customer", row! { "name" => name }).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn visit(id: &str) -> Value {
        json!({ "kind": "customer", "id": id, "name": id, "at": 1 })
    }

    fn ids(list: &[Value]) -> Vec<&str> {
        list.iter().map(|v| v["id"].as_str().unwrap()).collect()
    }

    #[test]
    fn records_in_trash_or_gone_drop_out_and_live_ones_stay() {
        let mut db = memory();
        let (kept, trashed) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"));
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &trashed).unwrap();
        batch.commit(None).unwrap();
        let list = vec![visit(&trashed), visit(&kept), visit("missing")];
        store(&db, KEYS[1], &list).unwrap();
        assert_eq!(ids(&load(&mut db, "recent").unwrap()), [kept.as_str()]);
        assert_eq!(ids(&stored(&db, KEYS[1]).unwrap()), [kept.as_str()], "the stored list is cleaned too");
        assert_eq!(ids(&save(&mut db, "pins", list, &[]).unwrap()), [kept.as_str()]);
        assert_eq!(ids(&stored(&db, KEYS[0]).unwrap()), [kept.as_str()]);
    }

    #[test]
    fn a_stale_list_does_not_bring_back_what_was_removed_meanwhile() {
        let mut db = memory();
        let (a, b, c) = (customer(&mut db, "A"), customer(&mut db, "B"), customer(&mut db, "C"));
        let before = vec![visit(&a), visit(&b)];
        // Another window took "b" out after this one read the list.
        store(&db, KEYS[0], &[visit(&a)]).unwrap();
        let saved = save(&mut db, "pins", vec![visit(&a), visit(&b), visit(&c)], &before).unwrap();
        assert_eq!(ids(&saved), [a.as_str(), c.as_str()]);
        assert!(save(&mut db, "pins", vec![], &saved).unwrap().is_empty());
        assert!(stored(&db, KEYS[0]).unwrap().is_empty());
    }

    #[test]
    fn unknown_lists_and_kinds_are_refused_or_dropped() {
        let mut db = memory();
        assert!(load(&mut db, "drafts").is_err());
        let odd =
            vec![json!({ "kind": "activity", "id": "x" }), json!("text"), json!({ "kind": "customer" })];
        assert!(save(&mut db, "recent", odd, &[]).unwrap().is_empty());
    }
}
