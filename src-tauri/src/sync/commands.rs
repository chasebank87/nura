//! What Settings shows about sync. It lists rows by table and id only, never their contents.

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use zeroize::Zeroizing;

use super::{
    bridge, device,
    folder::Config,
    hlc,
    keyring::{self, Me},
    pairing::{self, Current, Hello, Joining, Offer, OfferStage, Rendezvous},
    recovery, rekey,
    worker::{self, Link},
};
use crate::{
    app::{App, blocking, read},
    error::{AppError, Result},
    vault::Vault,
};

/// A fetched record that waits: its clock is too far ahead (`ahead`), or the vault refused it (`waiting`).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    pub table: String,
    pub row_id: String,
    pub reason: String,
    /// How far ahead of this device's clock the record's clock was, in milliseconds.
    pub ahead_ms: i64,
    /// When it was parked, in seconds since 1970.
    pub at: i64,
}

/// The last fetched clock that was more than an hour ahead: "A device's clock is wrong".
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Skew {
    pub ahead_ms: i64,
    pub at: i64,
}

/// Something sync did on its own, such as moving a child to Trash with its owner. Ids only: the page
/// names the rows from the vault.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: String,
    pub table: String,
    pub row_id: String,
    /// Another row the notice names, as `table/id`, or an id for kinds that say which table.
    pub other: Option<String>,
    pub at: i64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub enabled: bool,
    /// Rows changed here that wait to be sent.
    pub pending: u64,
    pub parked: Vec<Parked>,
    pub skew: Option<Skew>,
    pub notices: Vec<Notice>,
    /// The iCloud transport on this device.
    pub transport: worker::Transport,
}

pub fn status(db: &Connection) -> Result<Status> {
    let parked = {
        let mut query =
            db.prepare_cached("SELECT tbl, row_id, reason, ahead_ms, at FROM sync_parked ORDER BY id")?;
        query
            .query_map([], |r| {
                Ok(Parked {
                    table: r.get(0)?,
                    row_id: r.get(1)?,
                    reason: r.get(2)?,
                    ahead_ms: r.get(3)?,
                    at: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    let notices = {
        let mut query =
            db.prepare_cached("SELECT kind, tbl, row_id, other, at FROM sync_notice ORDER BY id")?;
        query
            .query_map([], |r| {
                Ok(Notice {
                    kind: r.get(0)?,
                    table: r.get(1)?,
                    row_id: r.get(2)?,
                    other: r.get(3)?,
                    at: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    Ok(Status {
        enabled: super::enabled(db)?,
        pending: crate::records::count(db, "SELECT count(*) FROM sync_row WHERE dirty = 1", [])?,
        parked,
        skew: db
            .query_row("SELECT ahead_ms, at FROM sync_skew WHERE id = 1", [], |r| {
                Ok(Skew { ahead_ms: r.get(0)?, at: r.get(1)? })
            })
            .optional()?,
        notices,
        transport: transport(),
    })
}

fn transport() -> worker::Transport {
    match worker::link() {
        Some(link) => link.transport(bridge::available()),
        None => worker::Transport::default(),
    }
}

#[tauri::command]
pub async fn sync_status(shared: App<'_>) -> Result<Status> {
    read(&shared, status).await
}

/// A restore that finished taking in iCloud's copy, once, so the page can say what it kept and offer undo.
#[tauri::command]
pub async fn sync_restored(shared: App<'_>) -> Result<Option<super::restore::Restored>> {
    read(&shared, super::restore::take).await
}

/// Turns iCloud sync on for this device, from Settings. Nothing syncs until the user does this.
#[tauri::command]
pub async fn sync_turn_on(shared: App<'_>) -> Result<Status> {
    blocking(&shared, |s, _| turn_on(s)).await
}

pub fn turn_on(s: &crate::app::Shared) -> Result<Status> {
    let link = worker::link().filter(|_| bridge::available()).ok_or(AppError::Storage)?;
    // Another device reset the keys while this one was away: this vault's zones are gone for good, and
    // turning sync on would only make them again. Pairing again is the way back.
    if link.transport(true).problem.as_deref() == Some("pair_again") {
        return Err(AppError::KeyReset { problem: "moved" });
    }
    let mut vault = s.vault();
    let keys = vault.current_sync_keys()?;
    let account = vault.device_account()?;
    let db = vault.require_open_mut()?;
    let config = link.turn_on(db, &keys)?;
    let _ = device::check(db, &account, device::me);
    keyring::enter(db, device::me)?;
    bridge::start(&link.folder, &config)?;
    link.wake();
    status(db)
}

// Pairing and the device list (ticket 10). The pairing calls take the rendezvous as a parameter, so the
// tests run them against an in-memory one.

/// What "Add a device" shows: the pairing code as text and as a QR code, and when it stops working.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct OfferView {
    pub text: String,
    pub qr: pairing::Qr,
    /// In seconds since 1970.
    pub expires_at: i64,
}

/// What the new device shows after it read a pairing code.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct JoinView {
    pub code: String,
    pub expires_at: i64,
}

fn seconds(ms: u64) -> i64 {
    i64::try_from(ms / 1000).unwrap_or(i64::MAX)
}

/// Starts a pairing on a member device, in place of any that was running. Needs sync on, in the vault and
/// in the transport (`running`).
pub fn offer_start(vault: &Vault, cloud: &dyn Rendezvous, running: bool, now_ms: u64) -> Result<OfferView> {
    if !super::enabled(vault.require_open()?)? || !running {
        return Err(AppError::Cloud { problem: "off" });
    }
    let mut current = pairing::current();
    if let Some(Current::Offer(mut old)) = current.take() {
        let _ = old.cancel(cloud);
        pairing::retire(&old);
    }
    let offer = Offer::new(now_ms);
    let text = offer.code_text();
    let view = OfferView {
        qr: pairing::qr(&text)?,
        text: text.to_string(),
        expires_at: seconds(offer.expires_ms()),
    };
    *current = Some(Current::Offer(offer));
    Ok(view)
}

fn with_offer<T>(work: impl FnOnce(&mut Offer) -> Result<T>) -> Result<T> {
    let mut current = pairing::current();
    let Some(Current::Offer(offer)) = current.as_mut() else { return Err(AppError::NotFound) };
    let out = work(offer);
    // A pairing that failed is over. A wrong code or an expired one needs a new code.
    if out.is_err()
        && let Some(Current::Offer(offer)) = current.take()
    {
        pairing::retire(&offer);
    }
    out
}

pub fn offer_poll(cloud: &dyn Rendezvous, now_ms: u64) -> Result<OfferStage> {
    with_offer(|offer| offer.poll(cloud, now_ms))
}

/// Stops the pairing this app runs, on either side.
pub fn pair_cancel(cloud: &dyn Rendezvous) -> Result<()> {
    match pairing::current().take() {
        Some(Current::Offer(mut offer)) => {
            pairing::retire(&offer);
            offer.cancel(cloud)
        }
        _ => Ok(()),
    }
}

/// Reads a pairing code on a device with no vault yet, and gives back the code to show.
pub fn join_start(
    vault: &Vault,
    cloud: &dyn Rendezvous,
    text: &str,
    me: &Hello,
    now_ms: u64,
) -> Result<JoinView> {
    if vault.status().state != crate::vault::State::New {
        return Err(AppError::AlreadyExists);
    }
    let joining = Joining::start(cloud, text, me, now_ms)?;
    let view = JoinView { code: joining.code().to_owned(), expires_at: seconds(joining.expires_ms()) };
    *pairing::current() = Some(Current::Joining(joining));
    Ok(view)
}

/// Whether the member sealed the identity to this device yet.
pub fn join_poll(cloud: &dyn Rendezvous, now_ms: u64) -> Result<bool> {
    let mut current = pairing::current();
    let Some(Current::Joining(joining)) = current.as_mut() else { return Err(AppError::NotFound) };
    let out = joining.poll(cloud, now_ms);
    if out.is_err() {
        *current = None;
    }
    out
}

/// The identity the member sealed to this device, once `join_poll` said so.
pub fn joined_identity() -> Result<Zeroizing<String>> {
    match pairing::current().as_ref() {
        Some(Current::Joining(joining)) => {
            joining.identity().map(|i| Zeroizing::new(i.to_owned())).ok_or(AppError::NotFound)
        }
        _ => Err(AppError::NotFound),
    }
}

/// Makes this device's vault from the sealed identity and the passphrase, then starts sync on it. The
/// first fetch brings every record. Nothing in the new vault is stamped, so nothing here goes over the
/// member's records.
pub fn join_finish(
    vault: &mut Vault,
    link: &Link,
    identity: &str,
    passphrase: &str,
    me: impl Fn() -> Me,
) -> Result<Config> {
    vault.join(identity, passphrase)?;
    let keys = vault.current_sync_keys()?;
    let account = vault.device_account()?;
    let db = vault.require_open_mut()?;
    super::enable_joined(db)?;
    super::device::check(db, &account, &me)?;
    keyring::enter(db, &me)?;
    link.folder.reset()?;
    link.turn_on(db, &keys)
}

#[tauri::command]
pub async fn sync_pair_available() -> bool {
    bridge::available() && worker::link().is_some()
}

#[tauri::command]
pub async fn sync_pair_offer(shared: App<'_>) -> Result<OfferView> {
    blocking(&shared, |s, _| {
        let cloud = bridge::Cloud::new()?;
        let running = worker::link().is_some_and(|l| l.on());
        let view = offer_start(&s.vault(), &cloud, running, hlc::wall_ms())?;
        cloud.sweep();
        Ok(view)
    })
    .await
}

#[tauri::command]
pub async fn sync_pair_offer_poll(shared: App<'_>) -> Result<OfferStage> {
    blocking(&shared, |_, _| offer_poll(&bridge::Cloud::new()?, hlc::wall_ms())).await
}

#[tauri::command]
pub async fn sync_pair_offer_confirm(shared: App<'_>, code: String) -> Result<OfferStage> {
    blocking(&shared, move |s, _| confirm_offer(s, &code)).await
}

pub fn confirm_offer(s: &crate::app::Shared, code: &str) -> Result<OfferStage> {
    let cloud = bridge::Cloud::new()?;
    // The vault is only held while the identity is read, not while CloudKit answers.
    let identity = s.vault().identity_for_pairing();
    with_offer(|offer| offer.confirm(&cloud, code, || identity, hlc::wall_ms()))
}

#[tauri::command]
pub async fn sync_pair_cancel(shared: App<'_>) -> Result<()> {
    blocking(&shared, |_, _| match bridge::Cloud::new() {
        Ok(cloud) => pair_cancel(&cloud),
        Err(_) => {
            *pairing::current() = None;
            Ok(())
        }
    })
    .await
}

/// What the camera read when the user scans a pairing code to join a vault.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
// Only the iOS scanner finds a code or meets a refusal.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub enum Scanned {
    Found { text: String },
    Cancelled,
    NoCamera,
    Denied,
}

/// Opens the camera to scan a pairing code (iOS). It touches no vault and no iCloud: the page passes the
/// text to `sync_pair_join`, as if it were pasted.
#[tauri::command]
pub async fn sync_pair_scan() -> Scanned {
    tauri::async_runtime::spawn_blocking(bridge::scan_pairing_code).await.unwrap_or(Scanned::Cancelled)
}

/// Reads a pairing code from the clipboard (iOS). `Cancelled` means the clipboard held no text, `Denied`
/// that the user didn't allow the paste. Like the scan, it touches no vault and no iCloud.
#[tauri::command]
pub async fn sync_pair_paste() -> Scanned {
    tauri::async_runtime::spawn_blocking(bridge::paste_pairing_code).await.unwrap_or(Scanned::Cancelled)
}

#[tauri::command]
pub async fn sync_pair_join(shared: App<'_>, text: String) -> Result<JoinView> {
    let text = Zeroizing::new(text);
    blocking(&shared, move |s, _| {
        let cloud = bridge::Cloud::new()?;
        let me = device::me();
        let hello = Hello { name: me.name, platform: me.platform };
        let vault = s.vault();
        join_start(&vault, &cloud, &text, &hello, hlc::wall_ms())
    })
    .await
}

#[tauri::command]
pub async fn sync_pair_join_poll(shared: App<'_>) -> Result<bool> {
    blocking(&shared, |_, _| join_poll(&bridge::Cloud::new()?, hlc::wall_ms())).await
}

#[tauri::command]
pub async fn sync_pair_join_finish(shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, epoch| finish_join(s, epoch, &passphrase)).await
}

/// Makes the vault from the identity this device received, starts sync and keeps the vault open.
pub fn finish_join(s: &crate::app::Shared, epoch: u64, passphrase: &str) -> Result<()> {
    let link = worker::link().filter(|_| bridge::available()).ok_or(AppError::Cloud { problem: "setup" })?;
    let identity = joined_identity()?;
    let mut vault = s.vault();
    let config = join_finish(&mut vault, link, &identity, passphrase, device::me)?;
    *pairing::current() = None;
    bridge::start(&link.folder, &config)?;
    link.wake();
    s.keep_open(&mut vault, epoch)
}

#[tauri::command]
pub async fn sync_devices(shared: App<'_>) -> Result<Vec<keyring::Listed>> {
    read(&shared, keyring::list).await
}

#[tauri::command]
pub async fn sync_device_remove(shared: App<'_>, id: String) -> Result<Vec<keyring::Listed>> {
    blocking(&shared, move |s, _| {
        let vault = s.vault();
        let db = vault.require_open()?;
        keyring::remove(db, &id)?;
        worker::poke();
        keyring::list(db)
    })
    .await
}

// Resetting the encryption keys and the iCloud recovery record (ticket 19).

#[tauri::command]
pub async fn sync_keys_reset(shared: App<'_>, passphrase: String) -> Result<Status> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, _| reset_keys(s, &passphrase)).await
}

/// Resets the encryption keys from Settings, behind the passphrase (owner decision 13). The transport
/// moves to the new zones at once, and the recovery record, when on, is written again under the new keys.
pub fn reset_keys(s: &crate::app::Shared, passphrase: &str) -> Result<Status> {
    let link = worker::link().filter(|_| bridge::available()).ok_or(AppError::KeyReset { problem: "off" })?;
    let cloud = bridge::Cloud::keys()?;
    let mut vault = s.vault();
    let config = rekey::reset(&mut vault, link, &cloud, passphrase, hlc::wall_ms())?;
    bridge::start(&link.folder, &config)?;
    after_passphrase(&vault, passphrase);
    link.wake();
    status(vault.require_open()?)
}

/// With the recovery record on, writes it again with the passphrase in use from now on. A failure is kept
/// for Settings to show, since nothing else can write it without the passphrase.
pub fn after_passphrase(vault: &Vault, passphrase: &str) {
    let Some(link) = worker::link() else { return };
    if !recovery::on(vault).unwrap_or(false) {
        return;
    }
    let written = bridge::Cloud::keys().and_then(|cloud| recovery::write(vault, &cloud, passphrase));
    link.note_recovery(written.is_err());
}

/// Asks for every document that isn't on this device yet, so a key reset can go ahead. Returns how many.
#[tauri::command]
pub async fn sync_documents_download_all(shared: App<'_>) -> Result<u64> {
    blocking(&shared, |s, _| {
        let vault = s.vault();
        let asked = super::blobs::want_all(vault.require_open()?)?;
        worker::poke();
        bridge::blobs();
        Ok(asked)
    })
    .await
}

/// After another device reset the keys while this one was away: keeps this vault aside, with the other
/// replaced vaults, and leaves the device ready to join by pairing.
#[tauri::command]
pub async fn sync_pair_again(app: tauri::AppHandle, shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, _| {
        let mut vault = s.vault();
        vault.set_aside(&passphrase)?;
        if let Some(link) = worker::link() {
            link.folder.reset()?;
            link.switched();
            bridge::stop();
        }
        Ok(())
    })
    .await?;
    // The window starts again, at Setup.
    crate::lock(&app);
    Ok(())
}

/// Whether the recovery record is on, for Settings.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    pub on: bool,
    /// Writing it again after a passphrase change failed, so it still opens with an older passphrase.
    pub stale: bool,
}

#[tauri::command]
pub async fn sync_recovery(shared: App<'_>) -> Result<Recovery> {
    read(&shared, |db| {
        let stale = worker::link().is_some_and(|l| l.transport(true).recovery_stale);
        Ok(Recovery { on: keyring::recovery(db)?, stale })
    })
    .await
}

#[tauri::command]
pub async fn sync_recovery_on(shared: App<'_>, passphrase: String) -> Result<Recovery> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, _| {
        let cloud = bridge::Cloud::keys()?;
        let vault = s.vault();
        recovery::turn_on(&vault, &cloud, &passphrase)?;
        if let Some(link) = worker::link() {
            link.note_recovery(false);
        }
        Ok(Recovery { on: true, stale: false })
    })
    .await
}

#[tauri::command]
pub async fn sync_recovery_off(shared: App<'_>) -> Result<Recovery> {
    blocking(&shared, |s, _| {
        let cloud = bridge::Cloud::keys()?;
        let vault = s.vault();
        recovery::turn_off(&vault, &cloud)?;
        if let Some(link) = worker::link() {
            link.note_recovery(false);
        }
        Ok(Recovery { on: false, stale: false })
    })
    .await
}

/// Whether iCloud holds a recovery record, for Setup on a device with no vault. False in a build without
/// iCloud.
#[tauri::command]
pub async fn sync_recovery_exists(shared: App<'_>) -> Result<bool> {
    blocking(&shared, |_, _| match bridge::Cloud::keys() {
        Ok(cloud) => recovery::exists(&cloud),
        Err(_) => Ok(false),
    })
    .await
}

/// Restores the vault from the recovery record with the passphrase alone, starts sync and keeps the vault
/// open.
#[tauri::command]
pub async fn sync_recovery_restore(shared: App<'_>, passphrase: String) -> Result<()> {
    let passphrase = Zeroizing::new(passphrase);
    blocking(&shared, move |s, epoch| {
        let link =
            worker::link().filter(|_| bridge::available()).ok_or(AppError::Cloud { problem: "setup" })?;
        let cloud = bridge::Cloud::keys()?;
        let mut vault = s.vault();
        let config = recovery::restore(&mut vault, link, &cloud, &passphrase, device::me)?;
        bridge::start(&link.folder, &config)?;
        link.wake();
        s.keep_open(&mut vault, epoch)
    })
    .await
}

/// Sync state for tests of what the assistant reads, written straight into the tables sync keeps.
#[cfg(test)]
pub mod testing {
    use rusqlite::Connection;

    /// A row changed here that waits to be sent.
    pub fn pending(db: &Connection, table: &str, row: &str) {
        db.execute("INSERT OR REPLACE INTO sync_row (tbl, row_id, dirty) VALUES (?1, ?2, 1)", [table, row])
            .unwrap();
    }

    /// A fetched record that can't apply yet, `ahead` or `waiting`.
    pub fn park(db: &Connection, table: &str, row: &str, reason: &str, at: i64) {
        db.execute(
            "INSERT INTO sync_parked (tbl, row_id, reason, record, at) VALUES (?1, ?2, ?3, x'00', ?4)",
            rusqlite::params![table, row, reason, at],
        )
        .unwrap();
    }

    /// Something sync did on its own.
    pub fn notice(db: &Connection, kind: &str, table: &str, row: &str, at: i64) {
        db.execute(
            "INSERT INTO sync_notice (kind, tbl, row_id, at) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![kind, table, row, at],
        )
        .unwrap();
    }

    /// A row with parts from a newer build.
    pub fn unknown(db: &Connection, table: &str, row: &str) {
        db.execute("INSERT INTO sync_unknown (tbl, row_id, kept) VALUES (?1, ?2, x'00')", [table, row])
            .unwrap();
    }
}
