use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
};

use serde::Serialize;
use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

use super::{
    Kind, Work, header_of,
    restore::{Replaced, size_of},
    schedule::{self, PROGRESS, Schedule, Status, by_hand},
};
use crate::{
    app::{App, Shared, blocking, write},
    error::{AppError, Reason, Result, invalid},
    vault::attempts::now,
};

/// The backup the user picked for a restore. The page never handles paths.
static CHOSEN: Mutex<Option<PathBuf>> = Mutex::new(None);

#[tauri::command]
pub async fn backup_status(shared: App<'_>) -> Result<Status> {
    // The page polls this, so it is not user activity.
    let shared = Arc::clone(&shared);
    tauri::async_runtime::spawn_blocking(move || schedule::status(shared.vault().require_open()?, now()))
        .await
        .map_err(|_| AppError::Storage)?
}

#[derive(Serialize)]
pub struct Running {
    running: bool,
    done: u64,
    total: u64,
    pass: u64,
}

#[tauri::command]
pub fn backup_progress() -> Running {
    Running {
        running: PROGRESS.running.load(Ordering::SeqCst),
        done: PROGRESS.done.load(Ordering::Relaxed),
        total: PROGRESS.total.load(Ordering::Relaxed),
        pass: PROGRESS.pass.load(Ordering::Relaxed),
    }
}

#[tauri::command]
pub async fn backup_set_schedule(shared: App<'_>, schedule: Schedule) -> Result<()> {
    write(&shared, move |db| schedule::set_schedule(db, schedule)).await
}

/// Shows the folder picker. Returns false when the user cancels.
#[tauri::command]
pub async fn backup_choose_folder(window: WebviewWindow, shared: App<'_>) -> Result<bool> {
    blocking(&shared, move |s, epoch| {
        s.vault().require_open()?;
        #[cfg(desktop)]
        let picked = window
            .dialog()
            .file()
            .set_title("Choose a folder for backups")
            .set_parent(&window)
            .blocking_pick_folder();
        // iOS has no folder panel. Whether iOS keeps backups is open question 11.
        #[cfg(mobile)]
        let picked: Option<tauri_plugin_dialog::FilePath> = {
            let _ = &window;
            None
        };
        s.touch_activity();
        let Some(folder) = picked.and_then(|p| p.into_path().ok()) else { return Ok(false) };
        if s.epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Locked);
        }
        let vault = s.vault();
        // A backup inside the app folder would not survive losing it.
        if folder.canonicalize()?.starts_with(vault.root.canonicalize()?) {
            return invalid("folder", Reason::NotAllowed);
        }
        schedule::set_folder(vault.require_open()?, &folder)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn backup_run(shared: App<'_>) -> Result<()> {
    blocking(&shared, |s, epoch| {
        let result = by_hand(|progress| schedule::run(s, epoch, Kind::Manual, progress));
        s.touch_activity();
        result
    })
    .await
}

/// Opens one known backup in isolation again. Returns false when it is damaged.
#[tauri::command]
pub async fn backup_check(shared: App<'_>, id: String) -> Result<bool> {
    blocking(&shared, move |s, epoch| {
        let result = by_hand(|progress| schedule::recheck(s, epoch, &id, progress));
        s.touch_activity();
        result
    })
    .await
}

#[derive(Serialize)]
pub struct Chosen {
    name: String,
    created_at: u64,
    size: u64,
    /// True when it came from the vault on this Mac.
    same_vault: bool,
}

fn choose(shared: &Shared, path: PathBuf) -> Result<Chosen> {
    let header = header_of(&path)?;
    let chosen = Chosen {
        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        created_at: header.created_at,
        size: size_of(&path),
        same_vault: shared.vault().load_keys().is_ok_and(|k| k.vault_id == header.keys.vault_id),
    };
    *CHOSEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    Ok(chosen)
}

/// Picks a backup file to restore. Works without an open vault, for a new Mac or a damaged vault.
#[tauri::command]
pub async fn restore_choose(window: WebviewWindow, shared: App<'_>) -> Result<Option<Chosen>> {
    blocking(&shared, move |s, _| {
        let panel =
            window.dialog().file().set_title("Choose a backup").add_filter("Nura backup", &["nurabackup"]);
        #[cfg(desktop)]
        let panel = panel.set_parent(&window);
        let picked = panel.blocking_pick_file();
        s.touch_activity();
        picked.and_then(|p| p.into_path().ok()).map(|path| choose(s, path)).transpose()
    })
    .await
}

/// Picks one of the backups this vault remembers.
#[tauri::command]
pub async fn restore_choose_known(shared: App<'_>, id: String) -> Result<Chosen> {
    blocking(&shared, move |s, _| {
        let found = schedule::entries(s.vault().require_open()?)?.into_iter().find(|e| e.id == id);
        let path = found.ok_or(AppError::NotFound)?.path;
        if !path.exists() {
            return Err(AppError::FolderMissing);
        }
        choose(s, path)
    })
    .await
}

/// Checks the chosen backup, swaps it in and locks. A lock before the swap stops it.
#[tauri::command]
pub async fn restore_run(app: AppHandle, shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    let epoch = shared.epoch.load(Ordering::SeqCst);
    let was_open = shared.vault().require_open().is_ok();
    let result = blocking(&shared, move |s, _| {
        by_hand(|progress| {
            let path = CHOSEN.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or(AppError::NotFound)?;
            if !path.exists() {
                return Err(AppError::FolderMissing);
            }
            let opened = s.vault().open_backup(&path, &passphrase)?;
            let work = Work { stop: &|| s.epoch.load(Ordering::SeqCst) != epoch, progress };
            let (ready, _) = opened.prepare(&work)?;
            let mut vault = s.vault();
            work.step(0)?;
            vault.finish_restore(ready)
        })
    })
    .await;
    cover(&app, &shared, (epoch, was_open), result)
}

/// A swap can close the vault and still fail. The window must not stay as it was then.
fn cover(app: &AppHandle, shared: &Shared, before: (u64, bool), result: Result<()>) -> Result<()> {
    if result.is_ok() || closed_meanwhile(shared, before) {
        crate::lock(app);
    }
    result
}

/// True when the vault was open before and nothing but the work itself closed it.
fn closed_meanwhile(shared: &Shared, (epoch, was_open): (u64, bool)) -> bool {
    was_open && shared.epoch.load(Ordering::SeqCst) == epoch && shared.vault().require_open().is_err()
}

#[tauri::command]
pub async fn replaced_list(shared: App<'_>) -> Result<Vec<Replaced>> {
    blocking(&shared, |s, _| {
        let vault = s.vault();
        vault.require_open()?;
        vault.replaced()
    })
    .await
}

#[tauri::command]
pub async fn replaced_delete(shared: App<'_>, id: String, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, _| s.vault().delete_replaced(&id, &passphrase)).await
}

#[tauri::command]
pub async fn replaced_return(app: AppHandle, shared: App<'_>, id: String, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    let before = (shared.epoch.load(Ordering::SeqCst), shared.vault().require_open().is_ok());
    let result =
        blocking(&shared, move |s, _| by_hand(|_| s.vault().return_replaced(&id, &passphrase))).await;
    cover(&app, &shared, before, result)
}

#[derive(Serialize)]
pub struct Snapshot {
    at: u64,
    delete_after: u64,
    size: u64,
    /// True for records that going back replaced.
    replaced: bool,
}

#[tauri::command]
pub async fn snapshot_list(shared: App<'_>) -> Result<Vec<Snapshot>> {
    blocking(&shared, |s, _| {
        let all = s.vault().snapshots()?.into_iter();
        Ok(all
            .map(|s| Snapshot { at: s.at, delete_after: s.expires(), size: s.size, replaced: s.replaced })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn snapshot_restore(app: AppHandle, shared: App<'_>, at: u64, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    let before = (shared.epoch.load(Ordering::SeqCst), shared.vault().require_open().is_ok());
    let result =
        blocking(&shared, move |s, _| by_hand(|_| s.vault().restore_snapshot(at, &passphrase))).await;
    cover(&app, &shared, before, result)
}

/// Answers the passphrase question that comes every 30 days.
#[tauri::command]
pub async fn passphrase_confirm(shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, _| s.vault().confirm_passphrase(&passphrase)).await
}

#[derive(Serialize)]
pub struct Usage {
    pub records: u64,
    pub documents: u64,
    pub document_files: u64,
    pub replaced: u64,
    pub other: u64,
    pub free: u64,
}

#[tauri::command]
pub async fn storage_usage(shared: App<'_>) -> Result<Usage> {
    blocking(&shared, |s, _| {
        let vault = s.vault();
        vault.require_open()?;
        usage(&vault.root)
    })
    .await
}

/// What the vault's folder holds, in bytes, and the free space on its disk.
pub fn usage(root: &std::path::Path) -> Result<Usage> {
    let vault = root.join("vault");
    let records =
        ["records.db", "records.db-wal", "records.db-shm"].iter().map(|f| size_of(&vault.join(f))).sum();
    let (documents, replaced) = (size_of(&vault.join("files")), size_of(&root.join("replaced")));
    Ok(Usage {
        records,
        documents,
        document_files: super::document_files(&vault.join("files"))?.len() as u64,
        replaced,
        other: size_of(root).saturating_sub(records + documents + replaced),
        free: super::free_space(root)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::backup::tests::filled;

    #[test]
    fn only_a_vault_that_the_work_closed_needs_its_window_covered() {
        let (_dir, vault) = filled();
        let shared = Shared {
            vault: Mutex::new(vault),
            activity: Mutex::new(std::time::Instant::now()),
            epoch: Default::default(),
            window: Default::default(),
        };
        assert!(!closed_meanwhile(&shared, (0, true)), "it is still open");
        shared.vault().lock();
        assert!(closed_meanwhile(&shared, (0, true)));
        assert!(!closed_meanwhile(&shared, (0, false)), "a wrong passphrase on a new Mac keeps its page");
        shared.epoch.store(1, Ordering::SeqCst);
        assert!(!closed_meanwhile(&shared, (0, true)), "a lock already covered it");
    }

    #[test]
    fn usage_adds_up() {
        let (_dir, vault) = filled();
        let used = usage(&vault.root).unwrap();
        assert!(used.records > 0 && used.documents > 2 << 20 && used.document_files == 1);
        assert_eq!(used.records + used.documents + used.replaced + used.other, size_of(&vault.root));
    }
}
