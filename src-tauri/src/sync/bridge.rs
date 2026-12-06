//! The calls between Rust and `swift/shared/Sync.swift`, which runs the CloudKit sync engine.
//!
//! Swift moves sealed bytes and nothing else. Its callbacks into Rust write the inbox or mark what was sent,
//! and return. They never take the vault. The Mac and iOS run the same Swift file.

use std::{
    ffi::{CStr, CString, c_char, c_void},
    sync::Arc,
};

use super::{
    folder::{Config, Folder},
    outbox,
    worker::{self, Link},
};
use crate::error::{AppError, Result};

type Fetched = extern "C" fn(*const c_char, *const u8, isize) -> bool;
type Sent = extern "C" fn(*const c_char, *const u8, isize);
type Conflict = extern "C" fn(*const c_char);
type Event = extern "C" fn(i32, i32);
type Fits = extern "C" fn(isize, isize, isize) -> bool;
/// A note about one document file piece: its kind (`blobs::note`), its record name, and for a download the
/// path of the downloaded asset.
type Blob = extern "C" fn(i32, *const c_char, *const c_char) -> bool;
/// Hands bytes to Rust during a call: `context` is the `Vec<u8>` they are copied into.
type Bytes = extern "C" fn(*mut c_void, *const u8, isize);

// SAFETY: these match the `@_cdecl` functions in swift/shared/Sync.swift. Strings are C strings that
// Swift copies before it returns. The callbacks live as long as the app.
#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn ns_sync_available() -> bool;
    fn ns_sync_start(
        folder: *const c_char,
        data_zone: *const c_char,
        blob_zone: *const c_char,
        fetched: Fetched,
        sent: Sent,
        conflict: Conflict,
        event: Event,
        fits: Fits,
        blob: Blob,
    ) -> bool;
    fn ns_sync_stop();
    fn ns_sync_halt();
    fn ns_sync_now();
    fn ns_sync_queue();
    fn ns_sync_blobs();
    fn ns_device_name(context: *mut c_void, out: Bytes) -> bool;
    #[cfg_attr(test, allow(dead_code))]
    fn ns_nonce_get(account: *const c_char, context: *mut c_void, out: Bytes) -> i32;
    #[cfg_attr(test, allow(dead_code))]
    fn ns_nonce_set(account: *const c_char, value: *const c_char) -> bool;
    fn ns_pair_put(zone: *const c_char, name: *const c_char, data: *const u8, len: isize) -> i32;
    fn ns_pair_get(zone: *const c_char, name: *const c_char, context: *mut c_void, out: Bytes) -> i32;
    fn ns_pair_delete(zone: *const c_char, name: *const c_char) -> i32;
    fn ns_pair_sweep(zone: *const c_char, seconds: i64);
    fn ns_record_set(zone: *const c_char, name: *const c_char, data: *const u8, len: isize) -> i32;
    fn ns_zone_delete(zone: *const c_char) -> i32;
    fn ns_zone_exists(zone: *const c_char) -> i32;
    #[cfg_attr(not(feature = "live"), allow(dead_code))]
    fn ns_blob_count(zone: *const c_char) -> i64;
}

/// How many records the blob zone holds, for the two-Mac check. `None` when CloudKit didn't answer.
#[cfg(feature = "live")]
pub fn blob_count(zone: &str) -> Option<u64> {
    if !available() {
        return None;
    }
    let zone = CString::new(zone).ok()?;
    #[cfg(target_vendor = "apple")]
    // SAFETY: the string outlives the call, and Swift copies it.
    let count = unsafe { ns_blob_count(zone.as_ptr()) };
    #[cfg(not(target_vendor = "apple"))]
    let count = {
        let _ = zone;
        -1
    };
    u64::try_from(count).ok()
}

/// Copies bytes from Swift into the `Vec<u8>` behind `context`.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
extern "C" fn take_bytes(context: *mut c_void, data: *const u8, len: isize) {
    if context.is_null() {
        return;
    }
    if let Some(found) = bytes(data, len) {
        // SAFETY: `context` is the `&mut Vec<u8>` the caller passed for this call only.
        let out = unsafe { &mut *(context as *mut Vec<u8>) };
        out.clear();
        out.extend_from_slice(found);
    }
}

fn text<'a>(name: *const c_char) -> Option<&'a str> {
    if name.is_null() {
        return None;
    }
    // SAFETY: Swift passes a C string that stays valid for the call.
    unsafe { CStr::from_ptr(name) }.to_str().ok()
}

fn bytes<'a>(data: *const u8, len: isize) -> Option<&'a [u8]> {
    let len = usize::try_from(len).ok()?;
    if data.is_null() {
        return (len == 0).then_some(&[]);
    }
    // SAFETY: Swift passes `len` readable bytes that stay valid for the call.
    Some(unsafe { std::slice::from_raw_parts(data, len) })
}

extern "C" fn on_fetched(name: *const c_char, data: *const u8, len: isize) -> bool {
    match (worker::link(), text(name), bytes(data, len)) {
        (Some(link), Some(name), Some(data)) => link.on_fetched(name, data),
        _ => false,
    }
}

extern "C" fn on_sent(name: *const c_char, data: *const u8, len: isize) {
    if let (Some(link), Some(name), Some(data)) = (worker::link(), text(name), bytes(data, len)) {
        link.on_sent(name, data);
    }
}

extern "C" fn on_conflict(name: *const c_char) {
    if let (Some(link), Some(name)) = (worker::link(), text(name)) {
        link.on_conflict(name);
    }
}

extern "C" fn on_event(kind: i32, code: i32) {
    if let Some(link) = worker::link() {
        link.on_event(kind, code);
    }
}

extern "C" fn on_blob(kind: i32, name: *const c_char, from: *const c_char) -> bool {
    let from = text(from).map(std::path::Path::new);
    match (worker::link(), text(name)) {
        (Some(link), Some(name)) => link.on_blob(kind, name, from),
        _ => false,
    }
}

extern "C" fn fits(records: isize, size: isize, next: isize) -> bool {
    let n = |v: isize| usize::try_from(v).unwrap_or(usize::MAX);
    outbox::fits(n(records), n(size), n(next))
}

/// Whether this build carries the iCloud entitlement. A build without it must never touch CloudKit, which
/// would stop the app.
pub fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        #[cfg(target_vendor = "apple")]
        // SAFETY: takes nothing and reads the app's own signature.
        return unsafe { ns_sync_available() };
        #[cfg(not(target_vendor = "apple"))]
        false
    })
}

/// Starts the CloudKit sync engine on the zones in `config`.
pub fn start(folder: &Folder, config: &Config) -> Result<()> {
    if !available() {
        return Err(AppError::Storage);
    }
    let c = |s: &str| CString::new(s).map_err(|_| AppError::Storage);
    let (path, data, blobs) =
        (c(&folder.root().to_string_lossy())?, c(&config.data_zone)?, c(&config.blob_zone)?);
    #[cfg(target_vendor = "apple")]
    {
        // SAFETY: the strings outlive the call, and Swift copies them. The callbacks are plain functions.
        let started = unsafe {
            ns_sync_start(
                path.as_ptr(),
                data.as_ptr(),
                blobs.as_ptr(),
                on_fetched,
                on_sent,
                on_conflict,
                on_event,
                fits,
                on_blob,
            )
        };
        if started { Ok(()) } else { Err(AppError::Storage) }
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let _ = (path, data, blobs, on_fetched as Fetched, on_sent as Sent, on_conflict as Conflict);
        let _ = (on_event as Event, fits as Fits, on_blob as Blob);
        Err(AppError::Storage)
    }
}

/// Stops the engine. Nothing is sent or fetched until `start`.
pub fn stop() {
    #[cfg(target_vendor = "apple")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_stop() };
    }
}

/// Stops the running transport for good before this returns: from then on it calls nothing in Rust and
/// writes nothing in the sync folder. A key reset calls it before it replaces the folder, so a transport
/// still working on the old zones can't put their change tokens, engine state or a "zone deleted" into the
/// new one. `start` then runs a transport on the new zones.
pub fn halt() {
    #[cfg(target_vendor = "apple")]
    if available() {
        // SAFETY: takes nothing. Swift waits only for a callback in progress, which never takes the vault.
        unsafe { ns_sync_halt() };
    }
}

/// Starts a transport on the zones `folder` names now, after `halt`. Nothing when sync is off there.
pub fn restart(folder: &Folder) {
    if let Some(config) = folder.config() {
        let _ = start(folder, &config);
    }
}

/// Sends what is queued, then asks CloudKit for changes.
pub fn now() {
    #[cfg(target_vendor = "apple")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_now() };
    }
}

/// Tells the engine that the outbox has new records.
pub fn queue() {
    #[cfg(target_vendor = "apple")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_queue() };
    }
}

/// Tells Swift that document file pieces wait to go up, come down or be deleted.
pub fn blobs() {
    #[cfg(target_vendor = "apple")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_blobs() };
    }
}

/// The name the system gives this device, such as "Studio". `None` in a build without iCloud.
// The early return is the Apple branch; other platforms fall through to the end.
#[allow(clippy::needless_return)]
pub fn device_name() -> Option<String> {
    if !available() {
        return None;
    }
    #[cfg(target_vendor = "apple")]
    {
        let mut out: Vec<u8> = vec![];
        // SAFETY: `take_bytes` copies into `out`, which outlives the call.
        let found = unsafe { ns_device_name(&mut out as *mut Vec<u8> as *mut c_void, take_bytes) };
        return found.then(|| String::from_utf8(out).ok()).flatten();
    }
    #[cfg(not(target_vendor = "apple"))]
    None
}

#[cfg_attr(test, allow(dead_code))]
/// The device nonce kept in this device's Keychain for a vault. `None` when the Keychain can't be used,
/// `Some(None)` when there is no item.
// The early return is the Apple branch; other platforms fall through to the end.
#[allow(clippy::needless_return)]
pub fn nonce_get(account: &str) -> Option<Option<String>> {
    if !available() {
        return None;
    }
    #[cfg(target_vendor = "apple")]
    {
        let account = CString::new(account).ok()?;
        let mut out: Vec<u8> = vec![];
        // SAFETY: the string outlives the call, and `take_bytes` copies into `out`, which does too.
        let found =
            unsafe { ns_nonce_get(account.as_ptr(), &mut out as *mut Vec<u8> as *mut c_void, take_bytes) };
        return match found {
            0 => Some(String::from_utf8(out).ok()),
            1 => Some(None),
            _ => None,
        };
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let _ = account;
        None
    }
}

#[cfg_attr(test, allow(dead_code))]
/// Keeps the device nonce in this device's Keychain, as an item that never leaves it.
// The early return is the Apple branch; other platforms fall through to the end.
#[allow(clippy::needless_return)]
pub fn nonce_set(account: &str, value: &str) -> bool {
    if !available() {
        return false;
    }
    #[cfg(target_vendor = "apple")]
    {
        let (Ok(account), Ok(value)) = (CString::new(account), CString::new(value)) else { return false };
        // SAFETY: both strings outlive the call, and Swift copies them.
        return unsafe { ns_nonce_set(account.as_ptr(), value.as_ptr()) };
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let _ = (account, value);
        false
    }
}

// SAFETY: matches swift/ios/PairingScan.swift. Swift calls `done` once, with a C string valid for that call.
#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn ns_pairing_scan(done: extern "C" fn(i32, *const c_char));
    fn ns_pairing_paste(done: extern "C" fn(i32, *const c_char));
}

/// The scan that waits for the camera. Only one runs at a time; a new one ends the old one's wait.
#[cfg(target_os = "ios")]
static SCAN: std::sync::Mutex<Option<std::sync::mpsc::Sender<super::commands::Scanned>>> =
    std::sync::Mutex::new(None);

#[cfg(target_os = "ios")]
extern "C" fn scan_done(status: i32, found: *const c_char) {
    use super::commands::Scanned;
    let answer = match (status, text(found)) {
        (0, Some(found)) => Scanned::Found { text: found.to_owned() },
        (2, _) => Scanned::NoCamera,
        (3, _) => Scanned::Denied,
        _ => Scanned::Cancelled,
    };
    if let Some(sender) = SCAN.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = sender.send(answer);
    }
}

/// Shows the camera until it reads a pairing code or the user cancels, and waits for that. Call it off the
/// main thread. Only iOS has the scanner.
pub fn scan_pairing_code() -> super::commands::Scanned {
    #[cfg(target_os = "ios")]
    {
        let (sender, receiver) = std::sync::mpsc::channel();
        *SCAN.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
        // SAFETY: see the declaration. `scan_done` is a plain function.
        unsafe { ns_pairing_scan(scan_done) };
        receiver.recv().unwrap_or(super::commands::Scanned::Cancelled)
    }
    #[cfg(not(target_os = "ios"))]
    super::commands::Scanned::NoCamera
}

/// The paste that waits for iOS to read the clipboard.
#[cfg(target_os = "ios")]
static PASTE: std::sync::Mutex<Option<std::sync::mpsc::Sender<super::commands::Scanned>>> =
    std::sync::Mutex::new(None);

#[cfg(target_os = "ios")]
extern "C" fn paste_done(status: i32, found: *const c_char) {
    use super::commands::Scanned;
    let answer = match (status, text(found)) {
        (0, Some(found)) => Scanned::Found { text: found.trim().to_owned() },
        (3, _) => Scanned::Denied,
        _ => Scanned::Cancelled,
    };
    if let Some(sender) = PASTE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = sender.send(answer);
    }
}

/// Reads the clipboard with iOS's own pasteboard, which asks the user once instead of showing WebKit's
/// paste bubble. Call it off the main thread. Other platforms paste into a text box instead.
pub fn paste_pairing_code() -> super::commands::Scanned {
    #[cfg(target_os = "ios")]
    {
        let (sender, receiver) = std::sync::mpsc::channel();
        *PASTE.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
        // SAFETY: see the declaration. `paste_done` is a plain function.
        unsafe { ns_pairing_paste(paste_done) };
        receiver.recv().unwrap_or(super::commands::Scanned::Cancelled)
    }
    #[cfg(not(target_os = "ios"))]
    super::commands::Scanned::Cancelled
}

/// One zone of the user's private iCloud database that Nura reads and writes by record name: the pairing
/// rendezvous, or the keys zone (`rekey`, `recovery`). Each call waits for CloudKit, for 30 seconds at
/// most, so it runs off the main thread.
pub struct Cloud {
    zone: CString,
}

impl Cloud {
    /// The pairing rendezvous.
    pub fn new() -> Result<Self> {
        Self::in_zone(super::pairing::zone())
    }

    /// The keys zone: re-key records and the recovery record.
    pub fn keys() -> Result<Self> {
        Self::in_zone(super::rekey::zone())
    }

    fn in_zone(zone: String) -> Result<Self> {
        if !available() {
            return Err(AppError::Cloud { problem: "setup" });
        }
        Ok(Self { zone: CString::new(zone).map_err(|_| AppError::Storage)? })
    }

    /// Deletes rendezvous records older than a pairing code's lifetime, left by a pairing that didn't end.
    /// Doesn't wait.
    pub fn sweep(&self) {
        #[cfg(target_vendor = "apple")]
        // SAFETY: the string outlives the call, and Swift copies it.
        unsafe {
            ns_pair_sweep(self.zone.as_ptr(), (super::pairing::LIFETIME_MS / 1000) as i64)
        };
    }
}

/// What a pairing call to CloudKit answered: below zero is a failed call, with the `CKError` code negated.
fn answer(code: i32) -> Result<i32> {
    if code >= 0 {
        return Ok(code);
    }
    let problem = match code {
        // No answer in time.
        -1000 => "offline",
        -1 => "failed",
        other => super::worker::problem_of(-other).unwrap_or("failed"),
    };
    Err(AppError::Cloud { problem })
}

impl super::pairing::Rendezvous for Cloud {
    fn put(&self, name: &str, bytes: &[u8]) -> Result<bool> {
        let name = CString::new(name).map_err(|_| AppError::Storage)?;
        #[cfg(target_vendor = "apple")]
        // SAFETY: the strings and bytes outlive the call, and Swift copies them.
        let code =
            unsafe { ns_pair_put(self.zone.as_ptr(), name.as_ptr(), bytes.as_ptr(), bytes.len() as isize) };
        #[cfg(not(target_vendor = "apple"))]
        let code = {
            let _ = (name, bytes);
            -1
        };
        Ok(answer(code)? == 0)
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let name = CString::new(name).map_err(|_| AppError::Storage)?;
        let mut out: Vec<u8> = vec![];
        #[cfg(target_vendor = "apple")]
        // SAFETY: the strings outlive the call, and `take_bytes` copies into `out`, which does too.
        let code = unsafe {
            ns_pair_get(
                self.zone.as_ptr(),
                name.as_ptr(),
                &mut out as *mut Vec<u8> as *mut c_void,
                take_bytes,
            )
        };
        #[cfg(not(target_vendor = "apple"))]
        let code = {
            let _ = name;
            -1
        };
        Ok((answer(code)? == 0).then_some(out))
    }

    fn delete(&self, name: &str) -> Result<()> {
        let name = CString::new(name).map_err(|_| AppError::Storage)?;
        #[cfg(target_vendor = "apple")]
        // SAFETY: the strings outlive the call, and Swift copies them.
        let code = unsafe { ns_pair_delete(self.zone.as_ptr(), name.as_ptr()) };
        #[cfg(not(target_vendor = "apple"))]
        let code = {
            let _ = name;
            -1
        };
        answer(code).map(|_| ())
    }
}

impl super::rekey::KeyCloud for Cloud {
    fn put(&self, name: &str, bytes: &[u8]) -> Result<bool> {
        super::pairing::Rendezvous::put(self, name, bytes)
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        super::pairing::Rendezvous::get(self, name)
    }

    fn set(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let name = CString::new(name).map_err(|_| AppError::Storage)?;
        #[cfg(target_vendor = "apple")]
        // SAFETY: the strings and bytes outlive the call, and Swift copies them.
        let code =
            unsafe { ns_record_set(self.zone.as_ptr(), name.as_ptr(), bytes.as_ptr(), bytes.len() as isize) };
        #[cfg(not(target_vendor = "apple"))]
        let code = {
            let _ = (name, bytes);
            -1
        };
        answer(code).map(|_| ())
    }

    fn delete(&self, name: &str) -> Result<()> {
        super::pairing::Rendezvous::delete(self, name)
    }

    fn delete_zone(&self, zone: &str) -> Result<()> {
        let zone = CString::new(zone).map_err(|_| AppError::Storage)?;
        #[cfg(target_vendor = "apple")]
        // SAFETY: the string outlives the call, and Swift copies it.
        let code = unsafe { ns_zone_delete(zone.as_ptr()) };
        #[cfg(not(target_vendor = "apple"))]
        let code = {
            let _ = zone;
            -1
        };
        answer(code).map(|_| ())
    }

    fn zone_exists(&self, zone: &str) -> Result<bool> {
        let zone = CString::new(zone).map_err(|_| AppError::Storage)?;
        #[cfg(target_vendor = "apple")]
        // SAFETY: the string outlives the call, and Swift copies it.
        let code = unsafe { ns_zone_exists(zone.as_ptr()) };
        #[cfg(not(target_vendor = "apple"))]
        let code = {
            let _ = zone;
            -1
        };
        answer(code).map(|found| found == 1)
    }
}

/// Starts the transport at launch: the link for Swift's callbacks, the engine when this device runs it,
/// and the worker. Before the vault unlocks, the engine can already send the outbox and fill the inbox.
pub fn launch(root: &std::path::Path, shared: Arc<crate::app::Shared>, changed: impl Fn() + Send + 'static) {
    if !available() {
        return;
    }
    let link = worker::install(Arc::new(Link::new(Folder::new(root.join("sync")))));
    if let Some(config) = link.folder.config() {
        let _ = start(&link.folder, &config);
        // Rendezvous records a pairing left behind when the app quit before its code expired.
        if let Ok(cloud) = Cloud::new() {
            cloud.sweep();
        }
    }
    worker::run(link, shared, changed);
}
