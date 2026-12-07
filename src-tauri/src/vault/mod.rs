pub mod attempts;
pub mod backup;
pub mod commands;
pub mod crypto;
pub mod db;
pub mod files;
pub mod protect;
pub mod rekey;
pub mod seal;
pub mod store;
pub mod touch;

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::error::{AppError, Result, WeakReason};
use attempts::{Attempts, now};
use crypto::{Kdf, Key, Sealed};
use store::{Desk, Store};
use touch::TouchWrap;

const VERSION: u32 = 1;
const MIN_LENGTH: usize = 14;
const COMMON: &str = include_str!("common.txt");

/// The vault key opens everything but protected fields. The field key is separate,
/// so revealing a protected field needs its own fingerprint or passphrase check.
#[derive(Clone, Serialize, Deserialize)]
struct Wraps<T> {
    vault: T,
    field: T,
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize)]
struct KeyFile {
    version: u32,
    vault_id: String,
    kdf: Kdf,
    passphrase: Wraps<Sealed>,
    touch: Option<Wraps<TouchWrap>>,
    /// Set when the Secure Enclave refused the key, until Touch ID is set up again.
    #[serde(default)]
    touch_stale: bool,
    /// Writes seal protected fields to this key without asking the user.
    #[serde_as(as = "Base64")]
    field_public: [u8; 32],
    /// Proves that `field_public` belongs to this vault.
    #[serde_as(as = "Base64")]
    field_tag: [u8; 32],
    /// The sync generation of these keys. Resetting the encryption keys raises it by one (spec, "Re-keying").
    /// Key files from before sync have none, which is the first.
    #[serde(default = "first_generation")]
    generation: u32,
}

fn first_generation() -> u32 {
    crate::sync::keys::FIRST_GENERATION
}

/// What a passphrase change writes, as the keyring carries it.
#[derive(Clone, Serialize, Deserialize)]
struct PassphraseWrap {
    kdf: Kdf,
    passphrase: Wraps<Sealed>,
}

/// Why a passphrase did not open the key file.
enum Refused {
    Wrong,
    Other(AppError),
}

impl KeyFile {
    fn aad(&self, name: &str) -> Vec<u8> {
        format!("nura/v{}/{}/{name}", self.version, self.vault_id).into_bytes()
    }

    fn open_passphrase(&self, passphrase: &str) -> std::result::Result<Wraps<Key>, Refused> {
        let key = self.kdf.derive(passphrase).map_err(Refused::Other)?;
        let vault = self.passphrase.vault.open(&key, &self.aad("vault")).map_err(|_| Refused::Wrong)?;
        // The passphrase is right from here on, so any problem is damage.
        let field = self.passphrase.field.open(&key, &self.aad("field")).map_err(Refused::Other)?;
        let keys = Wraps { vault, field };
        self.check_field(&keys).map_err(Refused::Other)?;
        Ok(keys)
    }

    fn check_tag(&self, vault: &Key) -> Result<()> {
        if field_tag(vault, &self.field_public) == self.field_tag { Ok(()) } else { Err(AppError::Damaged) }
    }

    fn check_field(&self, keys: &Wraps<Key>) -> Result<()> {
        self.check_tag(&keys.vault)?;
        if public_of(&keys.field) == self.field_public { Ok(()) } else { Err(AppError::Damaged) }
    }

    /// The part of the key file a passphrase change rewrites. The keyring carries it to other devices.
    fn wrap(&self) -> Result<serde_json::Value> {
        serde_json::to_value(PassphraseWrap { kdf: self.kdf.clone(), passphrase: self.passphrase.clone() })
            .map_err(|_| AppError::Storage)
    }

    fn set_passphrase(&mut self, passphrase: &str, keys: &Wraps<Key>) -> Result<()> {
        self.set_passphrase_with(Kdf::new(), passphrase, keys)
    }

    fn set_passphrase_with(&mut self, kdf: Kdf, passphrase: &str, keys: &Wraps<Key>) -> Result<()> {
        let key = kdf.derive(passphrase)?;
        self.passphrase = Wraps {
            vault: Sealed::new(&key, &self.aad("vault"), &keys.vault),
            field: Sealed::new(&key, &self.aad("field"), &keys.field),
        };
        self.kdf = kdf;
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Status {
    pub state: State,
    pub touch_available: bool,
    pub touch_enabled: bool,
    pub touch_stale: bool,
    /// What the device calls its biometric unlock: "Touch ID" or "Face ID". The page uses it in every
    /// sentence about it.
    pub biometry: &'static str,
    pub wait_seconds: u64,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum State {
    New,
    Locked,
    Open,
}

struct Open {
    db: Connection,
    key: Key,
    store: Store,
    desk: Desk,
}

pub struct Vault {
    root: PathBuf,
    open: Option<Open>,
    /// Held while the app runs. Another copy of the app must not touch this folder.
    _claim: File,
}

/// Takes the app folder for this process, or fails with `Busy`.
fn claim(root: &Path) -> Result<File> {
    let file = OpenOptions::new().write(true).create(true).truncate(false).open(root.join(".lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(AppError::Busy),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

impl Vault {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        let claim = claim(&root)?;
        let vault = Self { root, open: None, _claim: claim };
        // A key reset that reached its commit point finishes; one that didn't is undone. While an iPhone is
        // locked the staging folder can't be read; the next unlock finishes it then.
        let _ = rekey::recover(&vault.root);
        // Setup builds here and renames at the end, so this is always incomplete.
        let staging = vault.staging();
        if staging.exists() {
            fs::remove_dir_all(staging)?;
        }
        backup::restore::recover(&vault.root)?;
        Ok(vault)
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join("vault")
    }

    /// The app folder: the vault, its replaced copies and its lock.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn staging(&self) -> PathBuf {
        self.root.join("vault.setup")
    }

    fn attempts_path(&self) -> PathBuf {
        self.root.join("attempts.json")
    }

    fn key_path(dir: &Path) -> PathBuf {
        dir.join("keys.json")
    }

    fn load_keys(&self) -> Result<KeyFile> {
        let path = Self::key_path(&self.dir());
        if !self.dir().exists() {
            return Err(AppError::NoVault);
        }
        let bytes = fs::read(path).map_err(|_| AppError::Damaged)?;
        let keys: KeyFile = serde_json::from_slice(&bytes).map_err(|_| AppError::Damaged)?;
        match keys.version {
            VERSION => Ok(keys),
            v if v > VERSION => Err(AppError::NewerVersion),
            _ => Err(AppError::Damaged),
        }
    }

    fn save_keys(dir: &Path, keys: &KeyFile) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(keys).map_err(|_| AppError::Storage)?;
        files::replace(&Self::key_path(dir), &bytes)
    }

    pub fn status(&self) -> Status {
        let state = match (&self.open, self.dir().exists()) {
            (Some(_), _) => State::Open,
            (None, true) => State::Locked,
            (None, false) => State::New,
        };
        let keys = self.load_keys().ok();
        let stale = keys.as_ref().is_some_and(|k| k.touch_stale);
        Status {
            state,
            touch_available: touch::available(),
            touch_enabled: !stale && keys.is_some_and(|k| k.touch.is_some()),
            touch_stale: stale,
            biometry: touch::name(),
            wait_seconds: Attempts::load(&self.attempts_path()).wait(now()),
        }
    }

    pub fn create(&mut self, passphrase: &str) -> Result<()> {
        if self.dir().exists() {
            return Err(AppError::AlreadyExists);
        }
        check_strength(passphrase)?;
        let staging = self.staging();
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir(&staging)?;
        let keys = Wraps { vault: Key::random(), field: Key::random() };
        let field_public = public_of(&keys.field);
        let placeholder = Sealed::new(&keys.vault, b"", &keys.vault);
        let mut file = KeyFile {
            version: VERSION,
            vault_id: uuid::Uuid::new_v4().to_string(),
            kdf: Kdf::new(),
            passphrase: Wraps { vault: placeholder.clone(), field: placeholder },
            touch: None,
            touch_stale: false,
            field_tag: field_tag(&keys.vault, &field_public),
            field_public,
            generation: first_generation(),
        };
        file.set_passphrase(passphrase, &keys)?;
        Self::save_keys(&staging, &file)?;
        db::close(db::create(&staging.join("records.db"), &db_key(&file, &keys.vault))?)?;
        fs::rename(&staging, self.dir())?;
        files::sync_parent(&self.dir())?;
        self.open_with(&file, keys.vault)?;
        self.note_passphrase();
        Ok(())
    }

    /// Asked for again after 30 days. Failing to save this only asks sooner.
    fn note_passphrase(&self) {
        if let Ok(db) = self.require_open() {
            let _ = crate::records::settings::passphrase_confirmed(db);
        }
    }

    /// A fresh passphrase check while the vault is open.
    pub fn confirm_passphrase(&self, passphrase: &str) -> Result<()> {
        self.require_open()?;
        self.verify(&self.load_keys()?, passphrase)?;
        self.note_passphrase();
        Ok(())
    }

    fn open_with(&mut self, file: &KeyFile, key: Key) -> Result<()> {
        file.check_tag(&key)?;
        let db = db::open(&self.dir().join("records.db"), &db_key(file, &key))?;
        let mut db = db;
        // A copy of this vault on another device takes its own device id before it stamps anything. A
        // failed check leaves the id as it was and must not stop the unlock.
        let account = crate::sync::device::account(&file.vault_id, &self.root);
        let _ = crate::sync::device::check(&db, &account, crate::sync::device::me);
        crate::records::settings::load(&db)?;
        crate::records::forget_images(&db)?;
        crate::records::policies::end_passed(&mut db)?;
        crate::records::customers::evaluate_all(&mut db)?;
        let store = Self::files_store(&self.dir(), &file.vault_id, &key);
        // Files in the way must not stop an unlock.
        let _ = store.clean_up(&db, now());
        // Earlier test builds kept an unfinished import here.
        let _ = fs::remove_dir_all(self.dir().join("import"));
        self.open = Some(Open { db, key, store, desk: Desk::default() });
        self.clean_up();
        Ok(())
    }

    /// Checks a passphrase, with the delay rules. Any wrong passphrase counts.
    fn verify(&self, file: &KeyFile, passphrase: &str) -> Result<Wraps<Key>> {
        let path = self.attempts_path();
        let mut attempts = Attempts::load(&path);
        attempts.check(&path, now())?;
        match file.open_passphrase(passphrase) {
            Ok(keys) => {
                attempts.clear(&path);
                Ok(keys)
            }
            Err(Refused::Wrong) => {
                attempts.fail(&path, now())?;
                Err(AppError::WrongPassphrase { wait_seconds: attempts.wait(now()) })
            }
            Err(Refused::Other(error)) => Err(error),
        }
    }

    pub fn unlock_passphrase(&mut self, passphrase: &str) -> Result<()> {
        // A key reset whose swap failed after its commit point finishes before the keys are read.
        rekey::recover(&self.root)?;
        let file = self.load_keys()?;
        let keys = self.verify(&file, passphrase)?;
        let capped = file.kdf.capped().map(|kdf| (kdf, keys.clone()));
        self.open_with(&file, keys.vault)?;
        self.note_passphrase();
        if let Some((kdf, keys)) = capped {
            self.cap_wrap(file, kdf, passphrase, &keys);
        }
        Ok(())
    }

    /// With sync on, a passphrase wrap that needs more memory than an iPhone can spare is made again at
    /// `crypto::SYNC_MEMORY_KIB` with more iterations, and shared with the other devices. A failure keeps the
    /// old wrap, which still opens the vault here.
    fn cap_wrap(&self, mut file: KeyFile, kdf: Kdf, passphrase: &str, keys: &Wraps<Key>) {
        let on = self.require_open().ok().and_then(|db| crate::sync::enabled(db).ok());
        if on != Some(true) {
            return;
        }
        if file.set_passphrase_with(kdf, passphrase, keys).is_ok()
            && Self::save_keys(&self.dir(), &file).is_ok()
        {
            self.share_wrap(&file);
        }
    }

    /// Returns what a fingerprint check needs, so the prompt can run without holding the vault.
    pub fn touch_request(&self) -> Result<TouchRequest> {
        let file = self.load_keys()?;
        let wraps = file.touch.as_ref().ok_or(AppError::TouchUnavailable)?;
        Ok(TouchRequest {
            vault: (file.aad("vault"), wraps.vault.clone()),
            field: (file.aad("field"), wraps.field.clone()),
        })
    }

    /// Remembers that Touch ID needs to be set up again.
    pub fn mark_touch_stale(&self) -> Result<()> {
        let mut file = self.load_keys()?;
        file.touch_stale = true;
        Self::save_keys(&self.dir(), &file)
    }

    pub fn unlock_released(&mut self, key: Key) -> Result<()> {
        if self.open.is_some() {
            return Ok(());
        }
        rekey::recover(&self.root)?;
        let file = self.load_keys()?;
        self.open_with(&file, key)
    }

    pub fn enable_touch(&mut self, passphrase: &str) -> Result<()> {
        self.require_open()?;
        let mut file = self.load_keys()?;
        let keys = self.verify(&file, passphrase)?;
        file.touch = Some(Wraps {
            vault: TouchWrap::new(&file.aad("vault"), &keys.vault)?,
            field: TouchWrap::new(&file.aad("field"), &keys.field)?,
        });
        file.touch_stale = false;
        Self::save_keys(&self.dir(), &file)?;
        self.note_passphrase();
        Ok(())
    }

    pub fn disable_touch(&mut self) -> Result<()> {
        self.require_open()?;
        let mut file = self.load_keys()?;
        file.touch = None;
        file.touch_stale = false;
        Self::save_keys(&self.dir(), &file)
    }

    pub fn change_passphrase(&mut self, current: &str, new: &str) -> Result<()> {
        self.require_open()?;
        check_strength(new)?;
        let mut file = self.load_keys()?;
        let keys = self.verify(&file, current)?;
        file.set_passphrase(new, &keys)?;
        Self::save_keys(&self.dir(), &file)?;
        self.note_passphrase();
        self.share_wrap(&file);
        Ok(())
    }

    /// Sets a passphrase from keys that Touch ID just released, for when the old one is forgotten.
    pub fn reset_passphrase(&mut self, vault: Key, field: Key, new: &str) -> Result<()> {
        self.require_open()?;
        check_strength(new)?;
        let mut file = self.load_keys()?;
        let keys = Wraps { vault, field };
        file.check_field(&keys)?;
        file.set_passphrase(new, &keys)?;
        Self::save_keys(&self.dir(), &file)?;
        self.note_passphrase();
        self.share_wrap(&file);
        Ok(())
    }

    /// With sync on, the new passphrase wrap goes into the keyring, so other devices unlock with the new
    /// passphrase after they sync. The change here is already saved, so a failure only keeps it here.
    fn share_wrap(&self, file: &KeyFile) {
        if let (Ok(db), Ok(wrap)) = (self.require_open(), file.wrap()) {
            let _ = crate::sync::keyring::note_wrap(db, wrap);
            crate::sync::worker::poke();
        }
    }

    /// Takes a passphrase wrap that another device made, from the keyring. It must belong to this vault's
    /// identity, which the keyring record's encryption already proves, and differ from the one here.
    /// Touch ID keeps working: it wraps the keys, not the passphrase. Returns whether `keys.json` changed.
    pub fn adopt_wrap(&mut self, wrap: &serde_json::Value) -> Result<bool> {
        self.require_open()?;
        let theirs: PassphraseWrap = serde_json::from_value(wrap.clone()).map_err(|_| AppError::Damaged)?;
        let mut file = self.load_keys()?;
        if file.wrap()? == *wrap {
            return Ok(false);
        }
        // The same bounds an unlock checks, so a wrap that couldn't be opened is never taken.
        theirs.kdf.check()?;
        file.kdf = theirs.kdf;
        file.passphrase = theirs.passphrase;
        Self::save_keys(&self.dir(), &file)?;
        Ok(true)
    }

    /// The name of this vault's device nonce in the Keychain (`sync::device`).
    pub fn device_account(&self) -> Result<String> {
        Ok(crate::sync::device::account(&self.load_keys()?.vault_id, &self.root))
    }

    /// The vault identity a member seals to a new device when pairing: `keys.json` without Touch ID, which
    /// belongs to this device's Secure Enclave. The new device still needs the passphrase to open it.
    pub fn identity_for_pairing(&self) -> Result<serde_json::Value> {
        self.require_open()?;
        let mut file = self.load_keys()?;
        file.touch = None;
        file.touch_stale = false;
        serde_json::to_value(&file).map_err(|_| AppError::Storage)
    }

    /// Makes this device's vault from an identity a member sealed to it. The passphrase must open it, and
    /// the records start empty: sync brings them. The vault is open afterwards.
    pub fn join(&mut self, identity: &str, passphrase: &str) -> Result<()> {
        if self.dir().exists() {
            return Err(AppError::AlreadyExists);
        }
        let mut file: KeyFile = serde_json::from_str(identity).map_err(|_| AppError::Damaged)?;
        match file.version {
            VERSION => {}
            v if v > VERSION => return Err(AppError::NewerVersion),
            _ => return Err(AppError::Damaged),
        }
        file.touch = None;
        file.touch_stale = false;
        let keys = self.verify(&file, passphrase)?;
        let staging = self.staging();
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir(&staging)?;
        Self::save_keys(&staging, &file)?;
        db::close(db::create(&staging.join("records.db"), &db_key(&file, &keys.vault))?)?;
        fs::rename(&staging, self.dir())?;
        files::sync_parent(&self.dir())?;
        self.open_with(&file, keys.vault.clone())?;
        self.note_passphrase();
        Ok(())
    }

    /// The sync keys of one generation, derived from the vault key. Needs the vault open.
    #[cfg(test)]
    pub fn sync_keys(&self, generation: u32) -> Result<crate::sync::keys::SyncKeys> {
        let open = self.open.as_ref().ok_or(AppError::Locked)?;
        let file = self.load_keys()?;
        Ok(crate::sync::keys::SyncKeys::derive(&open.key, &file.vault_id, generation))
    }

    /// The sync keys of the generation this vault's keys belong to. Needs the vault open.
    pub fn current_sync_keys(&self) -> Result<crate::sync::keys::SyncKeys> {
        let open = self.open.as_ref().ok_or(AppError::Locked)?;
        let file = self.load_keys()?;
        Ok(crate::sync::keys::SyncKeys::derive(&open.key, &file.vault_id, file.generation))
    }

    pub fn require_open(&self) -> Result<&Connection> {
        self.open.as_ref().map(|o| &o.db).ok_or(AppError::Locked)
    }

    pub fn require_open_mut(&mut self) -> Result<&mut Connection> {
        self.open.as_mut().map(|o| &mut o.db).ok_or(AppError::Locked)
    }

    /// The database, the encrypted files, and the files on their way in or out.
    pub fn workspace(&mut self) -> Result<(&mut Connection, &Store, &mut Desk)> {
        self.open.as_mut().map(|o| (&mut o.db, &o.store, &mut o.desk)).ok_or(AppError::Locked)
    }

    /// The encrypted files of the open vault.
    pub fn files(&self) -> Result<&Store> {
        self.open.as_ref().map(|o| &o.store).ok_or(AppError::Locked)
    }

    fn files_store(dir: &Path, vault_id: &str, key: &Key) -> Store {
        Store::new(dir, key.derive(vault_id.as_bytes(), "nura/files/v1"))
    }

    /// Copies from before an update changed the records.
    pub fn snapshots(&self) -> Result<Vec<db::Snapshot>> {
        self.require_open()?;
        Ok(db::snapshots(&self.dir()))
    }

    /// Goes back to the records in a snapshot, and keeps the records of now for 7 days.
    /// The vault is locked afterwards.
    pub fn restore_snapshot(&mut self, at: u64, passphrase: &str) -> Result<()> {
        self.confirm_passphrase(passphrase)?;
        let snapshot = self.snapshots()?.into_iter().find(|s| s.at == at).ok_or(AppError::NotFound)?;
        let key = db_key(&self.load_keys()?, &self.open.as_ref().ok_or(AppError::Locked)?.key);
        let (path, hold) = (self.dir().join("records.db"), self.dir().join(store::HOLD));
        let held = hold.exists();
        // Everything that can fail comes before the lock.
        let place = db::prepare_snapshot(&path, &key, &snapshot)?;
        let swapped = (|| {
            // Older records don't list newer files, so cleanup must leave those alone.
            files::replace(&hold, b"")?;
            // A failed checkpoint would leave newer records in a WAL that must not be thrown away.
            db::close(self.open.take().ok_or(AppError::Locked)?.db)?;
            db::swap_snapshot(&path, &place)
        })();
        if swapped.is_err() {
            let _ = fs::rename(&place, &snapshot.path);
            if !held {
                let _ = fs::remove_file(&hold);
            }
        } else {
            crate::sync::restore::swapped(&self.root, crate::sync::restore::SNAPSHOT);
        }
        swapped
    }

    pub fn lock(&mut self) {
        // The assistant's in-memory copies of names and notes go first.
        crate::ai::locked();
        // Changes not sealed yet go to the outbox first, so iCloud gets them while the vault is locked.
        crate::sync::worker::before_lock(self);
        if let Some(open) = self.open.take() {
            // Committed data is already durable, so a failed checkpoint must not stop locking.
            let _ = db::close(open.db);
        }
    }
}

pub struct TouchRequest {
    vault: (Vec<u8>, TouchWrap),
    field: (Vec<u8>, TouchWrap),
}

impl TouchRequest {
    pub fn release_vault(&self, reason: &str) -> Result<Key> {
        self.vault.1.open(&self.vault.0, reason)
    }

    pub fn release_field(&self, reason: &str) -> Result<Key> {
        self.field.1.open(&self.field.0, reason)
    }
}

fn public_of(field: &Key) -> [u8; 32] {
    *PublicKey::from(&StaticSecret::from(*field.bytes())).as_bytes()
}

fn field_tag(vault: &Key, public: &[u8; 32]) -> [u8; 32] {
    *vault.derive(public, "nura/field-public/v1").bytes()
}

pub fn check_new(passphrase: &str) -> Result<()> {
    check_strength(passphrase)
}

fn db_key(file: &KeyFile, vault: &Key) -> Key {
    vault.derive(file.vault_id.as_bytes(), "nura/database/v1")
}

fn check_strength(passphrase: &str) -> Result<()> {
    let weak = |reason| Err(AppError::WeakPassphrase { reason });
    if passphrase.chars().count() < MIN_LENGTH {
        return weak(WeakReason::TooShort);
    }
    let normal: String = passphrase.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let mut distinct: Vec<char> = normal.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() < 6 || COMMON.lines().any(|line| line == normal) {
        return weak(WeakReason::TooCommon);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "orchard teacup sunday";
    const NEXT: &str = "marble lantern tuesday";

    fn made() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create(GOOD).unwrap();
        (dir, vault)
    }

    #[test]
    fn with_sync_on_an_unlock_makes_a_wrap_an_iphone_can_open() {
        let (_dir, mut vault) = made();
        let mut file = vault.load_keys().unwrap();
        let keys = vault.verify(&file, GOOD).unwrap();
        file.set_passphrase_with(Kdf::with_memory(512 * 1024, 3), GOOD, &keys).unwrap();
        Vault::save_keys(&vault.dir(), &file).unwrap();
        vault.lock();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(vault.load_keys().unwrap().kdf.memory_kib(), 512 * 1024, "sync off: nothing changes");
        crate::sync::enable_joined(vault.require_open_mut().unwrap()).unwrap();
        vault.lock();
        vault.unlock_passphrase(GOOD).unwrap();
        let capped = vault.load_keys().unwrap();
        assert_eq!(capped.kdf.memory_kib(), crypto::SYNC_MEMORY_KIB);
        let (_, waiting) = crate::sync::keyring::load(vault.require_open().unwrap()).unwrap();
        assert!(waiting, "the new wrap goes to the other devices");
        vault.lock();
        vault.unlock_passphrase(GOOD).unwrap();
    }

    #[test]
    fn unlocking_removes_an_unfinished_import_of_an_earlier_build() {
        let (_dir, mut vault) = made();
        vault.lock();
        let left = vault.dir().join("import");
        fs::create_dir_all(left.join("files")).unwrap();
        fs::write(left.join("files/x"), b"x").unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert!(!left.exists());
        assert!(vault.dir().join("records.db").exists());
    }

    #[test]
    fn sync_keys_come_from_the_vault_key_and_id_and_need_it_open() {
        let (_dir, mut vault) = made();
        let file = vault.load_keys().unwrap();
        let key = vault.open.as_ref().unwrap().key.clone();
        let keys = vault.sync_keys(crate::sync::keys::FIRST_GENERATION).unwrap();
        let expect = crate::sync::keys::SyncKeys::derive(&key, &file.vault_id, 1);
        assert_eq!(keys.vault_id(), file.vault_id);
        assert_eq!(
            keys.zone_name(crate::sync::keys::Zone::Data),
            expect.zone_name(crate::sync::keys::Zone::Data)
        );
        assert_eq!(keys.record_name("customer", "c"), expect.record_name("customer", "c"));
        vault.lock();
        assert_eq!(vault.sync_keys(1).err(), Some(AppError::Locked));
    }

    #[test]
    fn lifecycle_lock_unlock_and_change() {
        let (_dir, mut vault) = made();
        assert_eq!(vault.status().state, State::Open);
        assert_eq!(vault.create(GOOD), Err(AppError::AlreadyExists));
        vault.lock();
        assert_eq!(vault.status().state, State::Locked);
        assert_eq!(vault.require_open().err(), Some(AppError::Locked));
        assert_eq!(vault.disable_touch(), Err(AppError::Locked));
        assert_eq!(vault.change_passphrase(GOOD, NEXT), Err(AppError::Locked));
        assert!(matches!(vault.unlock_passphrase(NEXT), Err(AppError::WrongPassphrase { .. })));
        vault.unlock_passphrase(GOOD).unwrap();
        vault.change_passphrase(GOOD, NEXT).unwrap();
        vault.lock();
        assert!(vault.unlock_passphrase(GOOD).is_err());
        vault.unlock_passphrase(NEXT).unwrap();
    }

    #[test]
    fn weak_passphrases_make_no_vault() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        for weak in ["short", "aaaaaaaaaaaaaaaa", "Password123456", "correct horse battery staple"] {
            assert!(matches!(vault.create(weak), Err(AppError::WeakPassphrase { .. })), "{weak}");
        }
        assert_eq!(vault.status().state, State::New);
    }

    #[test]
    fn interrupted_setup_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("vault.setup")).unwrap();
        let vault = Vault::new(dir.path().to_owned()).unwrap();
        assert_eq!(vault.status().state, State::New);
        assert!(!dir.path().join("vault.setup").exists());
    }

    #[test]
    fn a_second_copy_of_the_app_is_refused_and_cleans_nothing_up() {
        let (dir, vault) = made();
        let work = dir.path().join("vault.setup");
        fs::create_dir(&work).unwrap();
        assert_eq!(Vault::new(dir.path().to_owned()).err(), Some(AppError::Busy));
        assert!(work.exists());
        drop(vault);
        assert!(Vault::new(dir.path().to_owned()).is_ok());
    }

    #[test]
    fn a_snapshot_that_cannot_be_used_leaves_the_vault_open() {
        let (_dir, mut vault) = made();
        let place = vault.dir().join("records.pre-1-99999999999.db");
        fs::write(&place, b"not a database").unwrap();
        assert!(vault.restore_snapshot(99999999999, GOOD).is_err());
        assert_eq!(vault.status().state, State::Open);
        // A folder where the mark goes makes that write fail, and the copy keeps its name.
        let db = vault.require_open().unwrap();
        fs::remove_file(&place).unwrap();
        db.execute("VACUUM INTO ?1", [place.to_str().unwrap()]).unwrap();
        fs::create_dir_all(vault.dir().join(store::HOLD).join("in the way")).unwrap();
        assert!(vault.restore_snapshot(99999999999, GOOD).is_err());
        assert_eq!(vault.status().state, State::Open);
        assert!(place.exists());
    }

    #[test]
    fn going_back_to_a_snapshot_locks_and_holds_cleanup() {
        let (dir, mut vault) = made();
        let db = vault.require_open().unwrap();
        let count = |v: &Vault| -> i64 {
            let sql = "SELECT count(*) FROM setting WHERE name = 'later'";
            v.require_open().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
        };
        let place = vault.dir().join("records.pre-1-99999999999.db");
        db.execute("VACUUM INTO ?1", [place.to_str().unwrap()]).unwrap();
        db.execute("INSERT INTO setting VALUES ('later', '1')", []).unwrap();
        assert!(matches!(vault.restore_snapshot(99999999999, NEXT), Err(AppError::WrongPassphrase { .. })));
        assert_eq!(vault.restore_snapshot(1, GOOD), Err(AppError::NotFound));
        assert_eq!(count(&vault), 1);
        vault.restore_snapshot(99999999999, GOOD).unwrap();
        assert_eq!(vault.status().state, State::Locked);
        assert!(dir.path().join("vault").join(store::HOLD).exists());
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(count(&vault), 0);
        // The replaced records can come back too.
        let replaced = vault.snapshots().unwrap().into_iter().find(|s| s.replaced).unwrap();
        vault.restore_snapshot(replaced.at, GOOD).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(count(&vault), 1);
    }

    #[test]
    fn going_back_removes_no_file_that_the_replaced_records_use() {
        use backup::tests::{DOC, filled};
        let (_dir, mut vault) = filled();
        let path = vault.dir().join("files").join(DOC);
        let db = vault.require_open().unwrap();
        db.execute("UPDATE document SET deleted_at = 1, deleted_batch = 'old'", []).unwrap();
        let place = vault.dir().join("records.pre-1-99999999999.db");
        db.execute("VACUUM INTO ?1", [place.to_str().unwrap()]).unwrap();
        // Restored from Trash after the update.
        db.execute("UPDATE document SET deleted_at = NULL, deleted_batch = NULL", []).unwrap();
        vault.restore_snapshot(99999999999, GOOD).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert!(path.exists());
        // Once the replaced records are gone, Trash empties as before.
        let replaced = vault.snapshots().unwrap().remove(0);
        assert!(replaced.replaced);
        fs::remove_file(replaced.path).unwrap();
        vault.clean_up();
        assert!(!path.exists());
    }

    #[test]
    fn the_assistants_indexes_are_built_at_unlock_and_dropped_at_lock() {
        let (_dir, mut vault) = made();
        crate::ai::turn(vault.require_open().unwrap(), true).unwrap();
        vault.lock();
        assert!(!crate::ai::vault_index::installed());
        vault.unlock_passphrase(GOOD).unwrap();
        assert!(crate::ai::vault_index::installed());
        vault.lock();
        assert!(!crate::ai::vault_index::installed());
        assert!(crate::ai::vault_index::current().unwrap().is_empty());
    }

    #[test]
    fn missing_database_is_damage_and_is_not_recreated() {
        let (dir, mut vault) = made();
        vault.lock();
        let path = dir.path().join("vault/records.db");
        fs::remove_file(&path).unwrap();
        assert_eq!(vault.unlock_passphrase(GOOD), Err(AppError::Damaged));
        assert!(!path.exists());
    }

    #[test]
    fn key_file_is_private_and_keeps_old_copy_after_failed_write() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, mut vault) = made();
        let path = dir.path().join("vault/keys.json");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // A directory in the temporary file's place makes the write fail.
        fs::create_dir(path.with_extension("tmp")).unwrap();
        assert_eq!(vault.change_passphrase(GOOD, NEXT), Err(AppError::Storage));
        vault.lock();
        vault.unlock_passphrase(GOOD).unwrap();
    }

    fn edit_keys(vault: &Vault, change: impl FnOnce(&mut KeyFile)) {
        let mut file = vault.load_keys().unwrap();
        change(&mut file);
        Vault::save_keys(&vault.dir(), &file).unwrap();
    }

    #[test]
    fn damaged_key_file_is_not_a_wrong_passphrase() {
        for change in [
            (|f: &mut KeyFile| f.field_public[0] ^= 1) as fn(&mut KeyFile),
            |f| f.field_tag[0] ^= 1,
            |f| f.passphrase.field = f.passphrase.vault.clone(),
        ] {
            let (_dir, mut vault) = made();
            vault.lock();
            edit_keys(&vault, change);
            assert_eq!(vault.unlock_passphrase(GOOD), Err(AppError::Damaged));
            assert_eq!(Attempts::load(&vault.attempts_path()).wait(now()), 0);
        }
    }

    #[test]
    fn correct_passphrase_works_when_attempts_cannot_be_saved() {
        let (_dir, mut vault) = made();
        vault.lock();
        fs::create_dir(vault.attempts_path().with_extension("tmp")).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
    }

    #[test]
    fn released_keys_can_set_a_new_passphrase() {
        let (_dir, mut vault) = made();
        let keys = vault.load_keys().unwrap().open_passphrase(GOOD).ok().unwrap();
        assert_eq!(vault.reset_passphrase(keys.vault.clone(), Key::random(), NEXT), Err(AppError::Damaged));
        vault.reset_passphrase(keys.vault, keys.field, NEXT).unwrap();
        vault.lock();
        vault.unlock_passphrase(NEXT).unwrap();
    }

    #[test]
    fn stale_touch_is_remembered_and_reported_as_off() {
        let (_dir, mut vault) = made();
        if !touch::available() {
            return;
        }
        vault.enable_touch(GOOD).unwrap();
        assert!(vault.status().touch_enabled);
        vault.mark_touch_stale().unwrap();
        let status = vault.status();
        assert!(status.touch_stale && !status.touch_enabled);
        vault.enable_touch(GOOD).unwrap();
        assert!(vault.status().touch_enabled);
    }

    #[test]
    fn enabling_touch_rejects_a_wrong_passphrase() {
        let (_dir, mut vault) = made();
        assert!(matches!(vault.enable_touch(NEXT), Err(AppError::WrongPassphrase { .. })));
        assert!(!vault.status().touch_enabled);
    }
}
