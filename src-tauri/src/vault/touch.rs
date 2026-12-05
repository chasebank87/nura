use std::ffi::{CString, c_char};

use p256::{PublicKey, ecdh::EphemeralSecret, elliptic_curve::sec1::ToEncodedPoint};
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use zeroize::Zeroizing;

use super::crypto::{Key, Sealed};
use crate::error::{AppError, Result};

// SAFETY: these match the `@_cdecl` functions in swift/macos/Bridge.swift and their iOS stand-ins in
// swift/ios. Each buffer is passed with its length, Swift keeps no pointer after returning, and
// `isize` is Swift's `Int`.
unsafe extern "C" {
    fn ns_se_available() -> bool;
    fn ns_se_create(
        blob: *mut u8,
        blob_cap: isize,
        blob_len: *mut isize,
        public: *mut u8,
        public_cap: isize,
        public_len: *mut isize,
    ) -> i32;
    fn ns_se_agree(
        blob: *const u8,
        blob_len: isize,
        peer: *const u8,
        peer_len: isize,
        reason: *const c_char,
        out: *mut u8,
        out_cap: isize,
    ) -> i32;
    fn ns_watch_session(callback: extern "C" fn(i32));
}

// SAFETY: this matches `ns_se_kind` in swift/ios/SecureEnclave.swift. It takes nothing.
#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn ns_se_kind() -> i32;
}

pub fn available() -> bool {
    unsafe { ns_se_available() }
}

/// Reports the app lifecycle to `callback` with a `lifecycle::Event` code. The Mac only ever sends "lock now".
pub fn watch_session(callback: extern "C" fn(i32)) {
    unsafe { ns_watch_session(callback) }
}

/// What this device calls its biometric unlock. Macs have Touch ID; an iPhone or iPad says which it has.
pub fn name() -> &'static str {
    static NAME: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(target_os = "ios")]
        // SAFETY: takes nothing and reads which sensor the device has.
        return biometry_name(unsafe { ns_se_kind() });
        #[cfg(not(target_os = "ios"))]
        biometry_name(1)
    })
}

/// The words for `ns_se_kind`'s answer. A device with none is worded as Face ID, which every current
/// iPhone has; it never offers the unlock anyway.
fn biometry_name(kind: i32) -> &'static str {
    match kind {
        1 => "Touch ID",
        3 => "Optic ID",
        _ => "Face ID",
    }
}

fn check(status: i32) -> Result<()> {
    match status {
        0 => Ok(()),
        1 => Err(AppError::TouchUnavailable),
        2 => Err(AppError::TouchCancelled),
        3 => Err(AppError::TouchInvalidated),
        5 => Err(AppError::Damaged),
        _ => Err(AppError::TouchFailed),
    }
}

/// A key that only the Secure Enclave can help open, after a fingerprint match.
#[serde_as]
#[derive(Clone, Serialize, Deserialize)]
pub struct TouchWrap {
    #[serde_as(as = "Base64")]
    blob: Vec<u8>,
    #[serde_as(as = "Base64")]
    ephemeral: Vec<u8>,
    sealed: Sealed,
}

impl TouchWrap {
    pub fn new(aad: &[u8], secret: &Key) -> Result<Self> {
        let mut blob = vec![0; 2048];
        let mut public = [0; 65];
        let (mut blob_len, mut public_len) = (0, 0);
        check(unsafe {
            ns_se_create(
                blob.as_mut_ptr(),
                blob.len() as isize,
                &mut blob_len,
                public.as_mut_ptr(),
                public.len() as isize,
                &mut public_len,
            )
        })?;
        blob.truncate(blob_len as usize);
        let enclave =
            PublicKey::from_sec1_bytes(&public[..public_len as usize]).map_err(|_| AppError::TouchFailed)?;
        let secret_key = EphemeralSecret::random(&mut OsRng);
        let ephemeral = secret_key.public_key().to_encoded_point(false).as_bytes().to_vec();
        let shared = secret_key.diffie_hellman(&enclave);
        let shared = Zeroizing::new(<[u8; 32]>::from(*shared.raw_secret_bytes()));
        let sealed = Sealed::new(&wrapping_key(&shared, &ephemeral), aad, secret);
        Ok(Self { blob, ephemeral, sealed })
    }

    pub fn open(&self, aad: &[u8], reason: &str) -> Result<Key> {
        let reason = CString::new(reason).map_err(|_| AppError::TouchFailed)?;
        let mut shared = Zeroizing::new([0; 32]);
        check(unsafe {
            ns_se_agree(
                self.blob.as_ptr(),
                self.blob.len() as isize,
                self.ephemeral.as_ptr(),
                self.ephemeral.len() as isize,
                reason.as_ptr(),
                shared.as_mut_ptr(),
                32,
            )
        })?;
        self.sealed.open(&wrapping_key(&shared, &self.ephemeral), aad)
    }
}

fn wrapping_key(shared: &[u8; 32], ephemeral: &[u8]) -> Key {
    Key::from_bytes(shared).derive(ephemeral, "nura/touch-wrap/v1")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Creating a key shows no prompt. Opening one needs a finger, so run it by hand:
    /// `cargo test touch_round_trip -- --ignored`
    #[test]
    #[ignore = "asks for a fingerprint"]
    fn touch_round_trip() {
        let secret = Key::random();
        let wrap = TouchWrap::new(b"test", &secret).unwrap();
        assert_eq!(wrap.open(b"test", "test Nura").unwrap().bytes(), secret.bytes());
        assert!(wrap.open(b"other", "test a refused context").is_err());
    }

    #[test]
    fn the_page_gets_the_name_the_device_uses() {
        assert_eq!(name(), "Touch ID", "every Mac with a sensor calls it Touch ID");
        assert_eq!([0, 1, 2, 3].map(biometry_name), ["Face ID", "Touch ID", "Face ID", "Optic ID"]);
    }

    #[test]
    fn damaged_enclave_key_is_refused_without_a_prompt() {
        if !available() {
            return;
        }
        let mut wrap = TouchWrap::new(b"test", &Key::random()).unwrap();
        wrap.blob.truncate(20);
        assert!(wrap.open(b"test", "test").is_err());
    }
}
