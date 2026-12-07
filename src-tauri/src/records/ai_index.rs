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
    /// Whether the record is live. A value of a record in Trash is still looked for, but nothing is swapped
    /// for a handle to it.
    pub live: bool,
    pub text: String,
}

/// Every value, as (field, live, record, text). Empty texts are left out. People's identifiers and every
/// free text are read from records in Trash too: a trashed client is still a customer, and their name or
/// note must not leave either. Catalog and record names are read from live records only.
const TERMS: &str = "
SELECT 'name', deleted_at IS NULL, id, name FROM customer
UNION ALL SELECT 'first', deleted_at IS NULL, id, first_name FROM customer
UNION ALL SELECT 'last', deleted_at IS NULL, id, last_name FROM customer
UNION ALL SELECT 'phone', deleted_at IS NULL, id, phone FROM customer
UNION ALL SELECT 'email', deleted_at IS NULL, id, email FROM customer
UNION ALL SELECT 'member_id', deleted_at IS NULL, id, member_id FROM customer
UNION ALL SELECT 'birth_date', deleted_at IS NULL, id, birth_date FROM customer
UNION ALL SELECT 'address', deleted_at IS NULL, id, address FROM customer
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM customer
UNION ALL SELECT 'free', deleted_at IS NULL, id, current_coverage FROM customer
UNION ALL SELECT 'free', deleted_at IS NULL, id, permission_source FROM customer
UNION ALL SELECT 'attendee', deleted_at IS NULL, customer_id, name FROM event_attendee
UNION ALL SELECT 'phone', deleted_at IS NULL, customer_id, phone FROM event_attendee
UNION ALL SELECT 'email', deleted_at IS NULL, customer_id, email FROM event_attendee
UNION ALL SELECT 'free', deleted_at IS NULL, customer_id, notes FROM event_attendee
UNION ALL SELECT 'free', deleted_at IS NULL, customer_id, source FROM event_attendee
UNION ALL SELECT 'policy', deleted_at IS NULL, id, policy_number FROM policy
UNION ALL SELECT 'carrier', 1, NULL, carrier FROM policy WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM policy
UNION ALL SELECT 'free', deleted_at IS NULL, id, unmatched_reason FROM policy
UNION ALL SELECT 'free', deleted_at IS NULL, id, reason FROM policy_history
UNION ALL SELECT 'free', deleted_at IS NULL, id, reason FROM status_history
UNION ALL SELECT 'plan', 1, id, name FROM plan WHERE deleted_at IS NULL
UNION ALL SELECT 'carrier', 1, NULL, carrier FROM plan WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, description FROM plan
UNION ALL SELECT 'free', deleted_at IS NULL, id, coverage FROM plan
UNION ALL SELECT 'free', deleted_at IS NULL, id, retired_reason FROM plan
UNION ALL SELECT 'plan_type', 1, id, name FROM plan_type WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, description FROM plan_type
UNION ALL SELECT 'activity_type', 1, id, name FROM activity_type WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, description FROM activity_type
UNION ALL SELECT 'event', 1, id, name FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'venue', 1, NULL, location FROM event WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, name FROM event
UNION ALL SELECT 'free', deleted_at IS NULL, id, description FROM event
UNION ALL SELECT 'free', deleted_at IS NULL, id, location FROM event
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM event
UNION ALL SELECT 'free', deleted_at IS NULL, id, override_reason FROM event_outcome
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM event_outcome
UNION ALL SELECT 'free', deleted_at IS NULL, id, follow_up_notes FROM event_outcome
UNION ALL SELECT 'free', deleted_at IS NULL, id, source FROM event_policy
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM event_policy
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM activity
UNION ALL SELECT 'free', deleted_at IS NULL, id, title FROM task
UNION ALL SELECT 'free', deleted_at IS NULL, id, notes FROM task
UNION ALL SELECT 'batch_task', 1, id, title FROM task WHERE deleted_at IS NULL AND source_kind = 'batch'
UNION ALL SELECT 'folder', 1, id, name FROM folder WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, name FROM folder
UNION ALL SELECT 'document', 1, id, name FROM document WHERE deleted_at IS NULL
UNION ALL SELECT 'free', deleted_at IS NULL, id, name FROM document
UNION ALL SELECT 'free', deleted_at IS NULL, id, description FROM document";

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
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    let mut out = vec![];
    for row in rows {
        let (field, live, record, text) = row?;
        let (Some(field), Some(text)) = (Field::parse(&field), text) else { continue };
        if !text.trim().is_empty() {
            out.push(Entry { field, record, live, text });
        }
    }
    // A vault that never turned sync on has no keyring, and that isn't an error here.
    if let Ok(devices) = crate::sync::keyring::devices(db) {
        out.extend(devices.into_values().map(|text| Entry {
            field: Field::Device,
            record: None,
            live: true,
            text,
        }));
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
    fn entries_hold_live_values_and_mark_trashed_ones() {
        let mut db = memory();
        let mary = add(
            &mut db,
            "customer",
            row! { "name" => "Mary Lopez", "first_name" => "Mary", "last_name" => "Lopez",
            "phone" => "(555) 010-0142", "notes" => "Synthetic note." },
        );
        let gone = add(
            &mut db,
            "customer",
            row! { "name" => "Gone Person", "permission_source" => "Synthetic reply card from the fall seminar." },
        );
        let batch = Batch::begin(&mut db, "Trash").unwrap();
        batch.trash("customer", &gone).unwrap();
        batch.commit(None).unwrap();
        let all = entries(&db).unwrap();
        let has = |field, text: &str| all.iter().any(|e| e.field == field && e.text == text);
        assert!(has(Field::Name, "Mary Lopez"));
        assert!(has(Field::Phone, "(555) 010-0142"));
        assert!(has(Field::FreeText, "Synthetic note."));
        assert!(all.iter().any(|e| e.field == Field::First && e.record.as_deref() == Some(mary.as_str())));
        assert!(all.iter().any(|e| e.field == Field::Name && e.text == "Gone Person" && !e.live));
        assert!(all.iter().any(|e| e.field == Field::Name && e.text == "Mary Lopez" && e.live));
        assert!(has(Field::FreeText, "Synthetic reply card from the fall seminar."));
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
