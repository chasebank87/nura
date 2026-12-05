//! THROWAWAY: M0 ticket 02 CloudKit spike. Never merged.
//! Starts the CKSyncEngine spike in swift/shared/CloudKitSpike.swift on launch. It needs no vault.
//! `NURA_CK_PUSH=1` also registers for remote notifications from Swift (default on iOS, off on
//! the Mac). `NURA_CK_LIMITS=1` runs the 250 x 64 KiB test. `NURA_CK_POLL=<s>` sets the poll.

// SAFETY: matches the `@_cdecl` function in swift/shared/CloudKitSpike.swift.
unsafe extern "C" {
    fn ns_ck_spike_start(mode: i32);
}

pub fn start() {
    let default = if cfg!(target_os = "ios") { "1" } else { "0" };
    let mode = std::env::var("NURA_CK_PUSH").unwrap_or_else(|_| default.into()) == "1";
    unsafe { ns_ck_spike_start(i32::from(mode)) };
}

/// The spike's settings, for a quick check from the page or the console.
#[tauri::command]
pub fn ck_spike_status() -> String {
    "ck spike: see `log show --predicate 'subsystem == \"nura.spike\"'`".into()
}
