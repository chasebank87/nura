//! SSN and Medicare ID. Values are sealed on write and opened one at a time after a fresh check.

use std::sync::atomic::Ordering;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{Batch, Receipt, Row, live, rows};
use crate::{
    app::{App, Shared, blocking},
    error::{AppError, Reason, Result, invalid},
    vault::{crypto::Key, seal::Sealer},
};

/// Undo works on JSON images, which never hold protected values. This keeps the sealed bytes of one
/// action beside them, and puts them back when `records::undo` marks that action undone.
pub const MIGRATION: &str = "CREATE TABLE protected_undo (
    batch TEXT NOT NULL, customer_id TEXT NOT NULL REFERENCES customer ON DELETE CASCADE, field TEXT NOT NULL,
    before_sealed BLOB, before_last4 TEXT, before_tag BLOB, after_sealed BLOB,
    PRIMARY KEY (batch, customer_id, field)
) STRICT;
CREATE INDEX protected_match ON protected (field, match_tag);
CREATE TRIGGER protected_undo_apply AFTER UPDATE OF undone ON change
    WHEN NEW.undone = 1 AND OLD.undone = 0 AND EXISTS (SELECT 1 FROM protected_undo WHERE batch = NEW.batch)
BEGIN
    SELECT RAISE(ABORT, 'changed later') WHERE EXISTS (
        SELECT 1 FROM protected_undo u LEFT JOIN protected p ON p.customer_id = u.customer_id AND p.field = u.field
        WHERE u.batch = NEW.batch AND p.sealed IS NOT u.after_sealed);
    DELETE FROM protected WHERE (customer_id, field) IN (SELECT customer_id, field FROM protected_undo WHERE batch = NEW.batch);
    INSERT INTO protected (customer_id, field, sealed, last4, match_tag)
        SELECT customer_id, field, before_sealed, before_last4, before_tag FROM protected_undo
        WHERE batch = NEW.batch AND before_sealed IS NOT NULL;
    DELETE FROM protected_undo WHERE batch = NEW.batch;
END;
CREATE TRIGGER protected_undo_forget AFTER UPDATE OF after ON change
    WHEN NEW.after IS NULL AND OLD.after IS NOT NULL
BEGIN
    DELETE FROM protected_undo WHERE batch = NEW.batch;
END;";

// SAFETY: these match swift/macos/Customers.swift and swift/ios/Customers.swift. Swift copies the bytes before returning.
unsafe extern "C" {
    fn ns_clipboard_put(bytes: *const u8, len: isize) -> bool;
    fn ns_customers_lock();
}

/// Clears a protected value the app put on the clipboard. Call it on every lock and on quit.
pub fn on_lock() {
    unsafe { ns_customers_lock() }
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Ssn,
    MedicareId,
}

pub const FIELDS: [Field; 2] = [Field::Ssn, Field::MedicareId];

impl Field {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ssn => "ssn",
            Self::MedicareId => "medicare_id",
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::Ssn => "show a Social Security number",
            Self::MedicareId => "show a Medicare ID",
        }
    }
}

/// Removes separators, so the same value always gives the same match tag.
pub fn normal(value: &str) -> Zeroizing<String> {
    Zeroizing::new(
        value.chars().filter(|c| !c.is_whitespace() && *c != '-').flat_map(char::to_uppercase).collect(),
    )
}

fn valid_ssn(v: &str) -> bool {
    v.len() == 9
        && v.bytes().all(|b| b.is_ascii_digit())
        && !matches!(&v[..3], "000" | "666")
        && !v.starts_with('9')
        && &v[3..5] != "00"
        && &v[5..] != "0000"
}

/// The 11 positions of a Medicare Beneficiary Identifier. It never uses S, L, O, I, B or Z.
fn valid_medicare(v: &str) -> bool {
    let letter = |b: u8| b.is_ascii_uppercase() && !b"SLOIBZ".contains(&b);
    v.len() == 11
        && v.bytes().enumerate().all(|(i, b)| match i {
            0 => (b'1'..=b'9').contains(&b),
            1 | 4 | 7 | 8 => letter(b),
            2 | 5 => letter(b) || b.is_ascii_digit(),
            _ => b.is_ascii_digit(),
        })
}

pub fn parse(field: Field, value: &str) -> Result<Zeroizing<String>> {
    let value = normal(value);
    let ok = match field {
        Field::Ssn => valid_ssn(&value),
        Field::MedicareId => valid_medicare(&value),
    };
    if ok { Ok(value) } else { invalid(field.name(), Reason::Format) }
}

/// Writes or clears one value inside a larger action. It does not validate, so callers pass
/// the result of `parse` or a value that was stored already.
pub fn put(batch: &Batch, sealer: &Sealer, customer: &str, field: Field, value: Option<&str>) -> Result<()> {
    let image = live(&batch.tx, "customer", customer)?;
    let tx = &batch.tx;
    let (before, tag, last4): (Option<Vec<u8>>, Option<Vec<u8>>, Option<String>) = tx
        .query_row(
            "SELECT sealed, match_tag, last4 FROM protected WHERE customer_id = ?1 AND field = ?2",
            params![customer, field.name()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .unwrap_or_default();
    let after = match value.map(normal) {
        Some(value) => {
            let new_tag = sealer.match_tag(field.name(), &value);
            if tag.as_ref() == Some(&new_tag) {
                return Ok(());
            }
            let count = value.chars().count();
            // Four characters of a short value would give most of it away.
            let end: String =
                if count >= 8 { value.chars().skip(count - 4).collect() } else { String::new() };
            let sealed = sealer.seal(customer, field.name(), &value)?;
            tx.execute(
                "INSERT INTO protected (customer_id, field, sealed, last4, match_tag) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (customer_id, field) DO UPDATE SET sealed = excluded.sealed, last4 = excluded.last4, match_tag = excluded.match_tag",
                params![customer, field.name(), sealed, end, new_tag],
            )?;
            Some(sealed)
        }
        None if before.is_none() => return Ok(()),
        None => {
            tx.execute(
                "DELETE FROM protected WHERE customer_id = ?1 AND field = ?2",
                params![customer, field.name()],
            )?;
            None
        }
    };
    tx.execute(
        "INSERT INTO protected_undo VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT DO UPDATE SET after_sealed = excluded.after_sealed",
        params![batch.id, customer, field.name(), before, last4, tag, after],
    )?;
    // History names the field and holds neither value.
    let json = serde_json::to_string(&image).map_err(|_| AppError::Storage)?;
    tx.execute(
        "INSERT INTO change (batch, at, label, tbl, row_id, action, fields, before, after)
         VALUES (?1, ?2, ?3, 'customer', ?4, 'update', ?5, ?6, ?6)",
        params![batch.id, batch.now, batch.label, customer, format!("[\"{}\"]", field.name()), json],
    )?;
    Ok(())
}

pub fn save(
    db: &mut Connection,
    sealer: &Sealer,
    customer: &str,
    field: Field,
    value: Option<&str>,
) -> Result<Receipt> {
    let value = value.map(|v| parse(field, v)).transpose()?;
    live(db, "customer", customer)?;
    let batch =
        Batch::begin(db, if value.is_some() { "Change protected field" } else { "Clear protected field" })?;
    put(&batch, sealer, customer, field, value.as_ref().map(|v| v.as_str()))?;
    batch.commit(Some(customer.to_owned()))
}

/// Other live customers with the same value.
pub fn matches(
    db: &Connection,
    sealer: &Sealer,
    customer: &str,
    field: Field,
    value: &str,
) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT c.id, c.name FROM protected p JOIN customer c ON c.id = p.customer_id
         WHERE p.field = ?1 AND p.match_tag = ?2 AND c.id <> ?3 AND c.deleted_at IS NULL ORDER BY c.name",
        params![field.name(), sealer.match_tag(field.name(), &normal(value)), customer],
    )
}

pub fn open(
    db: &Connection,
    sealer: &Sealer,
    key: &Key,
    customer: &str,
    field: Field,
) -> Result<Zeroizing<String>> {
    live(db, "customer", customer)?;
    let sealed: Vec<u8> = db
        .query_row(
            "SELECT sealed FROM protected WHERE customer_id = ?1 AND field = ?2",
            params![customer, field.name()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(AppError::NotFound)?;
    sealer.open(key, customer, field.name(), &sealed)
}

/// Runs a fresh check and returns the field key for one use. Without a passphrase it asks for a fingerprint.
pub fn release(shared: &Shared, epoch: u64, passphrase: Option<&str>, reason: &str) -> Result<Key> {
    let key = match passphrase {
        Some(passphrase) => shared.vault().field_from_passphrase(passphrase)?,
        None => {
            let request = {
                let vault = shared.vault();
                vault.require_open()?;
                vault.touch_request()?
            };
            // The vault is not held while macOS waits for a finger.
            shared.remember_stale(request.release_field(reason))?
        }
    };
    if shared.epoch.load(Ordering::SeqCst) != epoch {
        return Err(AppError::Locked);
    }
    shared.vault().check_field_key(&key)?;
    Ok(key)
}

#[tauri::command]
pub async fn protected_reveal(
    shared: App<'_>,
    customer: String,
    field: Field,
    passphrase: Option<String>,
) -> Result<String> {
    let passphrase = passphrase.map(Zeroizing::new);
    blocking(&shared, move |s, epoch| {
        live(s.vault().require_open()?, "customer", &customer)?;
        let key = release(s, epoch, passphrase.as_ref().map(|p| p.as_str()), field.reason())?;
        let vault = s.vault();
        let value = open(vault.require_open()?, &vault.sealer()?, &key, &customer, field)?;
        if s.epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Locked);
        }
        Ok(value.as_str().to_owned())
    })
    .await
}

/// Copies a revealed value to this Mac's clipboard. It clears after 30 seconds if it is still there.
#[tauri::command]
pub async fn protected_copy(shared: App<'_>, value: String) -> Result<()> {
    let value = Zeroizing::new(value);
    blocking(&shared, move |s, epoch| {
        let vault = s.vault();
        vault.require_open()?;
        // Holding the vault here keeps a lock from finishing before the value can be cleared.
        if s.epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Locked);
        }
        if unsafe { ns_clipboard_put(value.as_ptr(), value.len() as isize) } {
            Ok(())
        } else {
            Err(AppError::Storage)
        }
    })
    .await
}

#[tauri::command]
pub async fn protected_save(
    shared: App<'_>,
    customer: String,
    field: Field,
    value: Option<String>,
) -> Result<Receipt> {
    let value = value.map(Zeroizing::new);
    blocking(&shared, move |s, _| {
        let mut vault = s.vault();
        let sealer = vault.sealer()?;
        save(vault.require_open_mut()?, &sealer, &customer, field, value.as_ref().map(|v| v.as_str()))
    })
    .await
}

#[tauri::command]
pub async fn protected_matches(
    shared: App<'_>,
    customer: String,
    field: Field,
    value: String,
) -> Result<Vec<Row>> {
    let value = Zeroizing::new(value);
    blocking(&shared, move |s, _| {
        let vault = s.vault();
        let parsed = parse(field, &value)?;
        matches(vault.require_open()?, &vault.sealer()?, &customer, field, &parsed)
    })
    .await
}

#[cfg(test)]
pub fn stored(db: &Connection, customer: &str, field: Field) -> Option<String> {
    db.query_row(
        "SELECT last4 FROM protected WHERE customer_id = ?1 AND field = ?2",
        params![customer, field.name()],
        |r| r.get(0),
    )
    .optional()
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{customers, forget_images, undo},
        row,
        vault::{db::memory, seal::test_sealer},
    };

    const SSN: &str = "123-45-6789";
    const MBI: &str = "1EG4-TE5-MK73";

    fn add(db: &mut Connection, name: &str) -> String {
        customers::save(db, None, row! { "name" => name }, None, None).unwrap().id.unwrap()
    }

    #[test]
    fn malformed_values_are_refused_and_nothing_is_saved() {
        let mut db = memory();
        let (sealer, _) = test_sealer();
        let id = add(&mut db, "Ann");
        for (field, bad) in [
            (Field::Ssn, "12345678"),
            (Field::Ssn, "000-12-3456"),
            (Field::Ssn, "666123456"),
            (Field::Ssn, "900123456"),
            (Field::Ssn, "123006789"),
            (Field::Ssn, "123450000"),
            (Field::Ssn, "12345678é"),
            (Field::MedicareId, "1EG4TE5MK7"),
            (Field::MedicareId, "0EG4TE5MK73"),
            (Field::MedicareId, "1SG4TE5MK73"),
            (Field::MedicareId, "1EG4TE5MKA3"),
        ] {
            let error = save(&mut db, &sealer, &id, field, Some(bad)).unwrap_err();
            assert_eq!(error, AppError::Invalid { field: field.name(), reason: Reason::Format });
        }
        assert_eq!(stored(&db, &id, Field::Ssn), None);
        save(&mut db, &sealer, &id, Field::MedicareId, Some(" 1eg4-te5-mk73 ")).unwrap();
        assert_eq!(stored(&db, &id, Field::MedicareId).as_deref(), Some("MK73"));
    }

    #[test]
    fn value_opens_with_the_key_and_detail_shows_only_the_last_four() {
        let mut db = memory();
        let (sealer, key) = test_sealer();
        let id = add(&mut db, "Ann");
        save(&mut db, &sealer, &id, Field::Ssn, Some(SSN)).unwrap();
        save(&mut db, &sealer, &id, Field::MedicareId, Some(MBI)).unwrap();
        assert_eq!(open(&db, &sealer, &key, &id, Field::Ssn).unwrap().as_str(), "123456789");
        assert_eq!(open(&db, &sealer, &Key::random(), &id, Field::Ssn).err(), Some(AppError::Damaged));
        let detail = serde_json::to_string(&customers::get(&db, &id).unwrap()).unwrap();
        assert!(detail.contains("6789") && !detail.contains("123456789") && !detail.contains("1EG4"));
        // Another customer's row can't borrow the sealed bytes.
        let other = add(&mut db, "Bea");
        db.execute("UPDATE protected SET customer_id = ?1 WHERE field = 'ssn'", [&other]).unwrap();
        assert_eq!(open(&db, &sealer, &key, &other, Field::Ssn).err(), Some(AppError::Damaged));
    }

    #[test]
    fn history_names_the_field_and_holds_neither_value() {
        let mut db = memory();
        let (sealer, _) = test_sealer();
        let id = add(&mut db, "Ann");
        save(&mut db, &sealer, &id, Field::Ssn, Some(SSN)).unwrap();
        save(&mut db, &sealer, &id, Field::Ssn, Some("123-45-6780")).unwrap();
        let all =
            rows(&db, "SELECT fields, before, after FROM change WHERE fields LIKE '%ssn%'", []).unwrap();
        assert_eq!(all.len(), 2);
        let text = serde_json::to_string(&all).unwrap();
        assert!(!text.contains("6789") && !text.contains("6780"));
    }

    #[test]
    fn undo_restores_sealed_values_in_turn_and_refuses_after_a_later_change() {
        let mut db = memory();
        let (sealer, key) = test_sealer();
        let id = add(&mut db, "Ann");
        let first = save(&mut db, &sealer, &id, Field::Ssn, Some(SSN)).unwrap().batch;
        let second = save(&mut db, &sealer, &id, Field::Ssn, Some("123-45-6780")).unwrap().batch;
        assert_eq!(undo(&mut db, &first), Err(AppError::Conflict));
        let third = save(&mut db, &sealer, &id, Field::Ssn, None).unwrap().batch;
        assert_eq!(stored(&db, &id, Field::Ssn), None);
        undo(&mut db, &third).unwrap();
        undo(&mut db, &second).unwrap();
        assert_eq!(open(&db, &sealer, &key, &id, Field::Ssn).unwrap().as_str(), "123456789");
        undo(&mut db, &first).unwrap();
        assert_eq!(stored(&db, &id, Field::Ssn), None);
    }

    #[test]
    fn sealed_undo_bytes_go_away_at_the_next_unlock() {
        let mut db = memory();
        let (sealer, _) = test_sealer();
        let id = add(&mut db, "Ann");
        save(&mut db, &sealer, &id, Field::Ssn, Some(SSN)).unwrap();
        forget_images(&db).unwrap();
        assert_eq!(crate::records::count(&db, "SELECT count(*) FROM protected_undo", []).unwrap(), 0);
        assert!(stored(&db, &id, Field::Ssn).is_some());
    }

    #[test]
    fn editing_other_fields_leaves_protected_values_alone() {
        let mut db = memory();
        let (sealer, key) = test_sealer();
        let id = add(&mut db, "Ann");
        save(&mut db, &sealer, &id, Field::Ssn, Some(SSN)).unwrap();
        customers::save(&mut db, Some(id.clone()), row! { "phone" => "555-010-0100" }, Some(1), None)
            .unwrap();
        assert_eq!(open(&db, &sealer, &key, &id, Field::Ssn).unwrap().as_str(), "123456789");
        assert!(customers::save(&mut db, Some(id), row! { "ssn" => SSN }, None, None).is_err());
    }

    #[test]
    fn same_medicare_id_is_found_without_opening_it() {
        let mut db = memory();
        let (sealer, _) = test_sealer();
        let (a, b) = (add(&mut db, "Ann"), add(&mut db, "Bea"));
        save(&mut db, &sealer, &a, Field::MedicareId, Some(MBI)).unwrap();
        let found = matches(&db, &sealer, &b, Field::MedicareId, "1eg4te5mk73").unwrap();
        assert_eq!(found[0]["name"], "Ann");
        assert!(matches(&db, &sealer, &a, Field::MedicareId, MBI).unwrap().is_empty());
        customers::delete(&mut db, &a).unwrap();
        assert!(matches(&db, &sealer, &b, Field::MedicareId, MBI).unwrap().is_empty());
    }

    #[test]
    fn purging_a_customer_removes_the_sealed_value() {
        let mut db = memory();
        let (sealer, _) = test_sealer();
        let id = add(&mut db, "Ann");
        save(&mut db, &sealer, &id, Field::Ssn, Some(SSN)).unwrap();
        let batch = customers::delete(&mut db, &id).unwrap().batch;
        crate::records::purge(&mut db, &batch).unwrap();
        assert_eq!(stored(&db, &id, Field::Ssn), None);
    }
}
