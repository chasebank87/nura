//! The record format and sync keys: round trips from the vault, tampering, unknown fields, padding and the
//! golden fixtures in `tests/sync-fixtures`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use chacha20poly1305::{
    XNonce,
    aead::{Aead, Payload},
};
use ciborium::value::{Integer, Value};
use rusqlite::Connection;
use serde_json::json;

use super::{
    classes::{self, Class, PURGED},
    hlc::Hlc,
    keys::{SyncKeys, Zone},
    record::*,
    *,
};
use crate::{
    error::Reason,
    vault::{crypto::Key, db::memory},
};

const VAULT_ID: &str = "5d0c1f7e-9a3b-4c2d-8e1f-0a1b2c3d4e5f";
const T: i64 = 1_765_000_000_000;

fn keys() -> SyncKeys {
    SyncKeys::derive(&Key::from_bytes(&[0x42; 32]), VAULT_ID, keys::FIRST_GENERATION)
}

/// One row in every synced table, with made-up values in every column it can hold.
const FIXTURE: &str = "
INSERT INTO plan_type (id, name, description, active, version, created_at, updated_at)
    VALUES ('pt-fixture', 'Dental', 'Dental cover', 1, 1, 1765000000000, 1765000000000);
INSERT INTO activity_type (id, name, description, icon, color, active, version, created_at, updated_at)
    VALUES ('at-fixture', 'Visit', 'Home visit', 'home', 'green', 1, 1, 1765000000000, 1765000000000);
INSERT INTO customer (id, name, email, phone, address, zip, county_fips, birth_date, current_coverage, notes,
    join_date, status, status_pinned, was_client, had_in_force, do_not_contact, permission, permission_refused,
    permission_date, permission_source, permission_channels, review, first_name, last_name, member_id,
    version, created_at, updated_at)
    VALUES ('c-fixture', 'Ada Lark', 'ada@example.test', '555-0100', '1 Elm St', '12345', '12001', '1950-02-03',
    'Original Medicare', 'Prefers mornings', '2024-01-05', 'client', 1, 1, 1, 0, 'granted', 0, '2024-01-05',
    'call', '[\"phone\",\"mail\"]', '[]', 'Ada', 'Lark', 'A12345678', 1, 1765000000000, 1765000000000);
INSERT INTO customer_interest (id, customer_id, plan_type_id, version, created_at, updated_at)
    VALUES ('ci-fixture', 'c-fixture', 'pt-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO status_history (id, customer_id, old_status, new_status, entered_at, reason, automatic, policy_id,
    version, created_at, updated_at)
    VALUES ('sh-fixture', 'c-fixture', 'prospect', 'client', 1765000000000, 'Policy started', 1, 'p-fixture',
    1, 1765000000000, 1765000000000);
INSERT INTO consent_history (id, customer_id, permission, refused, channels, date, source, do_not_contact,
    entered_at, version, created_at, updated_at)
    VALUES ('ch-fixture', 'c-fixture', 'granted', 0, '[\"phone\"]', '2024-01-05', 'call', 0, 1765000000000,
    1, 1765000000000, 1765000000000);
INSERT INTO appointment_proof (id, customer_id, date, plan_type_ids, document_id, version, created_at, updated_at)
    VALUES ('ap-fixture', 'c-fixture', '2024-01-05', '[\"pt-fixture\"]', 'd-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO plan (id, name, plan_type_id, carrier, plan_year, cms_contract, cms_plan, cms_segment, premium,
    coverage, description, document_url, default_commission, default_residual, retired_on, retired_reason,
    review, version, created_at, updated_at)
    VALUES ('pl-fixture', 'Gold Plus', 'pt-fixture', 'Acme Health', 2025, 'H1234', '001', '000', 4500,
    'Dental and vision', 'A plan', 'docs/gold.pdf', 30000, 2500, '2026-01-01', 'Replaced', '[]',
    1, 1765000000000, 1765000000000);
INSERT INTO policy (id, customer_id, plan_id, plan_name, plan_type, carrier, cms_id, plan_year,
    snapshot_is_current, sale_date, effective_date, end_date, status, ever_active, policy_number, commission,
    notes, unmatched_reason, review, allowance, allowance_on, version, created_at, updated_at)
    VALUES ('p-fixture', 'c-fixture', 'pl-fixture', 'Gold Plus', 'Dental', 'Acme Health', 'H1234-001-000', 2025,
    1, '2024-12-01', '2025-01-01', '2025-12-31', 'active', 1, 'A12345678', 30000, 'Signed at the fair',
    'none', '[]', 'qualified', '2025-01-01', 1, 1765000000000, 1765000000000);
INSERT INTO policy_residual (id, policy_id, from_month, amount, version, created_at, updated_at)
    VALUES ('pr-fixture', 'p-fixture', '2026-01', 2500, 1, 1765000000000, 1765000000000);
INSERT INTO policy_history (id, policy_id, old_status, new_status, effective_on, reason, recorded_at,
    version, created_at, updated_at)
    VALUES ('ph-fixture', 'p-fixture', 'pending', 'active', '2025-01-01', 'Started', 1765000000000,
    1, 1765000000000, 1765000000000);
INSERT INTO event (id, name, kind, description, status, date, start_time, end_time, location, capacity,
    registration, cost_marketing, cost_booth, cost_giveaway, cost_other, notes, review, version, created_at, updated_at)
    VALUES ('e-fixture', 'Fall seminar', 'seminar', 'Medicare basics', 'completed', '2025-10-01', '10:00',
    '12:00', 'Library', 40, 1, 10000, 5000, 2000, 0, 'Good turnout', '[]', 1, 1765000000000, 1765000000000);
INSERT INTO event_attendee (id, event_id, customer_id, name, email, phone, role, registered, registered_on,
    attended, notes, source, version, created_at, updated_at)
    VALUES ('ea-fixture', 'e-fixture', 'c-fixture', 'Ada Lark', 'ada@example.test', '555-0100', 'client', 1,
    '2025-09-20', 1, 'Brought a friend', 'flyer', 1, 1765000000000, 1765000000000);
INSERT INTO event_policy (id, event_id, policy_id, kind, is_primary, source, notes, version, created_at, updated_at)
    VALUES ('ep-fixture', 'e-fixture', 'p-fixture', 'direct', 1, 'manual', 'Sold at the seminar',
    1, 1765000000000, 1765000000000);
INSERT INTO event_outcome (id, event_id, attended, prospects, leads, clients, override_reason, rating, notes,
    follow_up, follow_up_notes, version, created_at, updated_at)
    VALUES ('eo-fixture', 'e-fixture', 30, 10, 5, 2, 'Counted by hand', 4, 'Ran long', 1, 'Call the leads',
    1, 1765000000000, 1765000000000);
INSERT INTO activity (id, type_id, date, time, notes, customer_id, event_id, policy_id, version, created_at, updated_at)
    VALUES ('a-fixture', 'at-fixture', '2025-10-02', '09:30', 'Follow-up call', 'c-fixture', 'e-fixture',
    'p-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO task (id, title, notes, due_date, due_time, priority, purpose, state, completed_at, is_follow_up,
    customer_id, event_id, policy_id, source_kind, source_ref, version, created_at, updated_at)
    VALUES ('t-fixture', 'Call back', 'About dental', '2025-10-05', '14:00', 'high', 'follow_up', 'completed',
    1765000000000, 1, 'c-fixture', 'e-fixture', 'p-fixture', 'event', 'e-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO folder (id, name, parent_id, version, created_at, updated_at, deleted_at, deleted_batch)
    VALUES ('f-root', 'Root', NULL, 1, 1765000000000, 1765000000000, NULL, NULL),
    ('f-fixture', 'Forms', 'f-root', 1, 1765000000000, 1765000000000, 1765000000001, 'b-trash');
INSERT INTO document (id, name, category, description, folder_id, current_version_id, version, created_at, updated_at)
    VALUES ('d-fixture', 'Enrollment', 'forms', 'Signed form', 'f-fixture', 'dv-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO document_version (id, document_id, file, wrapped_key, size, sha256, mime, added_at)
    VALUES ('dv-fixture', 'd-fixture', 'file-fixture', X'00112233445566778899aabbccddeeff', 2048,
    'abababababababababababababababababababababababababababababababab', 'application/pdf', 1765000000000);
INSERT INTO document_link (id, document_id, kind, record_id, version, created_at, updated_at)
    VALUES ('dl-fixture', 'd-fixture', 'customer', 'c-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO ai_conversation (id, title, pinned, has_person, public_only, snapshot_id, week_cut, day_cut, watermark,
    version, created_at, updated_at)
    VALUES ('aic-fixture', 'Leads this fall', 1, 1, 0, 'sn-1', '2026-11-30', '2026-12-05', '0000000001', 1,
    1765000000000, 1765000000000);
INSERT INTO ai_message (id, conversation_id, role, parts, cost, version, created_at, updated_at)
    VALUES ('aim-fixture', 'aic-fixture', 'assistant', '[{\"text\":\"Here\"}]', 0.0042, 1, 1765000000000, 1765000000000);
INSERT INTO ai_handle (id, conversation_id, handle, kind, origin, records, figure, lineage, member_kind, sort,
    withheld, person_scoped, scope, spec, version, created_at, updated_at)
    VALUES ('aih-fixture', 'aic-fixture', 's_k3f7ab', 's', 'tool', '[\"c-fixture\"]', '{\"unit\":\"people\"}',
    '[\"status=lead\"]', 'p', 'name', 1, 1, 's_parent/call-1', 'spec', 1, 1765000000000, 1765000000000);
INSERT INTO ai_chart (id, handle_id, figures, as_of, version, created_at, updated_at)
    VALUES ('aich-fixture', 'aih-fixture', '{\"values\":[12,15]}', '2026-11-30', 1, 1765000000000, 1765000000000);
INSERT INTO ai_release (id, conversation_id, digest_week, cell_key, value, version, created_at, updated_at)
    VALUES ('air-fixture', 'aic-fixture', NULL, 'book_overview|count', '12', 1, 1765000000000, 1765000000000);
INSERT INTO ai_insight (id, title, body, refs, charts, version, created_at, updated_at)
    VALUES ('aii-fixture', 'More leads', 'Leads rose in November', '[\"aic-fixture\"]', '[{\"values\":[12,15]}]',
    1, 1765000000000, 1765000000000);
INSERT INTO ai_digest (id, week, findings, narration, narrated_by, version, created_at, updated_at)
    VALUES ('aid-fixture', '2026-W48', '[{\"detector\":\"new_leads\"}]', 'A quiet week', '00c0ffee00c0ffee',
    1, 1765000000000, 1765000000000);
INSERT INTO ai_tpmo_count (id, county_fips, organizations, plans, represents_all, version, created_at, updated_at)
    VALUES ('ait-fixture', '12001', 4, 21, 0, 1, 1765000000000, 1765000000000);
INSERT INTO ai_plan (id, week, snapshot_id, state, applied_batch, version, created_at, updated_at)
    VALUES ('aip-fixture', '2026-W49', 'w2026-11-30', 'applied', 'b-fixture', 1, 1765000000000, 1765000000000);
INSERT INTO ai_comparison (id, handle, conversation_id, customer_id, county_fips, year, criteria, ranked, reasons,
    version, created_at, updated_at)
    VALUES ('aicmp-fixture', 'cmp_k3f7ab', 'aic-fixture', 'c-fixture', '12001', 2027, '{\"wants\":[\"low_moop\"]}',
    '[\"H0001-001-000\"]', '{\"plans\":{}}', 1, 1765000000000, 1765000000000);
INSERT INTO protected (customer_id, field, sealed, last4, match_tag)
    VALUES ('c-fixture', 'ssn', X'01a1a2a3a4a5a6a7a8a9', '6789', X'b1b2b3b4b5b6b7b8');
INSERT INTO setting (name, value) VALUES ('theme', 'dark') ON CONFLICT (name) DO UPDATE SET value = excluded.value;
INSERT INTO draft (key, body, at) VALUES ('pins:v1', '[\"c-fixture\"]', 1765000000000);";

/// The fixture row of each synced table.
const ROWS: &[(&str, &str)] = &[
    ("plan_type", "pt-fixture"),
    ("activity_type", "at-fixture"),
    ("customer", "c-fixture"),
    ("customer_interest", "ci-fixture"),
    ("status_history", "sh-fixture"),
    ("consent_history", "ch-fixture"),
    ("appointment_proof", "ap-fixture"),
    ("plan", "pl-fixture"),
    ("policy", "p-fixture"),
    ("policy_residual", "pr-fixture"),
    ("policy_history", "ph-fixture"),
    ("event", "e-fixture"),
    ("event_attendee", "ea-fixture"),
    ("event_policy", "ep-fixture"),
    ("event_outcome", "eo-fixture"),
    ("activity", "a-fixture"),
    ("task", "t-fixture"),
    ("folder", "f-fixture"),
    ("document", "d-fixture"),
    ("document_link", "dl-fixture"),
    ("ai_conversation", "aic-fixture"),
    ("ai_message", "aim-fixture"),
    ("ai_handle", "aih-fixture"),
    ("ai_chart", "aich-fixture"),
    ("ai_release", "air-fixture"),
    ("ai_insight", "aii-fixture"),
    ("ai_digest", "aid-fixture"),
    ("ai_tpmo_count", "ait-fixture"),
    ("ai_plan", "aip-fixture"),
    ("ai_comparison", "aicmp-fixture"),
    ("protected", "c-fixture/ssn"),
    ("document_version", "dv-fixture"),
    ("setting", "theme"),
    ("draft", "pins:v1"),
];

/// Synced tables added after the format 1 fixtures were written, without a new format. A format 1 build keeps
/// their records as rows of an unknown table, so the fixtures still hold for it.
const AFTER_FORMAT_1: &[&str] = &[
    "ai_conversation",
    "ai_message",
    "ai_handle",
    "ai_chart",
    "ai_release",
    "ai_insight",
    "ai_digest",
    "ai_tpmo_count",
    "ai_plan",
    "ai_comparison",
];

/// A vault with sync on and the fixture rows written in one batch.
fn fixture() -> Connection {
    let mut db = memory();
    enable(&mut db).unwrap();
    let tx = db.transaction().unwrap();
    begin_batch(&tx, "b-fixture", "Fixture").unwrap();
    tx.execute_batch(FIXTURE).unwrap();
    end_batch(&tx).unwrap();
    tx.commit().unwrap();
    db
}

fn read(db: &Connection, table: &str, id: &str) -> Record {
    Record::read(db, table, id).unwrap().unwrap_or_else(|| panic!("{table} {id} has no record"))
}

fn record(table: &str, id: &str) -> Record {
    Record {
        format: SYNC_FORMAT,
        table: table.into(),
        id: id.into(),
        values: BTreeMap::new(),
        clocks: BTreeMap::new(),
        batch: None,
        label: None,
        tombstone: None,
        blob: None,
        extra: vec![],
    }
}

fn hlc(n: u64) -> Hlc {
    Hlc { ms: T as u64 + n, counter: n as u16, device: 0x00c0_ffee_00c0_ffee }
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

fn cbor(value: &Value) -> Vec<u8> {
    let mut out = vec![];
    ciborium::into_writer(value, &mut out).unwrap();
    out
}

fn round(keys: &SyncKeys, record: &Record) -> Record {
    let sealed = seal(keys, record).unwrap();
    assert!(is_bucket(sealed.bytes.len()), "{} bytes", sealed.bytes.len());
    open(keys, &sealed.zone, &sealed.name, &sealed.bytes).unwrap()
}

#[test]
fn every_synced_table_round_trips_its_values_and_clocks() {
    let db = fixture();
    let keys = keys();
    let listed: BTreeSet<&str> = ROWS.iter().map(|(t, _)| *t).collect();
    let synced: BTreeSet<&str> = classes::SYNCED.iter().map(|t| t.name).collect();
    assert_eq!(listed, synced, "every synced table has a fixture row");
    for (table, id) in ROWS {
        let spec = classes::table(table).unwrap();
        let record = read(&db, table, id);
        let expect: BTreeSet<String> = spec
            .key_columns()
            .into_iter()
            .chain(spec.columns.iter().filter(|(_, c)| *c != Class::Device).map(|(c, _)| *c))
            .map(str::to_owned)
            .collect();
        assert_eq!(record.values.keys().cloned().collect::<BTreeSet<_>>(), expect, "{table}");
        let stamps = stamps(&db, table, id).unwrap().unwrap();
        let clocks: BTreeMap<String, Hlc> = stamps
            .clocks
            .iter()
            .map(|(k, v)| (k.clone(), Hlc::parse(v.as_str().unwrap()).unwrap()))
            .collect();
        assert!(!clocks.is_empty(), "{table}");
        assert_eq!(record.clocks, clocks, "{table}");
        assert_eq!((record.batch.as_deref(), record.label.as_deref()), (Some("b-fixture"), Some("Fixture")));
        assert_eq!(round(&keys, &record), record, "{table}");
    }
    // The values are the vault's, with their SQLite types.
    let customer = read(&db, "customer", "c-fixture");
    assert_eq!(customer.values["name"], Field::Text("Ada Lark".into()));
    assert_eq!(customer.values["status"], Field::Text("client".into()), "pinned, so derived columns go too");
    assert_eq!(
        customer.values["email"].to_sql(),
        Some(rusqlite::types::Value::Text("ada@example.test".into()))
    );
    let folder = read(&db, "folder", "f-fixture");
    assert_eq!(folder.values["deleted_at"], Field::Int(T + 1));
    assert!(folder.clocks.contains_key("trash"));
    let version = read(&db, "document_version", "dv-fixture");
    assert_eq!(
        version.values["wrapped_key"],
        Field::Bytes(hex::decode("00112233445566778899aabbccddeeff").unwrap())
    );
    let protected = read(&db, "protected", "c-fixture/ssn");
    assert_eq!(protected.values["customer_id"], Field::Text("c-fixture".into()));
    assert_eq!(protected.values["field"], Field::Text("ssn".into()));
}

#[test]
fn device_columns_unpinned_derived_columns_and_purged_rows() {
    let mut db = fixture();
    db.execute("UPDATE customer SET status_pinned = 0 WHERE id = 'c-fixture'", []).unwrap();
    let customer = read(&db, "customer", "c-fixture");
    for column in ["status", "was_client", "had_in_force", "version"] {
        assert!(!customer.values.contains_key(column), "{column}");
    }
    assert!(!read(&db, "draft", "pins:v1").values.contains_key("at"));
    // A purged row reads as a tombstone carrying the trash clock it replaced.
    let before = read(&db, "policy_residual", "pr-fixture");
    let tx = db.transaction().unwrap();
    tx.execute("DELETE FROM policy_residual WHERE id = 'pr-fixture'", []).unwrap();
    tx.commit().unwrap();
    let gone = read(&db, "policy_residual", "pr-fixture");
    let tombstone = gone.tombstone.clone().unwrap();
    assert!(gone.values.is_empty());
    assert_eq!(Some(tombstone.purged), gone.clocks.get(PURGED).copied());
    assert_eq!(tombstone.base_trash, before.clocks.get("trash").copied());
    assert!(!tombstone.passphrase);
    assert_eq!(round(&keys(), &gone), gone);
    // Rows without a stamp, rows that stay on the device and tables that don't sync.
    assert_eq!(Record::read(&db, "customer", "nobody").unwrap(), None);
    assert!(Record::read(&db, "setting", "idle_minutes").is_err());
    assert!(Record::read(&db, "change", "1").is_err());
    assert!(Record::read(&db, "protected", "no-slash").unwrap().is_none());
}

#[test]
fn a_changed_byte_or_another_vault_generation_zone_or_name_fails() {
    let keys = keys();
    let record = read(&fixture(), "customer", "c-fixture");
    let sealed = seal(&keys, &record).unwrap();
    let opens = |keys: &SyncKeys, zone: &str, name: &str, bytes: &[u8]| open(keys, zone, name, bytes).err();
    assert_eq!(opens(&keys, &sealed.zone, &sealed.name, &sealed.bytes), None);
    for at in 0..sealed.bytes.len() {
        let mut bytes = sealed.bytes.clone();
        bytes[at] ^= 0x01;
        assert_eq!(opens(&keys, &sealed.zone, &sealed.name, &bytes), Some(AppError::Damaged), "byte {at}");
    }
    let mut longer = sealed.bytes.clone();
    longer.push(0);
    assert_eq!(opens(&keys, &sealed.zone, &sealed.name, &longer), Some(AppError::Damaged));
    assert_eq!(opens(&keys, &sealed.zone, &sealed.name, &sealed.bytes[..255]), Some(AppError::Damaged));
    assert_eq!(opens(&keys, &sealed.zone, &sealed.name, &[]), Some(AppError::Damaged));
    // The same cipher key with one part of the AAD changed.
    let other_vault = keys.with_context("another-vault", keys.generation());
    assert_eq!(opens(&other_vault, &sealed.zone, &sealed.name, &sealed.bytes), Some(AppError::Damaged));
    let next = keys.with_context(VAULT_ID, keys.generation() + 1);
    let mut relabelled = sealed.bytes.clone();
    relabelled[1..5].copy_from_slice(&next.generation().to_be_bytes());
    assert_eq!(generation_of(&relabelled), Some(2));
    assert_eq!(opens(&next, &sealed.zone, &sealed.name, &relabelled), Some(AppError::Damaged));
    assert_eq!(
        opens(&keys, &keys.zone_name(Zone::Blobs), &sealed.name, &sealed.bytes),
        Some(AppError::Damaged)
    );
    let other_name = keys.record_name("customer", "c-other");
    assert_eq!(opens(&keys, &sealed.zone, &other_name, &sealed.bytes), Some(AppError::Damaged));
    // Other keys altogether: another vault key, and the next generation's keys.
    let stranger = SyncKeys::derive(&Key::from_bytes(&[9; 32]), VAULT_ID, 1);
    assert_eq!(opens(&stranger, &sealed.zone, &sealed.name, &sealed.bytes), Some(AppError::Damaged));
    let rekeyed = SyncKeys::derive(&Key::from_bytes(&[0x42; 32]), VAULT_ID, 2);
    assert_eq!(opens(&rekeyed, &sealed.zone, &sealed.name, &sealed.bytes), Some(AppError::Damaged));
    // A record sealed under another row's name, by a device with the keys, still has to name its own row.
    let plain = record.encode().unwrap();
    let swapped = seal_bytes(&keys, &sealed.zone, &other_name, SYNC_FORMAT, &plain, [3; NONCE]).unwrap();
    assert_eq!(opens(&keys, &sealed.zone, &other_name, &swapped), Some(AppError::Damaged));
    // The format byte has to match the format inside.
    let mismatch = seal_bytes(&keys, &sealed.zone, &sealed.name, 2, &plain, [3; NONCE]).unwrap();
    assert_eq!(opens(&keys, &sealed.zone, &sealed.name, &mismatch), Some(AppError::Damaged));
}

/// A record from a newer build: a format above ours, a table and a column this build doesn't know, a value
/// no SQLite type holds, and keys it doesn't know at the top and in the tombstone.
fn newer() -> Record {
    let mut record = record("reminder_rule", "rr-1");
    record.format = SYNC_FORMAT + 1;
    record.values.insert("cadence".into(), Field::Text("weekly".into()));
    record.values.insert(
        "weekdays".into(),
        Field::Other(Value::Array(vec![Value::Integer(Integer::from(1)), Value::Integer(Integer::from(3))])),
    );
    record.values.insert("huge".into(), Field::Other(Value::Integer(Integer::from(u64::MAX))));
    record.values.insert("flag".into(), Field::Other(Value::Bool(true)));
    record.clocks.insert("cadence".into(), hlc(1));
    record.clocks.insert("weekdays".into(), hlc(2));
    record.batch = Some("b-new".into());
    record.extra = vec![
        (text("origin"), Value::Map(vec![(text("app"), text("9.0"))])),
        (Value::Integer(Integer::from(7)), Value::Null),
    ];
    record
}

#[test]
fn unknown_tables_columns_and_keys_decode_and_survive_reencoding() {
    let keys = keys();
    let newer = newer();
    let back = round(&keys, &newer);
    assert_eq!(back, newer);
    // Written back by this build, it still holds everything.
    let again = round(&keys, &back);
    assert_eq!(again, newer);
    assert_eq!(again.format, SYNC_FORMAT + 1);
    assert_eq!(again.values["weekdays"].to_sql(), None, "no SQLite type holds an array");
    // A known table with a column this build doesn't have.
    let db = fixture();
    let mut customer = read(&db, "customer", "c-fixture");
    customer.values.insert("nickname".into(), Field::Text("Addie".into()));
    customer.clocks.insert("nickname".into(), hlc(9));
    customer.tombstone = Some(Tombstone {
        purged: hlc(10),
        base_trash: None,
        passphrase: false,
        extra: vec![(text("reason"), text("expiry"))],
    });
    let back = round(&keys, &customer);
    assert_eq!(back, customer);
    assert_eq!(back.values["nickname"], Field::Text("Addie".into()));
    // The same bytes come out when nothing changed.
    assert_eq!(back.encode().unwrap(), customer.encode().unwrap());
}

#[test]
fn every_record_length_is_a_bucket_size() {
    assert_eq!(BUCKETS, [256, 1024, 4096, 16_384]);
    assert_eq!(bucket(0), Some(256));
    assert_eq!(bucket(257), Some(1024));
    assert_eq!(bucket(16_385), Some(65_536));
    assert_eq!(bucket(65_537), Some(131_072));
    assert_eq!(bucket(MAX_RECORD), Some(MAX_RECORD));
    assert_eq!(bucket(MAX_RECORD + 1), None);
    const { assert!(MAX_RECORD < 1_000_000) };
    let keys = keys();
    let mut seen = BTreeSet::new();
    for len in (0..400).step_by(7).chain([900, 1_000, 3_900, 4_100, 16_000, 17_000, 70_000, 200_000, 900_000])
    {
        let mut note = record("customer", "c-long");
        note.values.insert("notes".into(), Field::Text("x".repeat(len)));
        let sealed = seal(&keys, &note).unwrap();
        let size = sealed.bytes.len();
        assert!(is_bucket(size), "{len}: {size}");
        assert_eq!(
            bucket(HEAD + TAG + LENGTH + note.encode().unwrap().len()),
            Some(size),
            "the smallest that fits"
        );
        seen.insert(size);
        // Same length, other content: same size, because nothing is compressed.
        note.values.insert("notes".into(), Field::Text("q".repeat(len)));
        assert_eq!(seal(&keys, &note).unwrap().bytes.len(), size);
    }
    assert!(
        seen.is_superset(&BTreeSet::from([256, 1024, 4096, 16_384, 65_536, 262_144, 917_504])),
        "{seen:?}"
    );
    let mut huge = record("customer", "c-huge");
    huge.values.insert("notes".into(), Field::Text("x".repeat(MAX_RECORD)));
    assert_eq!(
        seal(&keys, &huge).err(),
        Some(AppError::Invalid { field: "record", reason: Reason::TooLong })
    );
}

/// Seals arbitrary padded plaintext the way a device with the keys could.
fn forge(keys: &SyncKeys, name: &str, padded: &[u8]) -> Vec<u8> {
    let zone = keys.zone_name(Zone::Data);
    let nonce = [5; NONCE];
    let aad = aad(keys.vault_id(), keys.generation(), &zone, name, SYNC_FORMAT);
    let sealed =
        cipher(&keys.record).encrypt(XNonce::from_slice(&nonce), Payload { msg: padded, aad: &aad }).unwrap();
    [&[SYNC_FORMAT][..], &keys.generation().to_be_bytes(), &nonce, &sealed].concat()
}

#[test]
fn malformed_plaintext_is_damage_and_never_a_panic() {
    let keys = keys();
    let zone = keys.zone_name(Zone::Data);
    let name = keys.record_name("customer", "c-1");
    let base = |extra: Vec<(Value, Value)>| {
        let mut entries = vec![
            (text("format"), Value::Integer(Integer::from(1))),
            (text("table"), text("customer")),
            (text("id"), text("c-1")),
        ];
        entries.extend(extra);
        cbor(&Value::Map(entries))
    };
    let good = base(vec![(text("clocks"), Value::Map(vec![(text("name"), Value::Bytes(vec![1; 16]))]))]);
    let mut deep = Value::Null;
    for _ in 0..200 {
        deep = Value::Array(vec![deep]);
    }
    let bad: Vec<Vec<u8>> = vec![
        vec![],
        cbor(&Value::Integer(Integer::from(5))),
        cbor(&Value::Map(vec![
            (text("format"), Value::Integer(Integer::from(1))),
            (text("id"), text("c-1")),
        ])),
        cbor(&Value::Map(vec![
            (text("format"), Value::Integer(Integer::from(0))),
            (text("table"), text("customer")),
            (text("id"), text("c-1")),
        ])),
        cbor(&Value::Map(vec![
            (text("format"), Value::Integer(Integer::from(300))),
            (text("table"), text("customer")),
            (text("id"), text("c-1")),
        ])),
        base(vec![(text("clocks"), Value::Map(vec![(text("name"), Value::Bytes(vec![1; 15]))]))]),
        base(vec![(text("clocks"), Value::Map(vec![(text("name"), text(&hlc(1).encode()))]))]),
        base(vec![(text("values"), Value::Map(vec![(Value::Integer(Integer::from(1)), Value::Null)]))]),
        base(vec![(text("values"), Value::Map(vec![(text("a"), Value::Null), (text("a"), Value::Null)]))]),
        base(vec![(text("values"), Value::Array(vec![]))]),
        base(vec![(text("table"), text("again"))]),
        base(vec![(text("batch"), Value::Integer(Integer::from(1)))]),
        base(vec![(text("tombstone"), Value::Map(vec![(text("passphrase"), Value::Bool(true))]))]),
        base(vec![(
            text("tombstone"),
            Value::Map(vec![
                (text("purged"), Value::Bytes(vec![0; 16])),
                (text("passphrase"), Value::Integer(Integer::from(1))),
            ]),
        )]),
        base(vec![(text("deep"), deep)]),
        [good.clone(), vec![0x00]].concat(),
        good[..good.len() - 1].to_vec(),
        // A byte string that claims to be 2^64 - 1 bytes long.
        vec![0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        // An array, a map and a text string that claim 2^64 - 1 entries or bytes.
        vec![0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        vec![0xbb, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        vec![0x7b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
    ];
    assert!(Record::decode(&good).is_ok());
    for (n, plain) in bad.iter().enumerate() {
        assert_eq!(Record::decode(plain).err(), Some(AppError::Damaged), "case {n}");
        let bytes = seal_bytes(&keys, &zone, &name, SYNC_FORMAT, plain, [4; NONCE]).unwrap();
        assert_eq!(open(&keys, &zone, &name, &bytes).err(), Some(AppError::Damaged), "case {n}");
    }
    // Bad framing inside the ciphertext: a length past the end, and padding that isn't zero.
    let room = 256 - HEAD - TAG;
    let mut long = vec![0; room];
    long[..LENGTH].copy_from_slice(&(room as u32).to_be_bytes());
    assert_eq!(open(&keys, &zone, &name, &forge(&keys, &name, &long)).err(), Some(AppError::Damaged));
    let mut padded = vec![0; room];
    padded[..LENGTH].copy_from_slice(&(good.len() as u32).to_be_bytes());
    padded[LENGTH..LENGTH + good.len()].copy_from_slice(&good);
    assert!(open(&keys, &zone, &name, &forge(&keys, &name, &padded)).is_ok(), "the framing itself is right");
    padded[room - 1] = 1;
    assert_eq!(open(&keys, &zone, &name, &forge(&keys, &name, &padded)).err(), Some(AppError::Damaged));
}

#[test]
fn a_zone_header_with_a_newer_min_reader_stops_sending() {
    let keys = keys();
    assert_eq!((SYNC_FORMAT, MIN_READER), (1, 1));
    assert_eq!(may_send(None), Ok(()));
    assert_eq!(may_send(Some(&ZoneHeader::current())), Ok(()));
    let newer = ZoneHeader {
        sync_format: SYNC_FORMAT + 1,
        min_reader: SYNC_FORMAT + 1,
        extra: vec![(text("note"), text("from a newer build"))],
    };
    assert_eq!(may_send(Some(&newer)), Err(AppError::NewerVersion));
    // A newer build that still lets this one write.
    let compatible = ZoneHeader { sync_format: SYNC_FORMAT + 1, min_reader: SYNC_FORMAT, extra: vec![] };
    assert_eq!(may_send(Some(&compatible)), Ok(()));
    // The header is sealed like a record, and this build reads a newer one.
    let sealed = seal_header(&keys, &newer).unwrap();
    assert_eq!(sealed.name, keys.header_name());
    assert!(is_bucket(sealed.bytes.len()));
    let back = open_header(&keys, &sealed.zone, &sealed.name, &sealed.bytes).unwrap();
    assert_eq!(back, newer);
    assert_eq!(may_send(Some(&back)), Err(AppError::NewerVersion));
    // Neither opens as the other.
    assert_eq!(open(&keys, &sealed.zone, &sealed.name, &sealed.bytes).err(), Some(AppError::Damaged));
    let record = seal(&keys, &read(&fixture(), "setting", "theme")).unwrap();
    assert_eq!(open_header(&keys, &record.zone, &record.name, &record.bytes).err(), Some(AppError::Damaged));
    let mut changed = sealed.bytes.clone();
    changed[40] ^= 1;
    assert_eq!(open_header(&keys, &sealed.zone, &sealed.name, &changed).err(), Some(AppError::Damaged));
}

#[test]
fn debug_output_shows_no_values_or_labels() {
    let mut record = read(&fixture(), "customer", "c-fixture");
    record.label = Some("Edit Ada Lark".into());
    let shown = format!("{record:?} {:?}", seal(&keys(), &record).unwrap());
    for word in ["Ada", "Lark", "example.test", "555-0100", "Elm"] {
        assert!(!shown.contains(word), "{word} in {shown}");
    }
    assert!(shown.contains("customer") && shown.contains("c-fixture"));
}

// Golden fixtures. Each `format-N` folder holds records written by the build that wrote format N, and
// stays in the suite for good: every later build must still read them.

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sync-fixtures")
}

fn field_json(field: &Field) -> serde_json::Value {
    match field {
        Field::Null => serde_json::Value::Null,
        Field::Int(n) => json!({ "int": n }),
        Field::Real(n) => json!({ "real": n }),
        Field::Text(t) => json!({ "text": t }),
        Field::Bytes(b) => json!({ "bytes": hex::encode(b) }),
        Field::Other(v) => json!({ "cbor": hex::encode(cbor(v)) }),
    }
}

fn extra_json(extra: &[(Value, Value)]) -> serde_json::Value {
    if extra.is_empty() {
        serde_json::Value::Null
    } else {
        json!(hex::encode(cbor(&Value::Map(extra.to_vec()))))
    }
}

/// The fixture's expected reading, written out so that it doesn't depend on this build's encoder.
fn record_json(record: &Record) -> serde_json::Value {
    json!({
        "format": record.format,
        "table": record.table,
        "id": record.id,
        "values": record.values.iter().map(|(k, v)| (k.clone(), field_json(v))).collect::<serde_json::Map<_, _>>(),
        "clocks": record.clocks.iter().map(|(k, v)| (k.clone(), json!(v.encode()))).collect::<serde_json::Map<_, _>>(),
        "batch": record.batch,
        "label": record.label,
        "tombstone": record.tombstone.as_ref().map(|t| json!({
            "purged": t.purged.encode(),
            "base_trash": t.base_trash.map(|b| b.encode()),
            "passphrase": t.passphrase,
            "extra": extra_json(&t.extra),
        })),
        "extra": extra_json(&record.extra),
    })
}

fn header_json(header: &ZoneHeader) -> serde_json::Value {
    json!({ "sync_format": header.sync_format, "min_reader": header.min_reader, "extra": extra_json(&header.extra) })
}

/// The records of the current format's fixture: one per synced table with fixed clocks, a long one, a
/// tombstone, a known table with an unknown column, and an unknown table from a newer build.
fn golden_records() -> Vec<(String, Record)> {
    let db = fixture();
    let mut out = vec![];
    for (n, (table, id)) in ROWS.iter().enumerate() {
        let mut record = read(&db, table, id);
        let names: Vec<String> = record.clocks.keys().cloned().collect();
        for (k, name) in names.into_iter().enumerate() {
            record.clocks.insert(name, hlc((n * 100 + k) as u64));
        }
        out.push(((*table).to_owned(), record));
    }
    let mut long = read(&db, "customer", "c-fixture");
    long.id = "c-long".into();
    long.values.insert("id".into(), Field::Text("c-long".into()));
    long.values.insert("notes".into(), Field::Text("Notes from many calls. ".repeat(400)));
    long.clocks = BTreeMap::from([("notes".into(), hlc(7_000))]);
    out.push(("customer-long".into(), long));
    let mut tombstone = record("customer", "c-purged");
    tombstone.clocks = BTreeMap::from([(PURGED.into(), hlc(8_001)), ("trash".into(), hlc(8_000))]);
    tombstone.batch = Some("b-purge".into());
    tombstone.label = Some("Empty Trash".into());
    tombstone.tombstone =
        Some(Tombstone { purged: hlc(8_001), base_trash: Some(hlc(8_000)), passphrase: true, extra: vec![] });
    out.push(("tombstone".into(), tombstone));
    let mut column = read(&db, "setting", "theme");
    column.values.insert("scheme".into(), Field::Text("warm".into()));
    column.clocks = BTreeMap::from([("value".into(), hlc(9_000)), ("scheme".into(), hlc(9_001))]);
    out.push(("unknown-column".into(), column));
    let mut table = newer();
    table.format = SYNC_FORMAT;
    out.push(("unknown-table".into(), table));
    out
}

/// Writes the current format's fixtures. Run it once, when a new format is introduced:
/// `NURA_WRITE_FIXTURES=1 cargo test write_golden_fixtures -- --ignored`. It never replaces a folder that
/// exists, because older fixtures must not change.
#[test]
#[ignore]
fn write_golden_fixtures() {
    if std::env::var_os("NURA_WRITE_FIXTURES").is_none() {
        return;
    }
    let dir = fixtures().join(format!("format-{SYNC_FORMAT}"));
    assert!(!dir.exists(), "{} exists; fixtures of a released format never change", dir.display());
    fs::create_dir_all(&dir).unwrap();
    let keys = keys();
    let mut records = vec![];
    for (n, (file, record)) in golden_records().into_iter().enumerate() {
        let sealed = seal_with(&keys, &record, [n as u8 + 1; NONCE]).unwrap();
        let file = format!("{file}.bin");
        fs::write(dir.join(&file), &sealed.bytes).unwrap();
        records.push(
            json!({ "file": file, "zone": sealed.zone, "name": sealed.name, "expect": record_json(&record) }),
        );
    }
    let header = ZoneHeader::current();
    let sealed = seal_header_with(&keys, &header, [0xee; NONCE]).unwrap();
    fs::write(dir.join("header.bin"), &sealed.bytes).unwrap();
    let manifest = json!({
        "note": "Golden records of this sync format. Never edit or regenerate them; every later build must read them.",
        "format": SYNC_FORMAT,
        "vault_key": hex::encode([0x42; 32]),
        "vault_id": VAULT_ID,
        "generation": keys::FIRST_GENERATION,
        "records": records,
        "header": { "file": "header.bin", "zone": sealed.zone, "name": sealed.name, "expect": header_json(&header) },
    });
    fs::write(dir.join("manifest.json"), serde_json::to_string_pretty(&manifest).unwrap() + "\n").unwrap();
}

fn entry_bytes(dir: &Path, entry: &serde_json::Value) -> (Vec<u8>, String, String) {
    let file = entry["file"].as_str().unwrap();
    let bytes = fs::read(dir.join(file)).unwrap();
    (bytes, entry["zone"].as_str().unwrap().to_owned(), entry["name"].as_str().unwrap().to_owned())
}

#[test]
fn golden_fixtures_of_every_format_decode() {
    let mut formats = vec![];
    for dir in fs::read_dir(fixtures()).unwrap() {
        let dir = dir.unwrap().path();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let format = manifest["format"].as_u64().unwrap() as u8;
        let vault = Key::from_bytes(
            &hex::decode(manifest["vault_key"].as_str().unwrap()).unwrap().try_into().unwrap(),
        );
        let keys = SyncKeys::derive(
            &vault,
            manifest["vault_id"].as_str().unwrap(),
            manifest["generation"].as_u64().unwrap() as u32,
        );
        let entries = manifest["records"].as_array().unwrap();
        let mut tables = BTreeSet::new();
        for entry in entries {
            let (bytes, zone, name) = entry_bytes(&dir, entry);
            assert!(is_bucket(bytes.len()), "{}", entry["file"]);
            let record =
                open(&keys, &zone, &name, &bytes).unwrap_or_else(|e| panic!("{}: {e:?}", entry["file"]));
            assert_eq!(record_json(&record), entry["expect"], "{}", entry["file"]);
            tables.insert(record.table.clone());
            // This build writes its own format byte for byte as the fixture has it.
            if format == SYNC_FORMAT {
                let nonce: [u8; NONCE] = bytes[5..HEAD].try_into().unwrap();
                assert_eq!(seal_with(&keys, &record, nonce).unwrap().bytes, bytes, "{}", entry["file"]);
            }
        }
        if format == 1 {
            for table in ROWS.iter().map(|(t, _)| *t).filter(|t| !AFTER_FORMAT_1.contains(t)) {
                assert!(tables.contains(table), "format 1 has a {table} record");
            }
            assert!(tables.contains("reminder_rule"), "and one from an unknown table");
        }
        let header = &manifest["header"];
        let (bytes, zone, name) = entry_bytes(&dir, header);
        let read = open_header(&keys, &zone, &name, &bytes).unwrap();
        assert_eq!(header_json(&read), header["expect"]);
        assert_eq!(may_send(Some(&read)), Ok(()), "this build can send to a zone of format {format}");
        formats.push(format);
    }
    formats.sort();
    assert_eq!(formats, (1..=SYNC_FORMAT).collect::<Vec<_>>(), "a fixture folder for every format so far");
}
