//! Resetting the encryption keys, on the vault's side (spec, "Re-keying", owner decision 13).
//!
//! A reset builds everything the new keys need in `vault.rekey/` beside the vault: the records copied under
//! the new database key, every protected value sealed again to the new field key, every file key wrapped
//! again under the new file key, the update snapshots under the new key, and the new `keys.json`. Nothing
//! in the vault changes until `ready.json` is written in that folder. That is the commit point: from then
//! on the reset finishes, even after a crash, because `recover` moves the staged files into the vault
//! (`keys.json` last) and points the sync folder at the new zones before it removes the folder. Without
//! `ready.json`, `recover` removes the folder and the vault is as it was. A half-keyed vault can't happen:
//! the database and `keys.json` are each replaced by one rename, and a crash between the two is finished at
//! the next launch, before anything opens the vault.
//!
//! The files themselves stay as they are. Each has its own random key, and only that key's wrap changes.

use std::{fs, path::Path};

use super::{
    KeyFile, Vault, Wraps, db, db_key, field_tag, files, public_of, seal::Sealer, store::Store,
    touch::TouchWrap,
};
use crate::{
    error::{AppError, Result},
    sync::{keys::SyncKeys, rekey::Switch},
    vault::crypto::{Kdf, Key},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

const STAGING: &str = "vault.rekey";
const READY: &str = "ready.json";
const KEYS: &str = "keys.json";
const RECORDS: &str = "records.db";

/// What `ready.json` holds: names only, no key.
#[derive(Serialize, Deserialize)]
struct Ready {
    /// Files in the staging folder that take the place of the vault's, in this order. `keys.json` is last.
    moves: Vec<String>,
    /// What the sync folder becomes.
    sync: Switch,
}

/// A reset built in the staging folder and not committed yet. Dropping it without `commit_rekey` leaves the
/// folder for `abandon_rekey` or the next launch to remove.
pub struct Staged {
    vault: Key,
    vault_id: String,
    generation: u32,
    /// The new `keys.json` without Touch ID, as pairing hands it out. It is passphrase-wrapped.
    identity: serde_json::Value,
    moves: Vec<String>,
}

impl Staged {
    pub fn sync_keys(&self) -> SyncKeys {
        SyncKeys::derive(&self.vault, &self.vault_id, self.generation)
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    pub fn identity(&self) -> &serde_json::Value {
        &self.identity
    }

    /// The new vault key, which the re-key record carries to the devices that follow.
    pub fn vault_key(&self) -> &Key {
        &self.vault
    }
}

/// How protected values cross to the new keys.
enum Protected<'a> {
    /// This device resets the keys. The passphrase released the old field key, so each value is opened and
    /// sealed again, with a new match tag.
    Seal { old: Sealer, field: &'a Key, new: Sealer },
    /// This device follows a reset made on another one. It has no field key without the passphrase, so its
    /// copies are left to the resetting device's: their clocks are cleared, and the sealed copies that
    /// device sent, with newer clocks, take their place.
    Follow,
}

impl Vault {
    /// Builds a reset of the encryption keys after a passphrase check: a new vault key and field key under
    /// the next generation. The passphrase stays the same. Touch ID gets new wraps where it was on.
    pub fn stage_rekey(&mut self, passphrase: &str) -> Result<Staged> {
        self.require_open()?;
        let old = self.load_keys()?;
        let keys = self.verify(&old, passphrase)?;
        let new = Wraps { vault: Key::random(), field: Key::random() };
        let field_public = public_of(&new.field);
        let mut file = KeyFile {
            version: old.version,
            vault_id: old.vault_id.clone(),
            kdf: Kdf::new(),
            passphrase: old.passphrase.clone(),
            touch: None,
            touch_stale: old.touch_stale,
            field_tag: field_tag(&new.vault, &field_public),
            field_public,
            generation: old.generation.checked_add(1).ok_or(AppError::Storage)?,
        };
        file.set_passphrase(passphrase, &new)?;
        if old.touch.is_some() && !old.touch_stale {
            match (
                TouchWrap::new(&file.aad("vault"), &new.vault),
                TouchWrap::new(&file.aad("field"), &new.field),
            ) {
                (Ok(vault), Ok(field)) => file.touch = Some(Wraps { vault, field }),
                _ => file.touch_stale = true,
            }
        }
        let protected = Protected::Seal {
            old: Sealer::of(
                &old.vault_id,
                old.field_public,
                &self.open.as_ref().ok_or(AppError::Locked)?.key,
            ),
            field: &keys.field,
            new: Sealer::of(&file.vault_id, file.field_public, &new.vault),
        };
        self.stage(&old, &file, &new.vault, protected)
    }

    /// Builds the switch to keys that another device made by resetting them: `identity` is its new
    /// `keys.json` without Touch ID and `vault` its new vault key, both from the re-key record. Touch ID
    /// has to be set up again here, since this device never sees the new field key without the passphrase.
    pub fn stage_follow(&mut self, identity: &serde_json::Value, vault: Key) -> Result<Staged> {
        self.require_open()?;
        let old = self.load_keys()?;
        let mut file: KeyFile = serde_json::from_value(identity.clone()).map_err(|_| AppError::Damaged)?;
        match file.version {
            super::VERSION => {}
            v if v > super::VERSION => return Err(AppError::NewerVersion),
            _ => return Err(AppError::Damaged),
        }
        if file.vault_id != old.vault_id || file.generation <= old.generation {
            return Err(AppError::Damaged);
        }
        file.check_tag(&vault)?;
        file.kdf.check()?;
        file.touch = None;
        file.touch_stale = old.touch.is_some() || old.touch_stale;
        self.stage(&old, &file, &vault, Protected::Follow)
    }

    fn stage(&mut self, old: &KeyFile, new: &KeyFile, vault: &Key, protected: Protected) -> Result<Staged> {
        let staging = self.root.join(STAGING);
        let built = (|| {
            if staging.exists() {
                fs::remove_dir_all(&staging)?;
            }
            fs::create_dir(&staging)?;
            let open = self.open.as_ref().ok_or(AppError::Locked)?;
            let key = db_key(new, vault);
            let mut moves = vec![RECORDS.to_owned()];
            let records = staging.join(RECORDS);
            db::export(&open.db, &records, &key)?;
            let mut copy = db::open_copy(&records, &key)?;
            let old_files = Self::files_store(&self.dir(), &old.vault_id, &open.key);
            let new_files = Self::files_store(&self.dir(), &new.vault_id, vault);
            move_keys(&mut copy, &old_files, &new_files, &protected)?;
            // The keyring still carries the last passphrase wrap of the old keys. A device that takes the
            // keyring's wrap (a new member, or one whose own is older) would then hold a wrap of keys this
            // vault no longer uses and fail its next unlock. The new wrap takes its place, with a newer clock.
            crate::sync::keyring::note_wrap(&copy, new.wrap()?)?;
            db::close(copy)?;
            // Update snapshots stay usable: each is copied under the new key too.
            for snapshot in db::snapshots(&self.dir()) {
                let Some(name) = snapshot.path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                    continue;
                };
                let source = db::inspect(&snapshot.path, &db_key(old, &open.key))?;
                db::export(&source, &staging.join(&name), &key)?;
                db::close(source)?;
                moves.push(name);
            }
            let text = serde_json::to_vec_pretty(new).map_err(|_| AppError::Storage)?;
            files::replace(&staging.join(KEYS), &text)?;
            moves.push(KEYS.to_owned());
            files::sync_parent(&staging.join(KEYS))?;
            let mut identity = new.clone();
            identity.touch = None;
            identity.touch_stale = false;
            Ok(Staged {
                vault: vault.clone(),
                vault_id: new.vault_id.clone(),
                generation: new.generation,
                identity: serde_json::to_value(&identity).map_err(|_| AppError::Storage)?,
                moves,
            })
        })();
        if built.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        built
    }

    /// Makes a staged reset take over. Writing `ready.json` is the commit point; the swap follows at once.
    /// The vault is open under the new keys afterwards.
    pub fn commit_rekey(&mut self, staged: Staged, sync: Switch) -> Result<()> {
        let staging = self.root.join(STAGING);
        let ready = Ready { moves: staged.moves.clone(), sync };
        let text = serde_json::to_vec(&ready).map_err(|_| AppError::Storage)?;
        if let Err(error) = files::replace(&staging.join(READY), &text) {
            self.abandon_rekey();
            return Err(error);
        }
        // Committed: from here the reset finishes, even after a crash. The old database's WAL is thrown
        // away with it, so a failed checkpoint doesn't matter.
        if let Some(open) = self.open.take() {
            let _ = db::close(open.db);
        }
        recover(&self.root)?;
        let file = self.load_keys()?;
        self.open_with(&file, staged.vault.clone())
    }

    /// The commit point and `limit` moves of the swap, then a crash: the vault stays closed, as the next
    /// launch finds it.
    #[cfg(test)]
    pub fn commit_point(&mut self, staged: Staged, sync: Switch, limit: usize) -> Result<()> {
        let ready = Ready { moves: staged.moves.clone(), sync };
        files::replace(&self.root.join(STAGING).join(READY), &serde_json::to_vec(&ready).unwrap())?;
        if let Some(open) = self.open.take() {
            let _ = db::close(open.db);
        }
        recover_until(&self.root, limit)
    }

    /// Throws away a staged reset that won't be committed.
    pub fn abandon_rekey(&self) {
        let _ = fs::remove_dir_all(self.root.join(STAGING));
    }

    /// The generation of this vault's keys.
    #[cfg(test)]
    pub fn generation(&self) -> Result<u32> {
        Ok(self.load_keys()?.generation)
    }
}

/// Puts the staged records under the new keys: protected values (see `Protected`), the wrap of every file
/// key, and every row and the keyring marked to go to the new zones. File pieces go to the new blob zone.
fn move_keys(db: &mut Connection, old: &Store, new: &Store, protected: &Protected) -> Result<()> {
    let tx = db.transaction()?;
    // No batch: other devices write no receipt for these, and nothing here is undone.
    crate::sync::end_batch(&tx)?;
    match protected {
        Protected::Seal { old, field, new } => {
            let rows: Vec<(String, String, Vec<u8>)> = {
                let mut query = tx.prepare("SELECT customer_id, field, sealed FROM protected")?;
                query
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for (customer, name, sealed) in rows {
                let plain = old.open(field, &customer, &name, &sealed)?;
                tx.execute(
                    "UPDATE protected SET sealed = ?3, match_tag = ?4 WHERE customer_id = ?1 AND field = ?2",
                    rusqlite::params![
                        customer,
                        name,
                        new.seal(&customer, &name, &plain)?,
                        new.match_tag(&name, &plain)
                    ],
                )?;
            }
            type Undo = (String, String, String, Option<Vec<u8>>, Option<Vec<u8>>);
            let undo: Vec<Undo> = {
                let mut query = tx.prepare(
                    "SELECT batch, customer_id, field, before_sealed, after_sealed FROM protected_undo",
                )?;
                query
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for (batch, customer, name, before, after) in undo {
                let again = |sealed: Option<Vec<u8>>| -> Result<Option<(Vec<u8>, Vec<u8>)>> {
                    let Some(sealed) = sealed else { return Ok(None) };
                    let plain = old.open(field, &customer, &name, &sealed)?;
                    Ok(Some((new.seal(&customer, &name, &plain)?, new.match_tag(&name, &plain))))
                };
                let (before, after) = (again(before)?, again(after)?);
                tx.execute(
                    "UPDATE protected_undo SET before_sealed = ?4, before_tag = ?5, after_sealed = ?6
                     WHERE batch = ?1 AND customer_id = ?2 AND field = ?3",
                    rusqlite::params![
                        batch,
                        customer,
                        name,
                        before.as_ref().map(|b| &b.0),
                        before.as_ref().map(|b| &b.1),
                        after.as_ref().map(|a| &a.0)
                    ],
                )?;
            }
        }
        Protected::Follow => {
            // Their sealed copies stay here until the resetting device's copies replace them, but they no
            // longer open under the new keys. They don't go to the new zones (the end of this function): a
            // device without the row would store a value it can't open.
            tx.execute("DELETE FROM protected_undo", [])?;
            tx.execute(
                "UPDATE sync_row SET clocks = CASE WHEN json_extract(clocks, '$._purged') IS NULL THEN '{}'
                     ELSE json_object('_purged', json_extract(clocks, '$._purged')) END
                 WHERE tbl = 'protected'",
                [],
            )?;
        }
    }
    let versions: Vec<(String, String, Vec<u8>)> = {
        let mut query = tx.prepare("SELECT id, file, wrapped_key FROM document_version")?;
        query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (id, file, wrapped) in versions {
        tx.execute(
            "UPDATE document_version SET wrapped_key = ?2 WHERE id = ?1",
            rusqlite::params![id, old.rewrap(new, &file, &wrapped)?],
        )?;
        // Versions are written once, so no trigger stamps this. The new wrap goes out with a new clock.
        crate::sync::restamp(&tx, "document_version", &id, &["wrapped_key"])?;
    }
    let pages: Vec<(String, String, Vec<u8>)> = {
        let mut query = tx.prepare("SELECT id, file, wrapped FROM scan_page")?;
        query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (id, file, wrapped) in pages {
        tx.execute(
            "UPDATE scan_page SET wrapped = ?2 WHERE id = ?1",
            rusqlite::params![id, old.rewrap(new, &file, &wrapped)?],
        )?;
    }
    // Everything goes to the new zones. Undo images never hold a protected value or a file key.
    tx.execute_batch(
        "UPDATE sync_row SET dirty = 1;
         DELETE FROM sync_out;
         UPDATE sync_keyring SET dirty = 1;
         UPDATE sync_blob SET state = 'send' WHERE state = 'here';",
    )?;
    if matches!(protected, Protected::Follow) {
        // Sealed to the old field key, so not sent (see `Protected::Follow`).
        tx.execute("UPDATE sync_row SET dirty = 0 WHERE tbl = 'protected'", [])?;
    }
    tx.commit()?;
    Ok(())
}

/// Finishes a committed reset or removes an uncommitted one. Runs before anything opens the vault.
pub fn recover(root: &Path) -> Result<()> {
    recover_until(root, usize::MAX)
}

/// `recover`, stopping after `limit` moves, as a crash would.
pub(crate) fn recover_until(root: &Path, limit: usize) -> Result<()> {
    let staging = root.join(STAGING);
    if !staging.exists() {
        return Ok(());
    }
    let text = match fs::read(staging.join(READY)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Never committed: the vault is as it was.
            fs::remove_dir_all(&staging)?;
            return Ok(());
        }
        // Not readable now, as while an iPhone is locked (the vault folder is `NSFileProtectionComplete`)
        // when a push starts the app. The reset may be committed, so nothing is removed: the next try,
        // before an unlock, finishes it.
        Err(e) => return Err(e.into()),
    };
    let ready: Ready = serde_json::from_slice(&text).map_err(|_| AppError::Damaged)?;
    let live = root.join("vault");
    for (n, name) in ready.moves.iter().enumerate() {
        if n >= limit {
            return Ok(());
        }
        if name.contains('/') || name.starts_with('.') {
            return Err(AppError::Damaged);
        }
        let from = staging.join(name);
        if !from.exists() {
            continue;
        }
        let to = live.join(name);
        // The WAL of the old database belongs to the old key.
        for end in ["wal", "shm", "journal"] {
            match fs::remove_file(format!("{}-{end}", to.display())) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        fs::rename(&from, &to)?;
        files::sync_parent(&to)?;
    }
    // The running transport stops for good before its folder is replaced, so nothing it still does on the
    // old zones lands in the new folder. A new one starts on the new zones.
    let folder = crate::sync::folder::Folder::new(root.join("sync"));
    crate::sync::bridge::halt();
    let switched = crate::sync::rekey::switch(&folder, &ready.sync);
    crate::sync::bridge::restart(&folder);
    switched?;
    fs::remove_dir_all(&staging)?;
    Ok(())
}

impl Vault {
    /// Checks a passphrase against something other than this vault's key file, with the same delay rules:
    /// `open` gives `None` for a wrong passphrase. The iCloud recovery record uses it.
    pub fn guarded<T>(&self, open: impl FnOnce() -> Result<Option<T>>) -> Result<T> {
        let path = self.attempts_path();
        let mut attempts = super::attempts::Attempts::load(&path);
        attempts.check(&path, super::attempts::now())?;
        match open()? {
            Some(found) => {
                attempts.clear(&path);
                Ok(found)
            }
            None => {
                attempts.fail(&path, super::attempts::now())?;
                Err(AppError::WrongPassphrase { wait_seconds: attempts.wait(super::attempts::now()) })
            }
        }
    }
}
