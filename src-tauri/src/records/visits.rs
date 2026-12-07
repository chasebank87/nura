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
/// Both lists show at most this many records, as the page does. Live entries past it stay stored
/// and show once a slot opens.
const CAP: usize = 20;
/// Both lists keep at most this many entries for records in Trash, and at most `CAP + HIDDEN_CAP`
/// entries in all.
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
/// records drop out of both. Records in Trash, and live ones past the first `CAP`, stay stored
/// without showing.
fn sort_out(db: &Connection, list: Vec<Value>) -> Result<(Vec<Value>, Vec<Value>)> {
    let (mut shown, mut kept, mut hidden) = (Vec::with_capacity(list.len()), vec![], 0);
    for entry in list {
        if kept.len() == CAP + HIDDEN_CAP {
            break;
        }
        match state(db, &entry)? {
            State::Live if shown.len() < CAP => shown.push(entry.clone()),
            State::Live => {}
            State::Hidden if hidden < HIDDEN_CAP => hidden += 1,
            _ => continue,
        }
        kept.push(entry);
    }
    Ok((shown, kept))
}

/// The records a list shows now, by kind and id, without writing. `app_status` and `find(recent)` read it;
/// nothing about them leaves but a count.
pub fn shown(db: &Connection, which: &str) -> Result<Vec<(String, String)>> {
    let (list, _) = sort_out(db, stored(db, key(which)?)?)?;
    Ok(list
        .iter()
        .filter_map(|e| Some((e["kind"].as_str()?.to_owned(), e["id"].as_str()?.to_owned())))
        .collect())
}

/// Each saved view: the list it belongs to (the draft key after `views:`) and its place in that list.
/// Labels stay on the device.
pub fn saved_views(db: &Connection) -> Result<Vec<(String, usize)>> {
    let mut query = db.prepare_cached("SELECT key, body FROM draft WHERE key LIKE 'views:%' ORDER BY key")?;
    let found = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = vec![];
    for row in found {
        let (key, body) = row?;
        let list = key.trim_start_matches("views:").to_owned();
        let views = match serde_json::from_str::<Value>(&body) {
            Ok(Value::Array(views)) => views,
            _ => continue,
        };
        let labelled = views.iter().filter(|v| v["label"].is_string() && v["state"].is_object()).count();
        out.extend((0..labelled).map(|i| (list.clone(), i)));
    }
    Ok(out)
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
/// ones an Undo brought back since, stay stored: pins near where they were, recent ones by their
/// `at` time, newest first. `clear` empties the list outright, hidden entries included.
pub fn save(
    db: &mut Connection,
    which: &str,
    list: Vec<Value>,
    before: &[Value],
    clear: bool,
) -> Result<Vec<Value>> {
    let key = key(which)?;
    let tx = db.transaction()?;
    if clear {
        store(&tx, key, &[])?;
        tx.commit()?;
        return Ok(vec![]);
    }
    let now = stored(&tx, key)?;
    let lost: Vec<&Value> = before.iter().filter(|v| !now.iter().any(|s| same(s, v))).collect();
    let mut list: Vec<Value> = list.into_iter().filter(|v| !lost.iter().any(|l| same(l, v))).collect();
    for (at, entry) in now.into_iter().enumerate() {
        let unseen = !list.iter().any(|v| same(v, &entry)) && !before.iter().any(|v| same(v, &entry));
        if unseen && state(&tx, &entry)? != State::Gone {
            let at = if key == KEYS[1] {
                let time = |v: &Value| v["at"].as_f64().unwrap_or(0.0);
                list.iter().position(|v| time(v) <= time(&entry)).unwrap_or(list.len())
            } else {
                at.min(list.len())
            };
            list.insert(at, entry);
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
    clear: Option<bool>,
) -> Result<Vec<Value>> {
    write(&shared, move |db| save(db, &which, list, &before, clear.unwrap_or(false))).await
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
        assert_eq!(ids(&save(&mut db, "pins", list, &[], false).unwrap()), [kept.as_str()]);
        assert_eq!(stored_ids(&db, KEYS[0]), format!("{trashed} {kept}"));
        // The page saves what it sees, which never held the trashed entry.
        let shown = vec![visit(&kept)];
        assert_eq!(ids(&save(&mut db, "recent", shown.clone(), &shown, false).unwrap()), [kept.as_str()]);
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
            ids(&save(&mut db, "pins", shown.clone(), &shown, false).unwrap()),
            [trashed.as_str(), kept.as_str()]
        );
        // A record the page saw and took out stays out.
        let both = load(&mut db, "pins").unwrap();
        assert_eq!(ids(&save(&mut db, "pins", vec![visit(&kept)], &both, false).unwrap()), [kept.as_str()]);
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
        let shown = save(&mut db, "recent", list, &[], false).unwrap();
        assert_eq!(ids(&shown), live[..CAP].iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(stored(&db, KEYS[1]).unwrap().len(), CAP + 2, "the live overflow stays stored");
    }

    #[test]
    fn a_pin_restored_past_the_cap_is_kept_and_shows_when_a_slot_opens() {
        let mut db = memory();
        let pins: Vec<String> = (0..CAP).map(|n| customer(&mut db, &format!("P{n}"))).collect();
        store(&db, KEYS[0], &pins.iter().map(|id| visit(id)).collect::<Vec<_>>()).unwrap();
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &pins[0]).unwrap();
        batch.commit(None).unwrap();
        let shown = load(&mut db, "pins").unwrap();
        assert_eq!(shown.len(), CAP - 1);
        let extra = customer(&mut db, "Extra");
        let mut list = shown.clone();
        list.push(visit(&extra));
        assert_eq!(save(&mut db, "pins", list, &shown, false).unwrap().len(), CAP);
        restore(&db, &pins[0]);
        let shown = load(&mut db, "pins").unwrap();
        assert_eq!(ids(&shown), pins.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(stored(&db, KEYS[0]).unwrap().len(), CAP + 1, "all 21 pins stay stored");
        // Unpinning one opens a slot, and the overflow pin shows again.
        let unpinned: Vec<Value> = shown.iter().filter(|v| v["id"] != pins[5].as_str()).cloned().collect();
        let after = save(&mut db, "pins", unpinned, &shown, false).unwrap();
        assert_eq!(after.len(), CAP);
        assert_eq!(after.last().unwrap()["id"], extra.as_str());
    }

    #[test]
    fn clear_empties_the_list_including_hidden_entries() {
        let mut db = memory();
        let (kept, trashed) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"));
        store(&db, KEYS[1], &[visit(&trashed), visit(&kept)]).unwrap();
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &trashed).unwrap();
        batch.commit(None).unwrap();
        let shown = load(&mut db, "recent").unwrap();
        assert!(save(&mut db, "recent", vec![], &shown, true).unwrap().is_empty());
        assert!(stored(&db, KEYS[1]).unwrap().is_empty());
        restore(&db, &trashed);
        assert!(load(&mut db, "recent").unwrap().is_empty());
    }

    #[test]
    fn a_hidden_recent_entry_returns_in_time_order() {
        let mut db = memory();
        let [a, b, c, d, t] = ["A", "B", "C", "D", "T"].map(|n| customer(&mut db, n));
        let at = |id: &str, at: i64| json!({ "kind": "customer", "id": id, "name": id, "at": at });
        store(&db, KEYS[1], &[at(&a, 10), at(&t, 5), at(&b, 1)]).unwrap();
        let batch = Batch::begin(&mut db, "Delete customer").unwrap();
        batch.trash("customer", &t).unwrap();
        batch.commit(None).unwrap();
        let shown = load(&mut db, "recent").unwrap();
        let list = vec![at(&c, 20), at(&d, 15), at(&a, 10), at(&b, 1)];
        save(&mut db, "recent", list, &shown, false).unwrap();
        restore(&db, &t);
        let order = [c.as_str(), d.as_str(), a.as_str(), t.as_str(), b.as_str()];
        assert_eq!(ids(&load(&mut db, "recent").unwrap()), order);
    }

    #[test]
    fn a_stale_list_does_not_bring_back_what_was_removed_meanwhile() {
        let mut db = memory();
        let (a, b, c) = (customer(&mut db, "A"), customer(&mut db, "B"), customer(&mut db, "C"));
        let before = vec![visit(&a), visit(&b)];
        // Another window took "b" out after this one read the list.
        store(&db, KEYS[0], &[visit(&a)]).unwrap();
        let saved = save(&mut db, "pins", vec![visit(&a), visit(&b), visit(&c)], &before, false).unwrap();
        assert_eq!(ids(&saved), [a.as_str(), c.as_str()]);
        assert!(save(&mut db, "pins", vec![], &saved, false).unwrap().is_empty());
        assert!(stored(&db, KEYS[0]).unwrap().is_empty());
    }

    #[test]
    fn unknown_lists_and_kinds_are_refused_or_dropped() {
        let mut db = memory();
        assert!(load(&mut db, "drafts").is_err());
        let odd =
            vec![json!({ "kind": "activity", "id": "x" }), json!("text"), json!({ "kind": "customer" })];
        assert!(save(&mut db, "recent", odd, &[], false).unwrap().is_empty());
    }
}
