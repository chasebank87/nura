//! Restore: check first, swap in one step, keep the replaced vault.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{DATABASE, Header, Manifest, Work, check_records, free_space, header_of, unpack, work_dir};
use crate::{
    error::{AppError, Result},
    records::settings,
    vault::{Vault, attempts::now, db, db_key, files},
};

pub const KEEP_DAYS: u64 = 30;
/// Marks a checked vault that waits for its swap. It names its own folder.
const MARK: &str = "restore.json";

fn staging(root: &Path) -> PathBuf {
    root.join("vault.restore")
}

fn replaced_dir(root: &Path) -> PathBuf {
    root.join("replaced")
}

/// Puts the app folder in order after an interrupted backup or restore.
pub fn recover(root: &Path) -> Result<()> {
    for leftover in [work_dir(root), staging(root)] {
        if leftover.exists() {
            fs::remove_dir_all(leftover)?;
        }
    }
    for entry in fs::read_dir(replaced_dir(root)).into_iter().flatten().flatten() {
        let waiting = fs::read_to_string(entry.path().join(MARK))
            .is_ok_and(|mark| entry.file_name().to_str() == Some(mark.as_str()));
        if waiting {
            fs::remove_dir_all(entry.path())?;
        }
    }
    // The swap happened if the mark is in the live vault, so the mark has done its work.
    let _ = fs::remove_file(root.join("vault").join(MARK));
    Ok(())
}

fn new_id(at: u64) -> String {
    let random: String = uuid::Uuid::new_v4().simple().to_string().chars().take(8).collect();
    format!("{at}-{random}")
}

/// A backup whose passphrase was right.
pub struct Opened {
    path: PathBuf,
    root: PathBuf,
    header: Header,
    key: crate::vault::crypto::Key,
}

/// A vault that is fully checked and ready to take over.
pub struct Ready(PathBuf);

impl Vault {
    pub fn open_backup(&self, path: &Path, passphrase: &str) -> Result<Opened> {
        let header = header_of(path)?;
        let keys = self.verify(&header.keys, passphrase)?;
        Ok(Opened { path: path.to_owned(), root: self.root.clone(), header, key: keys.vault })
    }

    /// Puts the restored vault in place. The vault is locked afterwards.
    pub fn finish_restore(&mut self, ready: Ready) -> Result<()> {
        let live = self.dir();
        if !live.exists() {
            self.lock();
            fs::rename(&ready.0, &live)?;
            let _ = files::sync_parent(&live);
            crate::sync::restore::swapped(&self.root, crate::sync::restore::BACKUP);
            return Ok(());
        }
        // Everything that can fail comes before the lock.
        fs::create_dir_all(replaced_dir(&self.root))?;
        let id = new_id(now());
        fs::write(ready.0.join(MARK), &id)?;
        let place = replaced_dir(&self.root).join(&id);
        fs::rename(&ready.0, &place)?;
        let swapped = files::sync_parent(&place).and_then(|()| {
            self.lock();
            files::exchange(&live, &place)
        });
        if swapped.is_err() {
            let _ = fs::remove_dir_all(&place);
            return swapped;
        }
        let _ = fs::remove_file(live.join(MARK));
        // With sync on, iCloud's newer rows are kept and the restored values go out over the rest.
        crate::sync::restore::swapped(&self.root, crate::sync::restore::BACKUP);
        Ok(())
    }

    pub fn replaced(&self) -> Result<Vec<Replaced>> {
        replaced_in(&self.root)
    }

    fn replaced_path(&self, id: &str) -> Result<PathBuf> {
        replaced_at(id).ok_or(AppError::NotFound)?;
        let path = replaced_dir(&self.root).join(id);
        if path.is_dir() { Ok(path) } else { Err(AppError::NotFound) }
    }

    pub fn delete_replaced(&mut self, id: &str, passphrase: &str) -> Result<()> {
        self.confirm_passphrase(passphrase)?;
        Ok(fs::remove_dir_all(self.replaced_path(id)?)?)
    }

    /// Moves the vault aside, with the replaced vaults and for as long, after a passphrase check. The app
    /// is then as on a new device, ready to join a vault by pairing. Another device reset the keys while
    /// this one was away is the reason: its own copy stays here to look at or bring back.
    pub fn set_aside(&mut self, passphrase: &str) -> Result<()> {
        self.confirm_passphrase(passphrase)?;
        fs::create_dir_all(replaced_dir(&self.root))?;
        let place = replaced_dir(&self.root).join(new_id(now()));
        self.lock();
        fs::rename(self.dir(), &place)?;
        files::sync_parent(&place)?;
        Ok(())
    }

    /// Brings a replaced vault back and keeps the current one in its place.
    pub fn return_replaced(&mut self, id: &str, passphrase: &str) -> Result<()> {
        self.confirm_passphrase(passphrase)?;
        let path = self.replaced_path(id)?;
        // A leftover mark would make the next launch take the current vault for an unfinished restore.
        let mark = self.dir().join(MARK);
        if mark.exists() {
            fs::remove_file(mark)?;
        }
        // The folder will hold the vault that is live until now, so its 30 days start here.
        let place = replaced_dir(&self.root).join(new_id(now()));
        fs::rename(&path, &place)?;
        self.lock();
        files::exchange(&self.dir(), &place)?;
        crate::sync::restore::swapped(&self.root, crate::sync::restore::REPLACED);
        Ok(())
    }

    pub fn drop_old_replaced(&self, now: u64) {
        for old in self.replaced().unwrap_or_default() {
            if old.delete_after <= now
                && let Ok(path) = self.replaced_path(&old.id)
            {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

/// The vaults a restore replaced, kept for 7 days in the vault's root folder, newest first.
pub fn replaced_in(root: &Path) -> Result<Vec<Replaced>> {
    let mut out = vec![];
    for entry in fs::read_dir(replaced_dir(root)).into_iter().flatten() {
        let entry = entry?;
        let id = entry.file_name().to_string_lossy().into_owned();
        let Some(at) = replaced_at(&id) else { continue };
        out.push(Replaced {
            id,
            at,
            delete_after: at.saturating_add(KEEP_DAYS * 86_400),
            size: size_of(&entry.path()),
        });
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.at));
    Ok(out)
}

#[derive(Serialize, Debug)]
pub struct Replaced {
    pub id: String,
    pub at: u64,
    pub delete_after: u64,
    pub size: u64,
}

impl Replaced {
    #[cfg(test)]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// Reads the time in a folder name and refuses any other name.
fn replaced_at(id: &str) -> Option<u64> {
    let (at, random) = id.split_once('-')?;
    (random.len() == 8 && random.bytes().all(|b| b.is_ascii_hexdigit())).then(|| at.parse().ok())?
}

pub fn size_of(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| size_of(&e.path())).sum()
}

impl Opened {
    /// Unpacks the backup next to the live vault and checks all of it. Changes nothing else.
    pub fn prepare(self, work: &Work) -> Result<(Ready, Manifest)> {
        let folder = staging(&self.root);
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        let needed = fs::metadata(&self.path)?.len();
        let needed = needed + needed / 50;
        if free_space(&self.root)? < needed {
            return Err(AppError::NoSpace { needed });
        }
        fs::create_dir(&folder)?;
        let result = (|| {
            let manifest = unpack(&self.path, &self.key, &folder, true, work)?;
            check_records(&folder, &self.header.keys, &self.key, &manifest)?;
            // Migrate now, so a failure can't happen after the swap.
            let db = db::open_copy(&folder.join(DATABASE), &db_key(&self.header.keys, &self.key))?;
            settings::passphrase_confirmed(&db)?;
            db::close(db)?;
            // Fingerprint keys never leave a Mac, so this vault asks for Touch ID to be set up.
            let mut keys = self.header.keys.clone();
            keys.touch_stale = true;
            Vault::save_keys(&folder, &keys)?;
            work.step(0)?;
            Ok(manifest)
        })();
        match result {
            Ok(manifest) => Ok((Ready(folder), manifest)),
            Err(error) => {
                let _ = fs::remove_dir_all(&folder);
                Err(match error {
                    AppError::NoSpace { .. } => AppError::NoSpace { needed },
                    other => other,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Kind,
            tests::{DOC, GOOD, NEXT, SECRET, add_customer, backed_up, filled, quiet},
        },
        *,
    };
    use crate::vault::State;

    fn customers(vault: &Vault) -> Vec<String> {
        let db = vault.require_open().unwrap();
        let mut query = db.prepare("SELECT name FROM customer ORDER BY name").unwrap();
        query.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    fn restore(vault: &mut Vault, path: &Path, passphrase: &str) -> Result<()> {
        let (ready, _) = vault.open_backup(path, passphrase)?.prepare(&quiet())?;
        vault.finish_restore(ready)
    }

    #[test]
    fn restore_on_another_mac_opens_everything_without_touch_id() {
        let (dir, vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let other = tempfile::tempdir().unwrap();
        let mut fresh = Vault::new(other.path().to_owned()).unwrap();
        restore(&mut fresh, &made.path, GOOD).unwrap();
        let status = fresh.status();
        assert_eq!(status.state, State::Locked);
        assert!(!status.touch_enabled);
        fresh.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&fresh), [SECRET]);
        assert_eq!(
            fs::read(fresh.dir().join("files").join(DOC)).unwrap(),
            fs::read(vault.dir().join("files").join(DOC)).unwrap()
        );
        assert!(fresh.replaced().unwrap().is_empty());
        // The field key came too, so protected values stay readable with this passphrase.
        let keys = fresh.load_keys().unwrap();
        assert!(keys.open_passphrase(GOOD).is_ok_and(|k| keys.check_field(&k).is_ok()));
    }

    #[test]
    fn restore_replaces_the_vault_and_keeps_it_for_30_days() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        add_customer(&mut vault, "Later");
        restore(&mut vault, &made.path, GOOD).unwrap();
        assert_eq!(vault.require_open().err(), Some(AppError::Locked));
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&vault), [SECRET]);
        let kept = vault.replaced().unwrap();
        assert_eq!(kept.len(), 1);
        vault.drop_old_replaced(kept[0].at + 30 * 86_400 - 1);
        assert_eq!(vault.replaced().unwrap().len(), 1);
        // Relaunching must not mistake it for an unfinished restore.
        drop(vault);
        let mut vault = Vault::new(dir.path().join("app")).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(vault.replaced().unwrap().len(), 1);
        // Going back swaps them, and the other one is kept.
        assert!(matches!(vault.return_replaced(&kept[0].id, NEXT), Err(AppError::WrongPassphrase { .. })));
        vault.return_replaced(&kept[0].id, GOOD).unwrap();
        drop(vault);
        let mut vault = Vault::new(dir.path().join("app")).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&vault), ["Later", SECRET]);
        let kept = vault.replaced().unwrap();
        assert_eq!(kept.len(), 1);
        vault.drop_old_replaced(kept[0].at + 30 * 86_400);
        assert!(vault.replaced().unwrap().is_empty());
    }

    #[test]
    fn replaced_vault_can_be_deleted_early_and_ids_are_checked() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        restore(&mut vault, &made.path, GOOD).unwrap();
        assert_eq!(vault.delete_replaced("1-aaaaaaaa", GOOD), Err(AppError::Locked));
        vault.unlock_passphrase(GOOD).unwrap();
        for bad in ["..", "../vault", "1-../../vault", ""] {
            assert_eq!(vault.delete_replaced(bad, GOOD), Err(AppError::NotFound), "{bad}");
        }
        let id = vault.replaced().unwrap()[0].id.clone();
        vault.delete_replaced(&id, GOOD).unwrap();
        assert!(vault.replaced().unwrap().is_empty());
    }

    #[test]
    fn wrong_passphrase_damage_and_newer_format_change_nothing() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        vault.change_passphrase(GOOD, NEXT).unwrap();
        // The old backup needs the old passphrase.
        assert!(matches!(restore(&mut vault, &made.path, NEXT), Err(AppError::WrongPassphrase { .. })));
        let whole = fs::read(&made.path).unwrap();
        let mut bytes = whole.clone();
        let at = bytes.len() - 100;
        bytes[at] ^= 1;
        fs::write(&made.path, &bytes).unwrap();
        assert_eq!(restore(&mut vault, &made.path, GOOD), Err(AppError::Damaged));
        bytes = whole;
        bytes[8] = 9;
        fs::write(&made.path, bytes).unwrap();
        assert_eq!(restore(&mut vault, &made.path, GOOD), Err(AppError::NewerVersion));
        assert!(!staging(&vault.root).exists());
        assert!(vault.require_open().is_ok());
        vault.lock();
        vault.unlock_passphrase(NEXT).unwrap();
        assert_eq!(customers(&vault), [SECRET]);
    }

    #[test]
    fn a_backup_of_newer_records_is_refused() {
        let (dir, mut vault) = filled();
        vault.require_open().unwrap().pragma_update(None, "user_version", 99).unwrap();
        let source = vault.backup_source(Kind::Manual, 1).unwrap();
        let path = dir.path().join("newer");
        super::super::write(&source, &path, &quiet()).unwrap();
        assert_eq!(restore(&mut vault, &path, GOOD), Err(AppError::NewerVersion));
        // The live vault is newer too, so it stays closed and unchanged.
        vault.lock();
        let before = fs::read(vault.dir().join(DATABASE)).unwrap();
        assert_eq!(vault.unlock_passphrase(GOOD), Err(AppError::NewerVersion));
        assert_eq!(fs::read(vault.dir().join(DATABASE)).unwrap(), before);
    }

    #[test]
    fn stopping_at_any_step_leaves_the_old_or_the_new_vault() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        add_customer(&mut vault, "Later");
        let root = vault.root.clone();
        // Power fails while unpacking.
        let (ready, _) = vault.open_backup(&made.path, GOOD).unwrap().prepare(&quiet()).unwrap();
        drop(vault);
        let mut vault = Vault::new(root.clone()).unwrap();
        assert!(!ready.0.exists());
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&vault), ["Later", SECRET]);
        // Power fails after the checked vault moved beside the others, before the swap.
        let (ready, _) = vault.open_backup(&made.path, GOOD).unwrap().prepare(&quiet()).unwrap();
        let id = new_id(now());
        fs::write(ready.0.join(MARK), &id).unwrap();
        fs::create_dir_all(replaced_dir(&root)).unwrap();
        let place = replaced_dir(&root).join(&id);
        fs::rename(&ready.0, &place).unwrap();
        drop(vault);
        let mut vault = Vault::new(root.clone()).unwrap();
        assert!(!place.exists());
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&vault), ["Later", SECRET]);
        // Power fails right after the swap.
        let (ready, _) = vault.open_backup(&made.path, GOOD).unwrap().prepare(&quiet()).unwrap();
        let id = new_id(now());
        fs::write(ready.0.join(MARK), &id).unwrap();
        let place = replaced_dir(&root).join(&id);
        fs::rename(&ready.0, &place).unwrap();
        vault.lock();
        files::exchange(&vault.dir(), &place).unwrap();
        drop(vault);
        let mut vault = Vault::new(root).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&vault), [SECRET]);
        assert_eq!(vault.replaced().unwrap().len(), 1);
    }

    #[test]
    fn a_restore_that_fails_before_the_swap_leaves_the_vault_open() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let (ready, _) = vault.open_backup(&made.path, GOOD).unwrap().prepare(&quiet()).unwrap();
        // A folder where the mark goes makes that write fail.
        fs::create_dir(ready.0.join(MARK)).unwrap();
        assert!(vault.finish_restore(ready).is_err());
        assert_eq!(customers(&vault), [SECRET]);
    }

    #[test]
    fn a_lock_stops_the_restore_before_the_swap() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let opened = vault.open_backup(&made.path, GOOD).unwrap();
        let work = Work { stop: &|| true, progress: quiet().progress };
        assert_eq!(opened.prepare(&work).err(), Some(AppError::Locked));
        assert!(!staging(&vault.root).exists());
        vault.lock();
    }

    #[test]
    fn a_damaged_vault_can_be_replaced_by_a_backup() {
        let (dir, mut vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        vault.lock();
        fs::write(vault.dir().join(DATABASE), b"broken").unwrap();
        assert_eq!(vault.unlock_passphrase(GOOD), Err(AppError::Damaged));
        restore(&mut vault, &made.path, GOOD).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(customers(&vault), [SECRET]);
    }
}
