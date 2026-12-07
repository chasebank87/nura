use serde::Serialize;

use super::{Batch, Receipt, Row, count, customers, like, live, money, rows};
use crate::{
    app::{App, read, write},
    error::{AppError, Result},
    row,
};

#[tauri::command]
pub async fn record_undo(shared: App<'_>, batch: String) -> Result<()> {
    write(&shared, move |db| super::undo(db, &batch)).await
}

#[tauri::command]
pub async fn record_history(shared: App<'_>, table: String, id: String) -> Result<Vec<Row>> {
    read(&shared, move |db| {
        rows(
            db,
            "SELECT at, label, action, fields, undone FROM change
             WHERE tbl = ?1 AND row_id = ?2 ORDER BY id DESC LIMIT 200",
            [table, id],
        )
    })
    .await
}

#[derive(Serialize)]
pub struct Hit {
    kind: &'static str,
    id: String,
    title: String,
    detail: Option<String>,
}

const SEARCHES: &[(&str, &str)] = &[
    (
        "customer",
        r"SELECT id, name, coalesce(email, phone) FROM customer WHERE deleted_at IS NULL
          AND (name LIKE ?1 ESCAPE '\' OR email LIKE ?1 ESCAPE '\' OR phone LIKE ?1 ESCAPE '\') ORDER BY name LIMIT 8",
    ),
    (
        "plan",
        r"SELECT id, name, carrier FROM plan WHERE deleted_at IS NULL
          AND (name LIKE ?1 ESCAPE '\' OR carrier LIKE ?1 ESCAPE '\') ORDER BY name LIMIT 5",
    ),
    (
        "event",
        r"SELECT id, name, date FROM event WHERE deleted_at IS NULL AND name LIKE ?1 ESCAPE '\' ORDER BY date DESC LIMIT 5",
    ),
    (
        "task",
        r"SELECT id, title, due_date FROM task WHERE deleted_at IS NULL AND title LIKE ?1 ESCAPE '\' ORDER BY due_date LIMIT 5",
    ),
    (
        "document",
        r"SELECT id, name, category FROM document WHERE deleted_at IS NULL AND name LIKE ?1 ESCAPE '\' ORDER BY name LIMIT 5",
    ),
    (
        "policy",
        r"SELECT p.id, p.plan_name, c.name FROM policy p JOIN customer c ON c.id = p.customer_id
          WHERE p.deleted_at IS NULL AND (p.plan_name LIKE ?1 ESCAPE '\' OR p.policy_number LIKE ?1 ESCAPE '\') LIMIT 5",
    ),
];

#[tauri::command]
pub async fn search(shared: App<'_>, text: String) -> Result<Vec<Hit>> {
    if text.trim().is_empty() || text.chars().count() > 200 {
        return Ok(vec![]);
    }
    read(&shared, move |db| find(db, &text)).await
}

pub fn find(db: &rusqlite::Connection, text: &str) -> Result<Vec<Hit>> {
    let mut hits = vec![];
    for (kind, sql) in SEARCHES {
        let mut query = db.prepare_cached(sql)?;
        let found = query.query_map([like(text)], |r| {
            Ok(Hit { kind, id: r.get(0)?, title: r.get(1)?, detail: r.get(2)? })
        })?;
        hits.extend(found.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    Ok(hits)
}

/// Drafts keep unfinished forms inside the encrypted database.
#[tauri::command]
pub async fn draft_save(shared: App<'_>, key: String, body: Option<String>) -> Result<()> {
    write(&shared, move |db| {
        match body {
            Some(body) => db.execute(
                "INSERT INTO draft VALUES (?1, ?2, unixepoch())
                 ON CONFLICT (key) DO UPDATE SET body = excluded.body, at = excluded.at",
                [key, body],
            ),
            None => db.execute("DELETE FROM draft WHERE key = ?1", [key]),
        }?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn draft_load(shared: App<'_>, key: String) -> Result<Option<String>> {
    read(&shared, move |db| {
        use rusqlite::OptionalExtension;
        Ok(db.query_row("SELECT body FROM draft WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    })
    .await
}

/// Deletes the draft only while it still holds `expected`, so a newer draft saved meanwhile stays.
/// Returns whether it deleted the draft.
#[tauri::command]
pub async fn draft_delete_if(shared: App<'_>, key: String, expected: String) -> Result<bool> {
    write(&shared, move |db| draft_delete_matching(db, &key, &expected)).await
}

pub fn draft_delete_matching(db: &mut rusqlite::Connection, key: &str, expected: &str) -> Result<bool> {
    use rusqlite::OptionalExtension;
    let tx = db.transaction()?;
    let body: Option<String> =
        tx.query_row("SELECT body FROM draft WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    let matches = body.as_deref() == Some(expected);
    if matches {
        tx.execute("DELETE FROM draft WHERE key = ?1", [key])?;
    }
    tx.commit()?;
    Ok(matches)
}

/// What a deletion takes along and what it leaves without a link.
#[derive(Serialize, Debug, PartialEq, Eq, Default)]
pub struct Links {
    /// Event and document links go to Trash with the record.
    events: u64,
    documents: u64,
    /// These stay.
    tasks: u64,
    activities: u64,
}

pub fn links(db: &rusqlite::Connection, table: &str, id: &str) -> Result<Links> {
    super::live(db, table, id)?;
    let documents = count(
        db,
        "SELECT count(*) FROM document_link WHERE kind = ?1 AND record_id = ?2 AND deleted_at IS NULL",
        [table, id],
    )?;
    Ok(match table {
        "policy" => Links {
            events: linked(db, "event_policy", "policy_id", id)?,
            documents,
            tasks: linked(db, "task", "policy_id", id)?,
            activities: linked(db, "activity", "policy_id", id)?,
        },
        "activity" => Links {
            documents,
            tasks: count(
                db,
                "SELECT count(*) FROM task WHERE source_kind = 'activity' AND source_ref = ?1 AND deleted_at IS NULL",
                [id],
            )?,
            ..Links::default()
        },
        "plan" | "task" => Links { documents, ..Links::default() },
        _ => return Err(AppError::NotFound),
    })
}

#[tauri::command]
pub async fn record_links(shared: App<'_>, table: String, id: String) -> Result<Links> {
    read(&shared, move |db| links(db, &table, &id)).await
}

/// Live records that point at `id`, for a deletion preview.
pub fn linked(db: &rusqlite::Connection, table: &str, column: &str, id: &str) -> Result<u64> {
    if !super::TABLES.contains(&table) {
        return Err(AppError::Storage);
    }
    count(db, &format!("SELECT count(*) FROM {table} WHERE {column} = ?1 AND deleted_at IS NULL"), [id])
}

/// These records carry review marks. A plan has a command of its own.
const REVIEWED: &[&str] = &["customer", "policy", "event"];
/// These marks have their own way to be answered.
const OWN_WAY: &[&str] = &["permission", money::COMMISSION_UNVERIFIED, money::RESIDUAL_UNVERIFIED];

/// The user checked the marked values and leaves them as they are.
pub fn reviewed(db: &mut rusqlite::Connection, table: &str, id: &str) -> Result<Receipt> {
    if !REVIEWED.contains(&table) {
        return Err(AppError::NotFound);
    }
    let batch = Batch::begin(db, "Mark as reviewed")?;
    let mut left = customers::flags(&live(&batch.tx, table, id)?["review"]);
    left.retain(|m| OWN_WAY.contains(&m.as_str()));
    let left = serde_json::to_string(&left).map_err(|_| AppError::Storage)?;
    batch.update(table, id, &row! { "review" => left }, None)?;
    batch.commit(Some(id.to_owned()))
}

#[tauri::command]
pub async fn record_reviewed(shared: App<'_>, table: String, id: String) -> Result<Receipt> {
    write(&shared, move |db| reviewed(db, &table, &id)).await
}

/// Drafts for tests outside this module, written as `draft_save` writes them.
#[cfg(test)]
pub mod testing {
    pub fn draft(db: &rusqlite::Connection, key: &str, body: &str) {
        db.execute("INSERT OR REPLACE INTO draft VALUES (?1, ?2, unixepoch())", [key, body]).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::db::memory;

    #[test]
    fn a_draft_is_deleted_only_while_it_holds_the_expected_body() {
        let mut db = memory();
        let body = |db: &rusqlite::Connection| -> Option<String> {
            use rusqlite::OptionalExtension;
            db.query_row("SELECT body FROM draft WHERE key = 'k'", [], |r| r.get(0)).optional().unwrap()
        };
        assert!(!draft_delete_matching(&mut db, "k", "a").unwrap(), "a missing draft");
        db.execute("INSERT INTO draft VALUES ('k', 'newer', unixepoch())", []).unwrap();
        assert!(!draft_delete_matching(&mut db, "k", "older").unwrap());
        assert!(!draft_delete_matching(&mut db, "k", "Newer").unwrap(), "compared byte for byte");
        assert_eq!(body(&db).as_deref(), Some("newer"));
        assert!(draft_delete_matching(&mut db, "k", "newer").unwrap());
        assert_eq!(body(&db), None);
    }

    #[test]
    fn reviewed_clears_marks_except_those_with_their_own_answer() {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let id = batch
            .create("customer", row! { "name" => "Ann", "review" => r#"["permission","zip","x"]"# })
            .unwrap();
        batch.commit(None).unwrap();
        let receipt = reviewed(&mut db, "customer", &id).unwrap();
        assert_eq!(live(&db, "customer", &id).unwrap()["review"], r#"["permission"]"#);
        crate::records::undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(live(&db, "customer", &id).unwrap()["review"], r#"["permission","zip","x"]"#);
        assert_eq!(reviewed(&mut db, "task", &id).err(), Some(AppError::NotFound));
        assert_eq!(reviewed(&mut db, "event", &id).err(), Some(AppError::NotFound));
    }

    #[test]
    fn a_deletion_preview_counts_every_live_link() {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let customer = batch.create("customer", row! { "name" => "Ann" }).unwrap();
        let policy = batch
            .create(
                "policy",
                row! { "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C", "status" => "pending" },
            )
            .unwrap();
        let event = batch
            .create("event", row! { "name" => "E", "kind" => "seminar", "date" => "2026-01-01" })
            .unwrap();
        batch
            .create("event_policy", row! { "event_id" => event, "policy_id" => policy, "kind" => "direct" })
            .unwrap();
        let mut kept = vec![];
        for n in 0..3 {
            let task = row! { "title" => format!("T{n}"), "due_date" => "2026-01-01", "policy_id" => policy };
            kept.push(batch.create("task", task).unwrap());
        }
        let activity = batch
            .create(
                "activity",
                row! { "type_id" => "at-call", "date" => "2026-01-01", "policy_id" => policy },
            )
            .unwrap();
        let mut follow = row! { "title" => "F", "due_date" => "2026-01-01" };
        follow.extend(row! { "source_kind" => "activity", "source_ref" => activity });
        batch.create("task", follow).unwrap();
        let document = batch.create("document", row! { "name" => "D" }).unwrap();
        for (kind, id) in [("policy", &policy), ("task", &kept[0]), ("activity", &activity)] {
            batch
                .create(
                    "document_link",
                    row! { "document_id" => document, "kind" => kind, "record_id" => id },
                )
                .unwrap();
        }
        batch.trash("task", &kept[2]).unwrap();
        batch.commit(None).unwrap();
        let of = |table: &str, id: &str| links(&db, table, id).unwrap();
        assert_eq!(of("policy", &policy), Links { events: 1, documents: 1, tasks: 2, activities: 1 });
        assert_eq!(of("activity", &activity), Links { documents: 1, tasks: 1, ..Links::default() });
        assert_eq!(of("task", &kept[0]), Links { documents: 1, ..Links::default() });
        assert_eq!(links(&db, "policy", "nope"), Err(AppError::NotFound));
        assert_eq!(links(&db, "customer", &customer), Err(AppError::NotFound));
    }
}
