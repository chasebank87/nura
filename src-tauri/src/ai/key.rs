//! This device's OpenRouter key (spec §6.4).
//!
//! The key lives in this device's Keychain, through `swift/shared/AiKey.swift`, and nowhere else: not in
//! the vault, a backup, sync, an `ai_egress` row or Rust state. Swift adds it to each request.
//!
//! The user connects in one of two ways. "Connect" opens OpenRouter's sign-in page in the system browser
//! (PKCE, no callback address), and the user pastes the code it shows. Or the user pastes a key. Either
//! way the Settings field goes to `ai_key_save`, which hands it straight to Swift and zeroizes its copy.
//! Swift trades a code for a key itself, so that key never reaches Rust. Then Swift asks OpenRouter about
//! the key, Rust refuses a management key, and only a key that passed is stored.

use std::{ffi::c_void, sync::Mutex};

use serde::Serialize;
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use super::transport::{self, Failure, Route, Transport};
use crate::{
    app::{App, blocking},
    error::Result,
};

/// How long after saving a key Settings asks the user to replace it.
pub const ROTATE_SECONDS: i64 = 365 * 24 * 3600;
/// The longest text the field takes. A key or a code is far shorter.
const LONGEST: usize = 512;
/// How OpenRouter keys begin. Anything else pasted is a code.
const KEY_PREFIX: &[u8] = b"sk-or-";

/// The Keychain and the sign-in, so tests can stand in for them.
pub trait Keys: Send + Sync {
    /// Starts a sign-in and returns the page's address. Opens it in the system browser when `open`.
    fn begin(&self, open: bool) -> Option<String>;
    /// Holds a pasted key for its check. Makes no request.
    fn stage(&self, key: &[u8]) -> bool;
    /// Trades a code for a key, which Swift holds for its check. 200, an HTTP status or a Swift outcome.
    fn exchange(&self, code: &[u8]) -> i32;
    /// Asks OpenRouter about the key that waits. 200 with the key's limits and kind, or a status.
    fn check(&self) -> (i32, Vec<u8>);
    /// Stores the key that waits. 0 when stored.
    fn commit(&self) -> i32;
    /// Forgets the key that waits.
    fn discard(&self);
    /// Deletes the stored key.
    fn remove(&self) -> bool;
    /// When the stored key was saved, in Unix seconds. `None` when the Keychain can't be read, and
    /// `Some(None)` when there is no key.
    fn saved(&self) -> Option<Option<i64>>;
}

/// The two ways in. Both are plain text with no spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pasted {
    Key,
    Code,
}

/// What the field holds, without the spaces around it. `None` for empty, long or unprintable text.
fn pasted(input: &[u8]) -> Option<(Pasted, &[u8])> {
    let text = input.trim_ascii();
    if text.is_empty() || text.len() > LONGEST || !text.iter().all(u8::is_ascii_graphic) {
        return None;
    }
    Some((if text.starts_with(KEY_PREFIX) { Pasted::Key } else { Pasted::Code }, text))
}

/// Why a key wasn't saved. Nothing was stored in each case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// The field is empty, or holds text that is neither a key nor a code.
    Unreadable,
    /// A code, but no sign-in was started on this device since the app opened.
    NotStarted,
    /// OpenRouter refused the code: it is wrong, used or expired.
    BadCode,
    /// OpenRouter refused the key.
    BadKey,
    /// A management key, which can make and delete keys. Nura takes only a regular key.
    ManagementKey,
    /// OpenRouter couldn't be reached, or answered with something else. `failure` says which.
    Unreachable,
    /// The Keychain refused to store the key.
    Keychain,
}

/// The key's limits from `GET /api/v1/key`. Amounts are US dollars. A null `limit_reset` means the limit
/// is the key's total, not one that resets.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Limits {
    pub limit: Option<f64>,
    pub limit_remaining: Option<f64>,
    /// `daily`, `weekly` or `monthly`, as OpenRouter names it, or `None`.
    pub limit_reset: Option<String>,
    /// RFC 3339, or `None` for a key that doesn't expire.
    pub expires_at: Option<String>,
}

fn amount(value: &Value) -> Option<f64> {
    value.as_f64().filter(|a| a.is_finite())
}

/// Reads the limits from the key's data. Text that isn't the expected shape is left out.
fn limits(data: &Value) -> Limits {
    let reset = data["limit_reset"]
        .as_str()
        .filter(|r| !r.is_empty() && r.len() <= 16 && r.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
    let expires = data["expires_at"].as_str().filter(|e| chrono::DateTime::parse_from_rfc3339(e).is_ok());
    Limits {
        limit: amount(&data["limit"]),
        limit_remaining: amount(&data["limit_remaining"]),
        limit_reset: reset.map(str::to_owned),
        expires_at: expires.map(str::to_owned),
    }
}

/// Whether the key's data says it is a management key (OpenRouter's earlier name was provisioning key).
fn management(data: &Value) -> bool {
    data["is_management_key"].as_bool() == Some(true) || data["is_provisioning_key"].as_bool() == Some(true)
}

/// The stored key, for Settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct KeyStatus {
    /// When it was saved, in Unix seconds. `None` when there is no key.
    pub saved_at: Option<i64>,
    /// Whether a year has passed since it was saved, so Settings asks the user to replace it.
    pub remind: bool,
    pub limits: Option<Limits>,
    /// Why there are no limits: `no_key` when there is no key, or why OpenRouter didn't answer.
    pub failure: Option<Failure>,
}

/// Whether Settings asks the user to replace a key saved at `saved`.
pub fn remind(saved: i64, now: i64) -> bool {
    now.saturating_sub(saved) >= ROTATE_SECONDS
}

/// What `ai_key_save` did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Saving {
    Saved { key: KeyStatus },
    Refused { reason: Refusal, failure: Option<Failure> },
}

fn refused(reason: Refusal, failure: Option<Failure>) -> Saving {
    Saving::Refused { reason, failure }
}

/// What a status from Swift means while connecting: a Swift outcome, or an HTTP status.
fn unreachable(status: i32) -> Saving {
    let failure =
        transport::swift_failure(status).unwrap_or_else(|| transport::status_failure(status as u16, &[]));
    refused(Refusal::Unreachable, Some(failure))
}

/// Hands the pasted key or code to Swift and zeroizes `input` straight after. Then checks the key with
/// OpenRouter, refuses a management key, and stores only a key that passed.
pub fn save(keys: &dyn Keys, input: &mut Zeroizing<Vec<u8>>, now: i64) -> Saving {
    let staged = match pasted(input) {
        None => Err(refused(Refusal::Unreadable, None)),
        Some((Pasted::Key, key)) => {
            if keys.stage(key) {
                Ok(())
            } else {
                Err(refused(Refusal::Unreadable, None))
            }
        }
        Some((Pasted::Code, code)) => match keys.exchange(code) {
            200 => Ok(()),
            -9 => Err(refused(Refusal::NotStarted, None)),
            // A wrong, used or expired code.
            400 | 401 | 403 | 404 | 409 | 410 => Err(refused(Refusal::BadCode, None)),
            status => Err(unreachable(status)),
        },
    };
    input.zeroize();
    if let Err(refusal) = staged {
        keys.discard();
        return refusal;
    }
    let (status, reply) = keys.check();
    let reply = Zeroizing::new(reply);
    let checked = match status {
        200 => match serde_json::from_slice::<Value>(&reply) {
            Ok(data) if management(&data) => Err(refused(Refusal::ManagementKey, None)),
            Ok(data) if data.is_object() => Ok(limits(&data)),
            _ => Err(refused(Refusal::Unreachable, Some(Failure::Malformed))),
        },
        401 | 403 => Err(refused(Refusal::BadKey, None)),
        status => Err(unreachable(status)),
    };
    let limits = match checked {
        Ok(limits) => limits,
        Err(refusal) => {
            keys.discard();
            return refusal;
        }
    };
    if keys.commit() != 0 {
        keys.discard();
        return refused(Refusal::Keychain, None);
    }
    let saved_at = keys.saved().flatten().unwrap_or(now);
    Saving::Saved {
        key: KeyStatus {
            saved_at: Some(saved_at),
            remind: remind(saved_at, now),
            limits: Some(limits),
            failure: None,
        },
    }
}

/// The stored key's saved time and limits. With no key, no request is made. While the assistant is off
/// on this device (`on` false) nothing asks OpenRouter either: the status has the saved time only.
pub fn status(keys: &dyn Keys, t: &dyn Transport, now: i64, on: bool) -> KeyStatus {
    let Some(Some(saved)) = keys.saved() else {
        return KeyStatus { failure: Some(Failure::NoKey), ..KeyStatus::default() };
    };
    let mut out = KeyStatus { saved_at: Some(saved), remind: remind(saved, now), ..KeyStatus::default() };
    if !on {
        return out;
    }
    match transport::call(t, transport::next_id(), Route::Key) {
        Ok(reply) => out.limits = Some(limits(&reply["data"])),
        Err(failure) => out.failure = Some(failure),
    }
    out
}

// MARK: Swift

type Chunk = extern "C" fn(*mut c_void, *const u8, isize);

// SAFETY: these match swift/shared/AiKey.swift and the key section of AiRequest.swift. Byte arguments are
// copied by Swift during the call. Replies go to `take` with the `Vec<u8>` passed as context.
unsafe extern "C" {
    fn ns_ai_key_begin(open: bool, context: *mut c_void, out: Chunk) -> bool;
    fn ns_ai_key_stage(bytes: *const u8, len: isize) -> bool;
    fn ns_ai_key_exchange(bytes: *const u8, len: isize) -> i32;
    fn ns_ai_key_check(context: *mut c_void, out: Chunk) -> i32;
    fn ns_ai_key_commit(test: bool) -> i32;
    fn ns_ai_key_discard();
    fn ns_ai_key_remove(test: bool) -> bool;
    fn ns_ai_key_saved(test: bool) -> i64;
}

/// Copies a reply into the `Vec<u8>` passed as context.
extern "C" fn take(context: *mut c_void, data: *const u8, len: isize) {
    if context.is_null() || data.is_null() || len <= 0 {
        return;
    }
    // SAFETY: `context` is the `&mut Vec<u8>` the caller passed for this call only, and `data` holds `len`
    // bytes for the length of this call.
    let out = unsafe { &mut *(context as *mut Vec<u8>) };
    out.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len as usize) });
}

/// This device's Keychain, through Swift. `test` uses a separate item that tests clean up.
pub struct Keychain {
    test: bool,
}

/// The app's key.
pub const DEVICE: Keychain = Keychain { test: false };

impl Keys for Keychain {
    fn begin(&self, open: bool) -> Option<String> {
        let mut out: Vec<u8> = vec![];
        // SAFETY: `take` copies into `out`, which outlives the call.
        let ok = unsafe { ns_ai_key_begin(open, &mut out as *mut Vec<u8> as *mut c_void, take) };
        ok.then(|| String::from_utf8(out).ok()).flatten()
    }

    fn stage(&self, key: &[u8]) -> bool {
        // SAFETY: the bytes outlive the call, and Swift copies them.
        unsafe { ns_ai_key_stage(key.as_ptr(), key.len() as isize) }
    }

    fn exchange(&self, code: &[u8]) -> i32 {
        // SAFETY: the bytes outlive the call, and Swift copies them.
        unsafe { ns_ai_key_exchange(code.as_ptr(), code.len() as isize) }
    }

    fn check(&self) -> (i32, Vec<u8>) {
        let mut out: Vec<u8> = vec![];
        // SAFETY: `take` copies into `out`, which outlives the call.
        let status = unsafe { ns_ai_key_check(&mut out as *mut Vec<u8> as *mut c_void, take) };
        (status, out)
    }

    fn commit(&self) -> i32 {
        // SAFETY: takes a flag.
        unsafe { ns_ai_key_commit(self.test) }
    }

    fn discard(&self) {
        // SAFETY: takes nothing.
        unsafe { ns_ai_key_discard() }
    }

    fn remove(&self) -> bool {
        // SAFETY: takes a flag.
        unsafe { ns_ai_key_remove(self.test) }
    }

    fn saved(&self) -> Option<Option<i64>> {
        // SAFETY: takes a flag.
        match unsafe { ns_ai_key_saved(self.test) } {
            0 => Some(None),
            at if at > 0 => Some(Some(at)),
            _ => None,
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

// MARK: commands

/// Opens OpenRouter's sign-in page in the system browser. The page shows a code to paste.
#[tauri::command]
pub async fn ai_key_connect(shared: App<'_>) -> Result<bool> {
    blocking(&shared, |s, _| {
        s.vault().require_open()?;
        Ok(DEVICE.begin(true).is_some())
    })
    .await
}

static SAVING: Mutex<()> = Mutex::new(());

/// Saves the key or code pasted in Settings. The text goes straight to Swift and is zeroized here.
#[tauri::command]
pub async fn ai_key_save(shared: App<'_>, input: String) -> Result<Saving> {
    let mut input = Zeroizing::new(input.into_bytes());
    blocking(&shared, move |s, _| {
        s.vault().require_open()?;
        // Swift holds one waiting key, so one save runs at a time.
        let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        Ok(save(&DEVICE, &mut input, now()))
    })
    .await
}

/// The stored key's saved time and limits, for Settings.
#[tauri::command]
pub async fn ai_key_status(shared: App<'_>) -> Result<KeyStatus> {
    blocking(&shared, |s, _| {
        let on = super::enabled(s.vault().require_open()?)?;
        Ok(status(&DEVICE, &transport::OpenRouter, now(), on))
    })
    .await
}

/// "Remove key": deletes the Keychain item. Requests then fail with `no_key` until a new key is saved.
#[tauri::command]
pub async fn ai_key_remove(shared: App<'_>) -> Result<bool> {
    blocking(&shared, |s, _| {
        s.vault().require_open()?;
        Ok(DEVICE.remove())
    })
    .await
}

#[cfg(test)]
mod tests;
