//! Resetting the encryption keys, on sync's side (spec, "Re-keying", owner decision 13).
//!
//! The device that resets the keys:
//! 1. Builds the vault under a new vault key and field key, generation G+1 (`vault::rekey`).
//! 2. Claims the reset with the re-key record: the new identity and the new vault key, sealed under the
//!    old record key, in the keys zone under `HMAC(old name key, "rekey")`. Only one reset of a generation
//!    can claim it, and a device offline at this point can't reset the keys at all.
//! 3. Commits the vault, points the transport at the zones of G+1 and sends every row and every file there.
//! 4. Once everything is up, deletes the zones of G. The re-key record stays for a day, then goes.
//!
//! Every other device sees its zone deleted. It looks for the re-key record under its own keys: found and
//! not expired, it takes the new keys without asking (`follow`), sends everything it holds to the new
//! zones and fetches the rest. Not found, it stops syncing and shows "Pair this device again".
//!
//! The re-key record is best effort. Any device that holds the old keys and can reach the iCloud account
//! within the day can read it. Removing a lost device from the Apple Account is the real revocation.

use std::{fs, path::PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use super::{
    folder::{self, Config, Folder},
    keys::{SyncKeys, Zone},
    outbox,
    record::{self, SYNC_FORMAT, ZoneHeader},
    restore,
    worker::Link,
};
use crate::{
    error::{AppError, Result},
    vault::{Vault, crypto::Key},
};

/// How long the re-key record stays in iCloud. A device that doesn't connect in this time pairs again.
pub const LIFETIME_MS: u64 = 24 * 60 * 60 * 1000;
/// The reset this device made and what is left of it, in `sync/`.
const PLAN: &str = "rekey.json";
/// A zone of this device's generation was deleted, in `sync/`: `data` or `blob`.
const GONE: &str = "zone-gone";

/// The zone that holds key records: re-key records and the iCloud recovery record. Every device of one
/// Apple Account uses the same one, and its name says nothing about the vault.
pub fn zone() -> String {
    hex::encode(Sha256::digest(b"nura/keys/zone/v1"))
}

/// The keys zone in the user's private iCloud database, and the deletion of a whole zone.
pub trait KeyCloud {
    /// Saves a new record. `false` when a record already has that name.
    fn put(&self, name: &str, bytes: &[u8]) -> Result<bool>;
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>>;
    /// Saves a record over whatever has that name.
    fn set(&self, name: &str, bytes: &[u8]) -> Result<()>;
    /// Removes a record that may already be gone.
    fn delete(&self, name: &str) -> Result<()>;
    /// Removes a zone of the private database with everything in it. A zone that is gone counts as done.
    fn delete_zone(&self, zone: &str) -> Result<()>;
    /// Whether a zone of the private database is there.
    fn zone_exists(&self, zone: &str) -> Result<bool>;
}

/// What the re-key record holds. Never logged: it carries a vault key.
#[derive(Serialize, Deserialize)]
pub struct Moved {
    pub generation: u32,
    /// The new `keys.json` without Touch ID. Passphrase-wrapped like every copy of it.
    pub identity: serde_json::Value,
    /// The new vault key as hex, so a device that follows needs no passphrase to keep syncing.
    vault_key: String,
    /// The device id of the device that reset the keys.
    pub by: String,
    /// When the record stops counting, in milliseconds since 1970.
    pub expires_ms: u64,
}

impl Drop for Moved {
    fn drop(&mut self) {
        self.vault_key.zeroize();
    }
}

impl Moved {
    fn key(&self) -> Result<Key> {
        let bytes = Zeroizing::new(hex::decode(&self.vault_key).map_err(|_| AppError::Damaged)?);
        let bytes: &[u8; 32] = bytes.as_slice().try_into().map_err(|_| AppError::Damaged)?;
        Ok(Key::from_bytes(bytes))
    }
}

/// Seals the re-key record under the old keys. Returns its name and bytes.
fn seal(old: &SyncKeys, moved: &Moved) -> Result<(String, Vec<u8>)> {
    let name = old.rekey_name();
    let text = Zeroizing::new(serde_json::to_vec(moved).map_err(|_| AppError::Storage)?);
    let bytes = record::seal_bytes(old, &zone(), &name, SYNC_FORMAT, &text, crate::vault::crypto::random())?;
    Ok((name, bytes))
}

fn open(old: &SyncKeys, bytes: &[u8]) -> Result<Moved> {
    let (_, text) = record::open_bytes(old, &zone(), &old.rekey_name(), bytes)?;
    serde_json::from_slice(&text).map_err(|_| AppError::Damaged)
}

/// What a committed reset does to the sync folder: the zones of the new generation, its zone header, and
/// for the device that reset the keys, the old zones to delete once everything is up. Names and sealed
/// bytes only, so it can wait in `ready.json` while the vault is closed.
#[serde_as]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub config: Config,
    pub header_name: String,
    #[serde_as(as = "Base64")]
    pub header: Vec<u8>,
    pub retire: Option<Retire>,
}

/// The old generation, on the device that reset the keys.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Retire {
    pub old_data: String,
    pub old_blob: String,
    /// The re-key record's name in the keys zone.
    pub record: String,
    pub expires_ms: u64,
    pub stage: Stage,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Every row and file goes to the new zones.
    Upload,
    /// Everything is up. The old zones go next.
    Delete,
    /// The old zones are gone. The re-key record goes once it expires.
    Done,
}

/// Points the sync folder at the new zones: everything from the old generation goes, the header waits in
/// the outbox, and the device that reset the keys remembers what to retire. A crash in the middle runs
/// this again from the start.
pub fn switch(folder: &Folder, switch: &Switch) -> Result<()> {
    folder.reset()?;
    folder.save_config(&switch.config)?;
    outbox::put(folder, &switch.header_name, &switch.header)?;
    if let Some(retire) = &switch.retire {
        save_plan(folder, retire)?;
    }
    Ok(())
}

fn plan_path(folder: &Folder) -> PathBuf {
    folder.root().join(PLAN)
}

/// The reset this device made, while any of it is left.
pub fn plan(folder: &Folder) -> Option<Retire> {
    serde_json::from_slice(&fs::read(plan_path(folder)).ok()?).ok()
}

fn save_plan(folder: &Folder, retire: &Retire) -> Result<()> {
    let text = serde_json::to_vec(retire).map_err(|_| AppError::Storage)?;
    folder::write(&plan_path(folder), &text, true)
}

/// Notes that a zone of this device's generation was deleted, from Swift. Touches the folder only.
pub fn note_gone(folder: &Folder, blob: bool) {
    let path = folder.root().join(GONE);
    // A deleted data zone outranks a deleted blob zone.
    if blob && fs::read(&path).is_ok_and(|t| t == b"data") {
        return;
    }
    let _ = folder::write(&path, if blob { b"blob" } else { b"data" }, true);
}

/// Which zone was noted gone, if any: `Some(true)` for the blob zone alone.
fn gone(folder: &Folder) -> Option<bool> {
    fs::read(folder.root().join(GONE)).ok().map(|t| t == b"blob")
}

fn clear_gone(folder: &Folder) {
    let _ = folder::remove(&folder.root().join(GONE));
}

/// Whether `pass` has something to do now. Cheap, so the worker asks on every round.
pub fn due(folder: &Folder, now_ms: u64) -> bool {
    gone(folder).is_some()
        || plan(folder)
            .is_some_and(|p| p.stage == Stage::Delete || (p.stage == Stage::Done && now_ms >= p.expires_ms))
}

/// Resets the encryption keys on this device, from Settings, after the passphrase. Needs sync on and every
/// document here, since the old blob zone goes. The vault is open under the new keys afterwards, and the
/// returned zones are the ones to start the transport on.
pub fn reset(
    vault: &mut Vault,
    link: &Link,
    cloud: &dyn KeyCloud,
    passphrase: &str,
    now_ms: u64,
) -> Result<Config> {
    let (old, device) = {
        let db = vault.require_open()?;
        if !super::enabled(db)? || !link.on() {
            return Err(AppError::KeyReset { problem: "off" });
        }
        // New zones get this build's header. A build that a newer one stopped from sending would put a lower
        // `min_reader` there and send into them, so it is updated first (ticket 20).
        if link.blocked() {
            return Err(AppError::KeyReset { problem: "update" });
        }
        let running = plan(&link.folder).is_some_and(|p| p.stage != Stage::Done);
        if running || restore::pending(&link.folder) || restore::active(db)?.is_some() {
            return Err(AppError::KeyReset { problem: "busy" });
        }
        if super::blobs::not_here(db)? > 0 {
            return Err(AppError::KeyReset { problem: "files" });
        }
        (vault.current_sync_keys()?, format!("{:016x}", super::device_id(db)?))
    };
    let staged = vault.stage_rekey(passphrase)?;
    let new = staged.sync_keys();
    let expires_ms = now_ms.saturating_add(LIFETIME_MS);
    let moved = Moved {
        generation: staged.generation(),
        identity: staged.identity().clone(),
        vault_key: hex::encode(staged.vault_key().bytes()),
        by: device.clone(),
        expires_ms,
    };
    let sealed = seal(&old, &moved);
    // One reset per generation. A record from this device is an earlier try that never committed; one from
    // another device means that device reset the keys first, and this one follows it once its zones go.
    let claimed = sealed.and_then(|(name, bytes)| {
        if cloud.put(&name, &bytes)? {
            return Ok((name, bytes));
        }
        match cloud.get(&name)?.map(|theirs| open(&old, &theirs)) {
            Some(Ok(theirs)) if theirs.by == device => cloud.set(&name, &bytes).map(|()| (name, bytes)),
            Some(_) => Err(AppError::KeyReset { problem: "taken" }),
            None if cloud.put(&name, &bytes)? => Ok((name, bytes)),
            None => Err(AppError::KeyReset { problem: "taken" }),
        }
    });
    let (record, _) = match claimed {
        Ok(found) => found,
        Err(error) => {
            vault.abandon_rekey();
            return Err(error);
        }
    };
    let header = match record::seal_header(&new, &ZoneHeader::current()) {
        Ok(header) => header,
        Err(error) => {
            vault.abandon_rekey();
            let _ = cloud.delete(&record);
            return Err(error);
        }
    };
    let config = Config { data_zone: new.zone_name(Zone::Data), blob_zone: new.zone_name(Zone::Blobs) };
    let switch = Switch {
        config: config.clone(),
        header_name: header.name,
        header: header.bytes,
        retire: Some(Retire {
            old_data: old.zone_name(Zone::Data),
            old_blob: old.zone_name(Zone::Blobs),
            record,
            expires_ms,
            stage: Stage::Upload,
        }),
    };
    vault.commit_rekey(staged, switch)?;
    link.switched();
    Ok(config)
}

/// The re-key record that a reset of `old` left, when this device may still follow it. `None` means it
/// must pair again: there is no record, it expired, or it can't be opened.
pub fn look(cloud: &dyn KeyCloud, old: &SyncKeys, device: &str, now_ms: u64) -> Result<Option<Moved>> {
    let Some(bytes) = cloud.get(&old.rekey_name())? else { return Ok(None) };
    Ok(open(old, &bytes)
        .ok()
        .filter(|m| m.generation > old.generation() && m.by != device && now_ms < m.expires_ms))
}

/// Takes the keys of a reset that another device made. Everything here goes to the new zones, and the
/// first fetch there brings the rest, including the protected values sealed to the new field key.
pub fn follow(vault: &mut Vault, link: &Link, moved: &Moved) -> Result<Config> {
    let staged = vault.stage_follow(&moved.identity, moved.key()?)?;
    let new = staged.sync_keys();
    let header = match record::seal_header(&new, &ZoneHeader::current()) {
        Ok(header) => header,
        Err(error) => {
            vault.abandon_rekey();
            return Err(error);
        }
    };
    let config = Config { data_zone: new.zone_name(Zone::Data), blob_zone: new.zone_name(Zone::Blobs) };
    let switch =
        Switch { config: config.clone(), header_name: header.name, header: header.bytes, retire: None };
    vault.commit_rekey(staged, switch)?;
    link.switched();
    Ok(config)
}

/// Whether the reset this device made has everything in the new zones: nothing sealed waits, nothing new
/// was sealed in the last step, and no file piece waits to go up. Rows too large to send don't count.
pub fn uploaded(folder: &Folder, db: &Connection, queued: usize) -> Result<bool> {
    let files: u64 = crate::records::count(db, "SELECT count(*) FROM sync_blob WHERE state = 'send'", [])?;
    let keyring: bool = super::keyring::load(db)?.1;
    Ok(queued == 0
        && !keyring
        && files == 0
        && Folder::names(&folder.outbox()).is_empty()
        && Folder::names(&folder.sent()).is_empty()
        && Folder::names(&folder.conflicts()).is_empty()
        && Folder::names(&folder.blobs().join(super::blobs::Part::Out.dir())).is_empty())
}

/// Moves this device's reset on once everything is up. Called by the worker's step while unlocked.
pub fn note_uploaded(folder: &Folder) -> Result<()> {
    if let Some(mut retire) = plan(folder).filter(|p| p.stage == Stage::Upload) {
        retire.stage = Stage::Delete;
        save_plan(folder, &retire)?;
    }
    Ok(())
}

/// What a worker pass did about key resets.
#[derive(Debug, Default)]
pub struct Passed {
    /// This device took another device's new keys: start the transport on these zones.
    pub followed: Option<Config>,
    /// This device's zones are gone with no re-key record to follow: it must pair again.
    pub lost: bool,
}

/// The worker's part, when `due`: retire the old generation of a reset made here, and follow or give up
/// on a reset made elsewhere. It holds the vault, and waits for iCloud up to 30 seconds a call; it runs
/// only when a zone went or a stage is due.
pub fn pass(vault: &mut Vault, link: &Link, cloud: &dyn KeyCloud, now_ms: u64) -> Result<Passed> {
    let mut out = Passed::default();
    if let Some(mut retire) = plan(&link.folder) {
        if retire.stage == Stage::Delete {
            // The data zone first: devices that see it go look for the re-key record before the files go.
            cloud.delete_zone(&retire.old_data)?;
            cloud.delete_zone(&retire.old_blob)?;
            retire.stage = Stage::Done;
            save_plan(&link.folder, &retire)?;
        }
        if retire.stage == Stage::Done && now_ms >= retire.expires_ms {
            cloud.delete(&retire.record)?;
            folder::remove(&plan_path(&link.folder))?;
        }
    }
    let Some(blob_only) = gone(&link.folder) else { return Ok(out) };
    let (old, device) = {
        let db = vault.require_open()?;
        (vault.current_sync_keys()?, format!("{:016x}", super::device_id(db)?))
    };
    // The note may be about zones this device already left: a transport still working on the old zones
    // can report them gone after this device followed a reset. Only the zones it uses now count.
    let current = old.zone_name(if blob_only { Zone::Blobs } else { Zone::Data });
    if cloud.zone_exists(&current)? {
        clear_gone(&link.folder);
        return Ok(out);
    }
    match look(cloud, &old, &device, now_ms)? {
        Some(moved) => {
            // The note stays until the switch replaces the folder, so a failed follow is tried again.
            out.followed = Some(follow(vault, link, &moved)?);
            clear_gone(&link.folder);
        }
        None if blob_only => {
            // Only the blob zone went, with no reset behind it: every file goes up again.
            clear_gone(&link.folder);
            link.blob_zone_gone();
        }
        None => {
            clear_gone(&link.folder);
            link.lost();
            out.lost = true;
        }
    }
    Ok(out)
}
