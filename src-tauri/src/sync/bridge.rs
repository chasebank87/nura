//! The calls between Rust and `swift/shared/Sync.swift`, which runs the CloudKit sync engine.
//!
//! Swift moves sealed bytes and nothing else. Its callbacks into Rust write the inbox or mark what was sent,
//! and return. They never take the vault. Only the Mac runs the transport for now; the iOS build of the
//! same Swift file is wired up in ticket 13.

use std::{
    ffi::{CStr, CString, c_char},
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

// SAFETY: these match the `@_cdecl` functions in swift/shared/Sync.swift. Strings are C strings that
// Swift copies before it returns. The callbacks live as long as the app.
#[cfg(target_os = "macos")]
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
    ) -> bool;
    fn ns_sync_stop();
    fn ns_sync_now();
    fn ns_sync_queue();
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

extern "C" fn fits(records: isize, size: isize, next: isize) -> bool {
    let n = |v: isize| usize::try_from(v).unwrap_or(usize::MAX);
    outbox::fits(n(records), n(size), n(next))
}

/// Whether this build carries the iCloud entitlement. A build without it must never touch CloudKit, which
/// would stop the app.
pub fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        #[cfg(target_os = "macos")]
        // SAFETY: takes nothing and reads the app's own signature.
        return unsafe { ns_sync_available() };
        #[cfg(not(target_os = "macos"))]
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
    #[cfg(target_os = "macos")]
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
            )
        };
        if started { Ok(()) } else { Err(AppError::Storage) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, data, blobs, on_fetched as Fetched, on_sent as Sent, on_conflict as Conflict);
        let _ = (on_event as Event, fits as Fits);
        Err(AppError::Storage)
    }
}

/// Stops the engine. Nothing is sent or fetched until `start`.
pub fn stop() {
    #[cfg(target_os = "macos")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_stop() };
    }
}

/// Sends what is queued, then asks CloudKit for changes.
pub fn now() {
    #[cfg(target_os = "macos")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_now() };
    }
}

/// Tells the engine that the outbox has new records.
pub fn queue() {
    #[cfg(target_os = "macos")]
    if available() {
        // SAFETY: takes nothing.
        unsafe { ns_sync_queue() };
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
    }
    worker::run(link, shared, changed);
}
