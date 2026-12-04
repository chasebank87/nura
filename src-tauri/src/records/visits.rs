//! The palette's pinned and recent records. Each list is a draft holding `[{kind, id, name, at}]`.
//!
//! Reading and writing happen here in one transaction each, so a record removed for good or moved
//! to Trash meanwhile can't come back with a list the page held from before.
//!
//! A record in Trash is hidden, not removed: its entry stays stored and shows again when the record
//! is restored. Only a record that is gone, such as one purged from Trash, leaves the stored list.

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
/// Both lists show at most this many records, as the page does.
const CAP: usize = 20;
/// Both lists keep at most this many entries for records in Trash.
const HIDDEN_CAP: usize = 40;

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

#[derive(Clone, Copy, PartialEq)]
enum State {
    Live,
    /// In Trash, so the entry is kept but not shown.
    Hidden,
    /// Gone for good, or not a record a list may hold.
    Gone,
}

fn state(db: &Connection, entry: &Value) -> Result<State> {
    let (Some(kind), Some(id)) = (entry["kind"].as_str(), entry["id"].as_str()) else {
        return Ok(State::Gone);
    };
    if !KINDS.contains(&kind) {
        return Ok(State::Gone);
    }
    match super::image(db, kind, id) {
        Ok(row) if row["deleted_at"].is_null() => Ok(State::Live),
        Ok(_) => Ok(State::Hidden),
        Err(AppError::NotFound) => Ok(State::Gone),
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

/// Splits a list into what the page sees and what stays stored. Both keep the list's order. Gone
/// records drop out of both, and records in Trash stay stored without showing.
fn sort_out(db: &Connection, list: Vec<Value>) -> Result<(Vec<Value>, Vec<Value>)> {
    let (mut shown, mut kept, mut hidden) = (Vec::with_capacity(list.len()), vec![], 0);
    for entry in list {
        match state(db, &entry)? {
            State::Live if shown.len() < CAP => shown.push(entry.clone()),
            State::Hidden if hidden < HIDDEN_CAP => hidden += 1,
            _ => continue,
        }
        kept.push(entry);
    }
    Ok((shown, kept))
}

/// The stored list without records that are gone or in Trash. Drops the gone ones from storage.
pub fn load(db: &mut Connection, which: &str) -> Result<Vec<Value>> {
    let key = key(which)?;
    let tx = db.transaction()?;
    let before = stored(&tx, key)?;
    let (list, kept) = sort_out(&tx, before.clone())?;
    if kept != before {
        store(&tx, key, &kept)?;
    }
    tx.commit()?;
    Ok(list)
}

/// Stores `list` and returns what the page should show. `before` is the list as the page last read
/// or wrote it. Records in `before` that are no longer stored were removed meanwhile, so they stay
/// out, as do records that are gone. Stored records the page never saw, such as ones in Trash or
/// ones an Undo brought back since, stay stored near where they were.
pub fn save(db: &mut Connection, which: &str, list: Vec<Value>, before: &[Value]) -> Result<Vec<Value>> {
    let key = key(which)?;
    let tx = db.transaction()?;
    let now = stored(&tx, key)?;
    let lost: Vec<&Value> = before.iter().filter(|v| !now.iter().any(|s| same(s, v))).collect();
    let mut list: Vec<Value> = list.into_iter().filter(|v| !lost.iter().any(|l| same(l, v))).collect();
    for (at, entry) in now.into_iter().enumerate() {
        let unseen = !list.iter().any(|v| same(v, &entry)) && !before.iter().any(|v| same(v, &entry));
        if unseen && state(&tx, &entry)? != State::Gone {
            list.insert(at.min(list.len()), entry);
        }
    }
    let (list, kept) = sort_out(&tx, list)?;
    store(&tx, key, &kept)?;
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

    fn restore(db: &Connection, id: &str) {
        db.execute("UPDATE customer SET deleted_at = NULL WHERE id = ?1", [id]).unwrap();
    }

    #[test]
    fn records_in_trash_hide_and_come_back_and_gone_ones_drop_out() {
        let mut db = memory();
        let (kept, trashed) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"));
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &trashed).unwrap();
        batch.commit(None).unwrap();
        let list = vec![visit(&trashed), visit(&kept), visit("missing")];
        store(&db, KEYS[1], &list).unwrap();
        assert_eq!(ids(&load(&mut db, "recent").unwrap()), [kept.as_str()]);
        let stored_ids = |db: &Connection, key| ids(&stored(db, key).unwrap()).join(" ");
        assert_eq!(stored_ids(&db, KEYS[1]), format!("{trashed} {kept}"), "the trashed entry stays stored");
        assert_eq!(ids(&save(&mut db, "pins", list, &[]).unwrap()), [kept.as_str()]);
        assert_eq!(stored_ids(&db, KEYS[0]), format!("{trashed} {kept}"));
        // The page saves what it sees, which never held the trashed entry.
        let shown = vec![visit(&kept)];
        assert_eq!(ids(&save(&mut db, "recent", shown.clone(), &shown).unwrap()), [kept.as_str()]);
        assert_eq!(stored_ids(&db, KEYS[1]), format!("{trashed} {kept}"), "it keeps its place");
        restore(&db, &trashed);
        assert_eq!(ids(&load(&mut db, "recent").unwrap()), [trashed.as_str(), kept.as_str()]);
        assert_eq!(ids(&load(&mut db, "pins").unwrap()), [trashed.as_str(), kept.as_str()]);
    }

    #[test]
    fn a_save_from_before_an_undo_keeps_the_record_it_brought_back() {
        let mut db = memory();
        let (kept, trashed) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"));
        store(&db, KEYS[0], &[visit(&trashed), visit(&kept)]).unwrap();
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &trashed).unwrap();
        batch.commit(None).unwrap();
        let shown = load(&mut db, "pins").unwrap();
        assert_eq!(ids(&shown), [kept.as_str()]);
        // Undo restores it before the page has read the list again.
        restore(&db, &trashed);
        assert_eq!(
            ids(&save(&mut db, "pins", shown.clone(), &shown).unwrap()),
            [trashed.as_str(), kept.as_str()]
        );
        // A record the page saw and took out stays out.
        let both = load(&mut db, "pins").unwrap();
        assert_eq!(ids(&save(&mut db, "pins", vec![visit(&kept)], &both).unwrap()), [kept.as_str()]);
    }

    #[test]
    fn hidden_entries_do_not_count_toward_the_shown_cap() {
        let mut db = memory();
        let trashed = customer(&mut db, "Bea");
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &trashed).unwrap();
        batch.commit(None).unwrap();
        let live: Vec<String> = (0..CAP + 1).map(|n| customer(&mut db, &format!("C{n}"))).collect();
        let mut list = vec![visit(&trashed)];
        list.extend(live.iter().map(|id| visit(id)));
        let shown = save(&mut db, "recent", list, &[]).unwrap();
        assert_eq!(ids(&shown), live[..CAP].iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(stored(&db, KEYS[1]).unwrap().len(), CAP + 1);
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
