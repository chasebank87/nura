//! What the assistant's redactor and tripwire look for: the vault's names, phones, emails, member IDs,
//! policy numbers, birth dates, addresses and record names, and its free text (Nura assistant spec §4.6,
//! §4.8). `src/ai/` holds no SQL, so `ai::vault_index` reads them through these functions.
//!
//! Nothing read here goes into a request. The values are only compared with outgoing text, so that the text
//! is blocked or swapped for a handle when it holds one of them. Protected fields are never read.

use rusqlite::Connection;

use crate::error::Result;

/// What a value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// A customer's whole name.
    Name,
    First,
    Last,
    /// An attendee's name. The record is the attendee's customer, when there is one.
    Attendee,
    Phone,
    Email,
    MemberId,
    BirthDate,
    Address,
    PolicyNumber,
    Plan,
    PlanType,
    ActivityType,
    /// A carrier as the agent typed it, on a plan or a policy. The record is none.
    Carrier,
    /// An event's place. The record is none.
    Venue,
    Event,
    Folder,
    Document,
    /// A task added to many people at once, by its title.
    BatchTask,
    Device,
    /// Notes, coverage, reasons, titles, descriptions and names, for the free-text index.
    FreeText,
}

impl Field {
    fn parse(text: &str) -> Option<Field> {
        use Field::*;
        Some(match text {
            "name" => Name,
            "first" => First,
            "last" => Last,
            "attendee" => Attendee,
            "phone" => Phone,
            "email" => Email,
            "member_id" => MemberId,
            "birth_date" => BirthDate,
            "address" => Address,
            "policy" => PolicyNumber,
            "plan" => Plan,
            "plan_type" => PlanType,
            "activity_type" => ActivityType,
            "carrier" => Carrier,
            "venue" => Venue,
            "event" => Event,
            "folder" => Folder,
            "document" => Document,
            "batch_task" => BatchTask,
            "free" => FreeText,
            _ => return None,
        })
    }
}

/// One value, with the record it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub field: Field,
    pub record: Option<String>,
    pub text: String,
}

/// Every value of live records, as (field, record, text). Empty texts are left out.
const TERMS: &str = "
SELECT 'name', id, name FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'first', id, first_name FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'last', id, last_name FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'phone', id, phone FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'email', id, email FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'member_id', id, member_id FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'birth_date', id, birth_date FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'address', id, address FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, current_coverage FROM customer WHERE deleted_at IS NULL
UNION ALL SELECT 'attendee', customer_id, name FROM event_attendee WHERE deleted_at IS NULL
UNION ALL SELECT 'phone', customer_id, phone FROM event_attendee WHERE deleted_at IS NULL
UNION ALL SELECT 'email', customer_id, email FROM event_attendee WHERE deleted_at IS NULL
UNION ALL SELECT 'free', customer_id, notes FROM event_attendee WHERE deleted_at IS NULL
UNION ALL SELECT 'policy', id, policy_number FROM policy WHERE deleted_at IS NULL
UNION ALL SELECT 'carrier', NULL, carrier FROM policy WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM policy WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, unmatched_reason FROM policy WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, reason FROM policy_history WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, reason FROM status_history WHERE deleted_at IS NULL
UNION ALL SELECT 'plan', id, name FROM plan WHERE deleted_at IS NULL
UNION ALL SELECT 'carrier', NULL, carrier FROM plan WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, description FROM plan WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, retired_reason FROM plan WHERE deleted_at IS NULL
UNION ALL SELECT 'plan_type', id, name FROM plan_type WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, description FROM plan_type WHERE deleted_at IS NULL
UNION ALL SELECT 'activity_type', id, name FROM activity_type WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, description FROM activity_type WHERE deleted_at IS NULL
UNION ALL SELECT 'event', id, name FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'venue', NULL, location FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, name FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, description FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, override_reason FROM event_outcome WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM event_outcome WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, follow_up_notes FROM event_outcome WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM event_policy WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM activity WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, title FROM task WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, notes FROM task WHERE deleted_at IS NULL
UNION ALL SELECT 'batch_task', id, title FROM task WHERE deleted_at IS NULL AND source_kind = 'batch'
UNION ALL SELECT 'folder', id, name FROM folder WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, name FROM folder WHERE deleted_at IS NULL
UNION ALL SELECT 'document', id, name FROM document WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, name FROM document WHERE deleted_at IS NULL
UNION ALL SELECT 'free', id, description FROM document WHERE deleted_at IS NULL";

/// The tables `TERMS` reads, for the stamp.
const TABLES: &[&str] = &[
    "customer",
    "event_attendee",
    "policy",
    "policy_history",
    "status_history",
    "plan",
    "plan_type",
    "activity_type",
    "event",
    "event_outcome",
    "event_policy",
    "activity",
    "task",
    "folder",
    "document",
];

/// Every value the indexes hold, with this device's sync members' names.
pub fn entries(db: &Connection) -> Result<Vec<Entry>> {
    let mut query = db.prepare_cached(TERMS)?;
    let rows = query.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
    })?;
    let mut out = vec![];
    for row in rows {
        let (field, record, text) = row?;
        let (Some(field), Some(text)) = (Field::parse(&field), text) else { continue };
        if !text.trim().is_empty() {
            out.push(Entry { field, record, text });
        }
    }
    // A vault that never turned sync on has no keyring, and that isn't an error here.
    if let Ok(devices) = crate::sync::keyring::devices(db) {
        out.extend(devices.into_values().map(|text| Entry { field: Field::Device, record: None, text }));
    }
    Ok(out)
}

/// A value that changes when any record the indexes read changes, so they can be built again.
pub fn stamp(db: &Connection) -> Result<String> {
    let parts: Vec<String> = TABLES
        .iter()
        .map(|t| {
            format!(
                "(SELECT count(*) || '.' || coalesce(sum(version), 0) || '.' || coalesce(max(updated_at), 0) \
                 FROM \"{t}\")"
            )
        })
        .collect();
    let sql = format!("SELECT {}", parts.join(" || ':' || "));
    let records: String = db.prepare_cached(&sql)?.query_row([], |r| r.get(0))?;
    let devices = crate::sync::keyring::devices(db).map(|d| d.len()).unwrap_or(0);
    Ok(format!("{records}:{devices}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{Batch, Row},
        row,
        vault::db::memory,
    };

    fn add(db: &mut Connection, table: &str, fields: Row) -> String {
        let batch = Batch::begin(db, "Test").unwrap();
        let id = batch.create(table, fields).unwrap();
        batch.commit(None).unwrap();
        id
    }

    #[test]
    fn entries_hold_live_values_and_skip_trash() {
        let mut db = memory();
        let mary = add(
            &mut db,
            "customer",
            row! { "name" => "Mary Lopez", "first_name" => "Mary", "last_name" => "Lopez",
            "phone" => "(555) 010-0142", "notes" => "Synthetic note." },
        );
        let gone = add(&mut db, "customer", row! { "name" => "Gone Person" });
        let batch = Batch::begin(&mut db, "Trash").unwrap();
        batch.trash("customer", &gone).unwrap();
        batch.commit(None).unwrap();
        let all = entries(&db).unwrap();
        let has = |field, text: &str| all.iter().any(|e| e.field == field && e.text == text);
        assert!(has(Field::Name, "Mary Lopez"));
        assert!(has(Field::Phone, "(555) 010-0142"));
        assert!(has(Field::FreeText, "Synthetic note."));
        assert!(all.iter().any(|e| e.field == Field::First && e.record.as_deref() == Some(mary.as_str())));
        assert!(!has(Field::Name, "Gone Person"));
        // The built-in plan and activity types are read too. The index decides which names count.
        assert!(has(Field::PlanType, "Medicare Advantage"));
        assert!(all.iter().all(|e| !e.text.trim().is_empty()));
    }

    #[test]
    fn the_stamp_changes_with_the_records() {
        let mut db = memory();
        let before = stamp(&db).unwrap();
        assert_eq!(stamp(&db).unwrap(), before);
        add(&mut db, "folder", row! { "name" => "Synthetic folder" });
        assert_ne!(stamp(&db).unwrap(), before);
    }
}
