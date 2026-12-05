//! The keyring: one record in the data zone, sealed under the record key like every row, that lists the
//! member devices and carries the passphrase wrap of the last passphrase change (spec, "Keyring").
//!
//! Each member has a random id (the device id its clocks carry), a name, a platform and the clock of the
//! last change to its entry. A removed device stays listed with `removed` set, so a removal syncs. The wrap
//! is the `kdf` and `passphrase` parts of `keys.json`, with the clock of the change that made it. Turning
//! sync on doesn't put a wrap in the keyring, so an old wrap, such as one in a restored backup, never goes
//! over a newer one. Merging keeps, for each entry and for the wrap, the one with the newer clock.
//!
//! The keyring lives in the vault (`sync_keyring`) and only member devices can open its record. Fields
//! that a newer build added are kept and written back unchanged.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    apply::Devices,
    folder::Folder,
    keys::{SyncKeys, Zone},
    outbox,
    record::{self, SYNC_FORMAT},
};
use crate::{
    error::{AppError, Result},
    vault::crypto::random,
};

/// `sync_keyring` holds this device's copy of the keyring and whether it waits to be sent. `sync_device`
/// holds the nonce that the Keychain copy on this device must match (`device`). Both are device-only and
/// only add to the schema.
pub const MIGRATION: &str = "
CREATE TABLE IF NOT EXISTS sync_keyring (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    doc TEXT NOT NULL,
    dirty INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE IF NOT EXISTS sync_device (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    nonce TEXT NOT NULL
) STRICT;";

/// One member device.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Member {
    pub name: String,
    /// `mac` or `ios`.
    pub platform: String,
    /// When it joined, as a clock.
    pub added: String,
    /// The clock of the last change to this entry.
    pub at: String,
    #[serde(default)]
    pub removed: bool,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// The passphrase wrap from `keys.json`, and the clock of the change that made it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Wrap {
    pub at: String,
    pub value: serde_json::Value,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Keyring {
    /// By device id, as 16 hex digits.
    #[serde(default)]
    pub members: BTreeMap<String, Member>,
    #[serde(default)]
    pub wrap: Option<Wrap>,
    /// Whether the iCloud recovery record is on (`recovery`), and the clock of the last change to that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Flag>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// A setting every member shares, with the clock of its last change.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Flag {
    pub on: bool,
    pub at: String,
}

/// The device this app runs on, as the keyring lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub name: String,
    pub platform: String,
}

impl Keyring {
    /// Both keyrings in one: for each member and for the wrap, the copy with the newer clock. Ties keep the
    /// larger copy as text, so every device picks the same one.
    pub fn merge(&self, other: &Keyring) -> Keyring {
        let mut out = self.clone();
        for (id, theirs) in &other.members {
            let newer = match out.members.get(id) {
                Some(ours) => later(&theirs.at, theirs, &ours.at, ours),
                None => true,
            };
            if newer {
                out.members.insert(id.clone(), theirs.clone());
            }
        }
        if let Some(theirs) = &other.wrap {
            let newer = match &out.wrap {
                Some(ours) => later(&theirs.at, theirs, &ours.at, ours),
                None => true,
            };
            if newer {
                out.wrap = Some(theirs.clone());
            }
        }
        if let Some(theirs) = &other.recovery {
            let newer = match &out.recovery {
                Some(ours) => later(&theirs.at, theirs, &ours.at, ours),
                None => true,
            };
            if newer {
                out.recovery = Some(theirs.clone());
            }
        }
        for (key, value) in &other.extra {
            out.extra.entry(key.clone()).or_insert_with(|| value.clone());
        }
        out
    }
}

fn later<T: Serialize>(at: &str, it: &T, other_at: &str, other: &T) -> bool {
    match at.cmp(other_at) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            serde_json::to_string(it).unwrap_or_default() > serde_json::to_string(other).unwrap_or_default()
        }
    }
}

/// This device's keyring and whether it waits to be sent.
pub fn load(db: &Connection) -> Result<(Keyring, bool)> {
    let found: Option<(String, bool)> = db
        .query_row("SELECT doc, dirty FROM sync_keyring WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    match found {
        Some((doc, dirty)) => Ok((serde_json::from_str(&doc).map_err(|_| AppError::Damaged)?, dirty)),
        None => Ok((Keyring::default(), false)),
    }
}

fn save(db: &Connection, keyring: &Keyring, dirty: bool) -> Result<()> {
    let doc = serde_json::to_string(keyring).map_err(|_| AppError::Storage)?;
    db.execute(
        "INSERT INTO sync_keyring (id, doc, dirty) VALUES (1, ?1, ?2)
         ON CONFLICT (id) DO UPDATE SET doc = excluded.doc, dirty = excluded.dirty",
        rusqlite::params![doc, dirty],
    )?;
    Ok(())
}

/// A new clock from this device.
fn now(db: &Connection) -> Result<String> {
    let at: String = db.query_row("SELECT nura_hlc()", [], |r| r.get(0))?;
    db.execute("UPDATE sync_meta SET hlc_last = nura_hlc_last() WHERE hlc_last < nura_hlc_last()", [])?;
    Ok(at)
}

fn this_device(db: &Connection) -> Result<String> {
    Ok(format!("{:016x}", super::device_id(db)?))
}

/// Lists this device in the keyring, if it isn't yet. A device someone removed stays removed.
pub fn enter(db: &Connection, me: impl FnOnce() -> Me) -> Result<()> {
    let (mut keyring, _) = load(db)?;
    let id = this_device(db)?;
    if keyring.members.contains_key(&id) {
        return Ok(());
    }
    let me = me();
    let at = now(db)?;
    keyring.members.insert(
        id,
        Member {
            name: me.name.chars().take(100).collect(),
            platform: me.platform.clone(),
            added: at.clone(),
            at,
            removed: false,
            extra: Default::default(),
        },
    );
    save(db, &keyring, true)
}

/// Takes a device off the list. This device can't remove itself.
pub fn remove(db: &Connection, id: &str) -> Result<()> {
    let (mut keyring, _) = load(db)?;
    if id == this_device(db)? {
        return Err(AppError::Invalid { field: "device", reason: crate::error::Reason::NotAllowed });
    }
    let at = now(db)?;
    let member = keyring.members.get_mut(id).ok_or(AppError::NotFound)?;
    if member.removed {
        return Ok(());
    }
    member.removed = true;
    member.at = at;
    save(db, &keyring, true)
}

/// Puts the wrap of a passphrase change in the keyring, when sync is on, so other devices take it.
pub fn note_wrap(db: &Connection, value: serde_json::Value) -> Result<()> {
    if !super::enabled(db)? {
        return Ok(());
    }
    let (mut keyring, _) = load(db)?;
    keyring.wrap = Some(Wrap { at: now(db)?, value });
    save(db, &keyring, true)
}

/// Notes that the recovery record was turned on or off here, so every member knows.
pub fn note_recovery(db: &Connection, on: bool) -> Result<()> {
    let (mut keyring, _) = load(db)?;
    keyring.recovery = Some(Flag { on, at: now(db)? });
    save(db, &keyring, true)
}

/// Whether the recovery record is on, as the keyring says.
pub fn recovery(db: &Connection) -> Result<bool> {
    Ok(load(db)?.0.recovery.is_some_and(|f| f.on))
}

/// Merges a keyring that came from iCloud. Returns the wrap to take into `keys.json` when the merge
/// brought a newer one. The merged copy goes back to iCloud when it holds more than the one that came.
pub fn receive(db: &Connection, theirs: &Keyring) -> Result<Option<Wrap>> {
    // This device's next clock comes after the ones it saw, so a removal made here after a device joined
    // wins over that device's entry. A clock more than a day ahead is not taken (spec, "Clock skew").
    let limit = super::hlc::wall_ms().saturating_add(super::apply::PARK_AHEAD_MS);
    let clocks = theirs
        .members
        .values()
        .map(|m| m.at.as_str())
        .chain(theirs.wrap.iter().map(|w| w.at.as_str()))
        .chain(theirs.recovery.iter().map(|f| f.at.as_str()));
    for at in clocks {
        if super::hlc::Hlc::parse(at).is_some_and(|h| h.ms <= limit) {
            db.query_row("SELECT nura_hlc_observe(?1)", [at], |_| Ok(()))?;
        }
    }
    let (ours, dirty) = load(db)?;
    let merged = ours.merge(theirs);
    let send = dirty || merged != *theirs;
    if merged != ours || send != dirty {
        save(db, &merged, send)?;
    }
    Ok(if merged.wrap != ours.wrap { merged.wrap.clone() } else { None })
}

/// Seals the keyring into the outbox when it changed here. Returns whether it did.
pub fn flush(folder: &Folder, db: &Connection, keys: &SyncKeys) -> Result<bool> {
    let (keyring, dirty) = load(db)?;
    if !dirty {
        return Ok(false);
    }
    let sealed = seal(keys, &keyring)?;
    outbox::put(folder, &sealed.0, &sealed.1)?;
    db.execute(
        "UPDATE sync_keyring SET dirty = 0 WHERE id = 1 AND doc = ?1",
        [serde_json::to_string(&keyring).map_err(|_| AppError::Storage)?],
    )?;
    Ok(true)
}

/// The keyring's record name and sealed bytes.
pub fn seal(keys: &SyncKeys, keyring: &Keyring) -> Result<(String, Vec<u8>)> {
    let zone = keys.zone_name(Zone::Data);
    let name = keys.keyring_name();
    let text = Zeroizing::new(serde_json::to_vec(keyring).map_err(|_| AppError::Storage)?);
    let bytes = record::seal_bytes(keys, &zone, &name, SYNC_FORMAT, &text, random())?;
    Ok((name, bytes))
}

/// Opens the keyring record. Fails like any record that was changed or belongs elsewhere.
pub fn open(keys: &SyncKeys, zone: &str, name: &str, bytes: &[u8]) -> Result<Keyring> {
    if name != keys.keyring_name() {
        return Err(AppError::Damaged);
    }
    let (_, text) = record::open_bytes(keys, zone, name, bytes)?;
    serde_json::from_slice(&text).map_err(|_| AppError::Damaged)
}

/// Device names by device id, for "From <device name>" receipts. Removed devices keep their names.
pub fn devices(db: &Connection) -> Result<Devices> {
    let (keyring, _) = load(db)?;
    Ok(keyring
        .members
        .into_iter()
        .filter_map(|(id, m)| Some((u64::from_str_radix(&id, 16).ok()?, m.name)))
        .collect())
}

/// A member device as Settings lists it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub platform: String,
    /// When it joined, in seconds since 1970.
    pub added: i64,
    pub this: bool,
}

/// The devices that weren't removed, oldest first.
pub fn list(db: &Connection) -> Result<Vec<Listed>> {
    let (keyring, _) = load(db)?;
    let me = this_device(db)?;
    // Sorted by the whole join stamp: two devices that join within one second still keep their order.
    let mut members: Vec<_> = keyring
        .members
        .into_iter()
        .filter(|(_, m)| !m.removed)
        .map(|(id, m)| (super::hlc::Hlc::parse(&m.added), id, m))
        .collect();
    members.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(members
        .into_iter()
        .map(|(clock, id, m)| Listed {
            this: id == me,
            added: clock.map_or(0, |h| (h.ms / 1000) as i64),
            id,
            name: m.name,
            platform: m.platform,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::fake_cloud::shared_keys;

    fn me(name: &str) -> Me {
        Me { name: name.into(), platform: "mac".into() }
    }

    fn device(enabled: bool) -> Connection {
        let mut db = crate::vault::db::memory();
        if enabled {
            crate::sync::enable(&mut db).unwrap();
        }
        db
    }

    #[test]
    fn members_and_the_wrap_merge_by_clock_in_any_order() {
        let (a, b) = (device(true), device(true));
        enter(&a, || me("Studio")).unwrap();
        enter(&b, || me("Laptop")).unwrap();
        note_wrap(&a, serde_json::json!({ "kdf": "one" })).unwrap();
        let (ka, _) = load(&a).unwrap();
        let (kb, _) = load(&b).unwrap();
        assert_eq!(ka.merge(&kb), kb.merge(&ka));
        assert_eq!(ka.merge(&kb).merge(&kb), ka.merge(&kb), "merging twice changes nothing");
        // B takes A's keyring: it gains A and the wrap, and sends the merge back since it holds B too.
        assert_eq!(receive(&b, &ka).unwrap().unwrap().value, serde_json::json!({ "kdf": "one" }));
        let (merged, dirty) = load(&b).unwrap();
        assert!(dirty && merged.members.len() == 2);
        assert_eq!(receive(&b, &merged).unwrap(), None, "the same keyring again brings nothing");
        // A later wrap from B wins on A.
        note_wrap(&b, serde_json::json!({ "kdf": "two" })).unwrap();
        let (kb, _) = load(&b).unwrap();
        assert_eq!(receive(&a, &kb).unwrap().unwrap().value, serde_json::json!({ "kdf": "two" }));
        // And an older one doesn't come back.
        assert_eq!(receive(&a, &ka).unwrap(), None);
        assert_eq!(load(&a).unwrap().0.wrap.unwrap().value, serde_json::json!({ "kdf": "two" }));
    }

    #[test]
    fn a_removal_syncs_and_this_device_cant_remove_itself() {
        let (a, b) = (device(true), device(true));
        enter(&a, || me("Studio")).unwrap();
        enter(&b, || me("Laptop")).unwrap();
        receive(&a, &load(&b).unwrap().0).unwrap();
        let b_id = this_device(&b).unwrap();
        assert_eq!(list(&a).unwrap().len(), 2);
        assert!(remove(&a, &this_device(&a).unwrap()).is_err());
        assert_eq!(remove(&a, "0000000000000000"), Err(AppError::NotFound));
        remove(&a, &b_id).unwrap();
        let listed = list(&a).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].this && listed[0].name == "Studio");
        receive(&b, &load(&a).unwrap().0).unwrap();
        assert!(load(&b).unwrap().0.members[&b_id].removed);
        // Entering again doesn't undo a removal.
        enter(&b, || me("Laptop")).unwrap();
        assert!(load(&b).unwrap().0.members[&b_id].removed);
        assert_eq!(devices(&b).unwrap().get(&u64::from_str_radix(&b_id, 16).unwrap()).unwrap(), "Laptop");
    }

    #[test]
    fn a_wrap_needs_sync_on_and_unknown_fields_survive_a_round_trip() {
        let off = device(false);
        note_wrap(&off, serde_json::json!({})).unwrap();
        assert_eq!(load(&off).unwrap(), (Keyring::default(), false));
        let identity = shared_keys();
        let keys = SyncKeys::derive(&identity.0, &identity.1, 1);
        let text = r#"{"members":{"00000000000000aa":{"name":"Pad","platform":"ios","added":"x","at":"x","later":1}},"next":[1]}"#;
        let keyring: Keyring = serde_json::from_str(text).unwrap();
        let (name, bytes) = seal(&keys, &keyring).unwrap();
        assert!(record::is_bucket(bytes.len()));
        let zone = keys.zone_name(Zone::Data);
        let back = open(&keys, &zone, &name, &bytes).unwrap();
        assert_eq!(back, keyring);
        let again = serde_json::to_value(&back).unwrap();
        assert_eq!(again["next"], serde_json::json!([1]));
        assert_eq!(again["members"]["00000000000000aa"]["later"], 1);
        assert!(open(&keys, &zone, &keys.header_name(), &bytes).is_err());
        let other = SyncKeys::derive(&identity.0, "another vault", 1);
        assert!(open(&other, &other.zone_name(Zone::Data), &other.keyring_name(), &bytes).is_err());
    }
}
