use std::sync::{Arc, atomic::Ordering};

use zeroize::Zeroizing;

use super::{self as vault, Status};
use crate::{
    app::{App, blocking},
    error::{AppError, Result},
};

#[tauri::command]
pub async fn vault_status(shared: App<'_>) -> Result<Status> {
    // Reading status is not user activity, so it does not go through `blocking`.
    let shared = Arc::clone(&shared);
    tauri::async_runtime::spawn_blocking(move || shared.vault().status()).await.map_err(|_| AppError::Storage)
}

#[tauri::command]
pub async fn vault_create(shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, epoch| {
        let mut vault = s.vault();
        vault.create(&passphrase)?;
        s.keep_open(&mut vault, epoch)
    })
    .await
}

#[tauri::command]
pub async fn vault_unlock_passphrase(shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, epoch| {
        let mut vault = s.vault();
        vault.unlock_passphrase(&passphrase)?;
        s.keep_open(&mut vault, epoch)
    })
    .await
}

#[tauri::command]
pub async fn vault_unlock_touch(shared: App<'_>) -> Result<()> {
    blocking(&shared, |s, epoch| {
        let request = s.vault().touch_request()?;
        let key = s.remember_stale(request.release_vault("unlock your Nura vault"))?;
        let mut vault = s.vault();
        vault.unlock_released(key)?;
        s.keep_open(&mut vault, epoch)
    })
    .await
}

#[tauri::command]
pub async fn vault_enable_touch(shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, _| s.vault().enable_touch(&passphrase)).await
}

#[tauri::command]
pub async fn vault_disable_touch(shared: App<'_>) -> Result<()> {
    blocking(&shared, |s, _| s.vault().disable_touch()).await
}

#[tauri::command]
pub async fn vault_change_passphrase(shared: App<'_>, current: String, new: String) -> Result<()> {
    let (current, new) = (Zeroizing::new(current), Zeroizing::new(new));
    blocking(&shared, move |s, _| {
        let mut vault = s.vault();
        vault.change_passphrase(&current, &new)?;
        // The iCloud recovery record, when on, opens with the new passphrase from now on.
        crate::sync::commands::after_passphrase(&vault, &new);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn vault_reset_passphrase(shared: App<'_>, new: String) -> Result<()> {
    let new = Zeroizing::new(new);
    blocking(&shared, move |s, epoch| {
        // Check first, so a weak passphrase does not cost two fingerprint checks.
        vault::check_new(&new)?;
        let request = {
            let vault = s.vault();
            vault.require_open()?;
            vault.touch_request()?
        };
        let reason = "set a new Nura passphrase";
        let key = s.remember_stale(request.release_vault(reason))?;
        let field = s.remember_stale(request.release_field(reason))?;
        let mut vault = s.vault();
        if s.epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Locked);
        }
        vault.reset_passphrase(key, field, &new)?;
        crate::sync::commands::after_passphrase(&vault, &new);
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn vault_lock(app: tauri::AppHandle) {
    crate::lock(&app);
}

#[tauri::command]
pub fn vault_ping(shared: App<'_>) {
    shared.touch_activity();
}
