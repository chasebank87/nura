use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{AppError, Result};

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Key([u8; 32]);

impl Key {
    pub fn random() -> Self {
        Self(random())
    }

    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(*bytes)
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Derives an independent key for one purpose.
    pub fn derive(&self, salt: &[u8], purpose: &str) -> Self {
        let mut out = Self([0; 32]);
        Hkdf::<Sha256>::new(Some(salt), &self.0)
            .expand(purpose.as_bytes(), &mut out.0)
            .expect("32 bytes is a valid HKDF length");
        out
    }
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    getrandom::getrandom(&mut out).expect("system randomness");
    out
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize)]
pub struct Sealed {
    #[serde_as(as = "Base64")]
    nonce: [u8; 12],
    #[serde_as(as = "Base64")]
    data: Vec<u8>,
}

impl Sealed {
    pub fn new(key: &Key, aad: &[u8], secret: &Key) -> Self {
        let nonce = random();
        let data = Aes256Gcm::new(key.bytes().into())
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: secret.bytes(), aad })
            .expect("AES-GCM accepts 32 bytes");
        Self { nonce, data }
    }

    /// Fails for a wrong key, changed data or different authenticated data.
    pub fn open(&self, key: &Key, aad: &[u8]) -> Result<Key> {
        let plain = Zeroizing::new(
            Aes256Gcm::new(key.bytes().into())
                .decrypt(Nonce::from_slice(&self.nonce), Payload { msg: &self.data, aad })
                .map_err(|_| AppError::Damaged)?,
        );
        Ok(Key(plain.as_slice().try_into().map_err(|_| AppError::Damaged)?))
    }
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize)]
pub struct Kdf {
    #[serde_as(as = "Base64")]
    salt: [u8; 16],
    memory_kib: u32,
    iterations: u32,
    lanes: u32,
}

/// The most memory a passphrase check may use once sync is on, so the oldest supported iPhone (iPhone 12, 4 GB)
/// can open a wrap that any other device made (spec, "Argon2 on iOS").
pub const SYNC_MEMORY_KIB: u32 = 256 * 1024;
/// Memory left over for the rest of the app while Argon2 runs.
const HEADROOM: u64 = 64 * 1024 * 1024;

// SAFETY: `os_proc_available_memory` from <os/proc.h> in libSystem. It takes nothing.
#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn os_proc_available_memory() -> usize;
}

/// Whether Argon2 at `memory_kib` fits in `free` bytes with room for the app. iOS stops an app that goes
/// over its limit, so it is better to refuse first. `free` is 0 where the system doesn't say (the Mac and
/// the Simulator).
fn fits(free: u64, memory_kib: u32) -> bool {
    free == 0 || u64::from(memory_kib) * 1024 + HEADROOM <= free
}

fn free_memory() -> u64 {
    #[cfg(target_os = "ios")]
    // SAFETY: see the declaration.
    return unsafe { os_proc_available_memory() } as u64;
    #[cfg(not(target_os = "ios"))]
    0
}

impl Kdf {
    const MIN_MEMORY_KIB: u32 = 256 * 1024;
    // Bounds stop a changed key file from asking for unlimited memory or time.
    const MAX_MEMORY_KIB: u32 = 1024 * 1024;

    pub fn new() -> Self {
        Self { salt: random(), memory_kib: Self::MIN_MEMORY_KIB, iterations: 3, lanes: 4 }
    }

    /// The costliest settings an iPhone can still open: `SYNC_MEMORY_KIB` with the most iterations the bounds
    /// allow, more than three times a normal wrap. The iCloud recovery record uses them, because anyone who
    /// gets that record can try passphrases against it without a device.
    pub fn strong() -> Self {
        Self { salt: random(), memory_kib: SYNC_MEMORY_KIB, iterations: 10, lanes: 4 }
    }

    /// Settings for the same passphrase with memory at `SYNC_MEMORY_KIB` and more iterations to keep the cost,
    /// as far as the bounds allow. `None` when these already fit.
    pub fn capped(&self) -> Option<Self> {
        if self.memory_kib <= SYNC_MEMORY_KIB {
            return None;
        }
        let cost = u64::from(self.memory_kib) * u64::from(self.iterations);
        let iterations = cost.div_ceil(u64::from(SYNC_MEMORY_KIB)).clamp(3, 10) as u32;
        Some(Self { salt: random(), memory_kib: SYNC_MEMORY_KIB, iterations, lanes: self.lanes })
    }

    #[cfg(test)]
    pub fn with_memory(memory_kib: u32, iterations: u32) -> Self {
        Self { salt: random(), memory_kib, iterations, lanes: 4 }
    }

    #[cfg(test)]
    pub fn memory_kib(&self) -> u32 {
        self.memory_kib
    }

    #[cfg(test)]
    pub fn iterations(&self) -> u32 {
        self.iterations
    }

    /// Refuses settings outside the bounds, as a changed key file could hold.
    pub fn check(&self) -> Result<()> {
        let memory = Self::MIN_MEMORY_KIB..=Self::MAX_MEMORY_KIB;
        if !memory.contains(&self.memory_kib)
            || !(3..=10).contains(&self.iterations)
            || !(1..=16).contains(&self.lanes)
        {
            return Err(AppError::Damaged);
        }
        Ok(())
    }

    pub fn derive(&self, passphrase: &str) -> Result<Key> {
        self.check()?;
        if !fits(free_memory(), self.memory_kib) {
            return Err(AppError::LowMemory);
        }
        let params = argon2::Params::new(self.memory_kib, self.iterations, self.lanes, Some(32))
            .map_err(|_| AppError::Damaged)?;
        // The working memory can rebuild the key, so it is wiped too.
        let mut memory = Zeroizing::new(vec![argon2::Block::default(); params.block_count()]);
        let mut out = Key([0; 32]);
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
            .hash_password_into_with_memory(
                passphrase.as_bytes(),
                &self.salt,
                &mut out.0,
                memory.as_mut_slice(),
            )
            .map_err(|_| AppError::Storage)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_caps_memory_and_keeps_the_cost_with_more_iterations() {
        let new = Kdf::new();
        assert!(new.capped().is_none(), "new wraps already fit");
        let big = Kdf { salt: [1; 16], memory_kib: 1024 * 1024, iterations: 3, lanes: 4 };
        let capped = big.capped().unwrap();
        assert_eq!((capped.memory_kib, capped.iterations, capped.lanes), (SYNC_MEMORY_KIB, 10, 4));
        assert_ne!(capped.salt, big.salt);
        capped.check().unwrap();
        let half = Kdf { salt: [1; 16], memory_kib: 512 * 1024, iterations: 3, lanes: 1 };
        assert_eq!(half.capped().unwrap().iterations, 6);
    }

    #[test]
    fn a_passphrase_check_that_would_not_fit_in_memory_is_refused_first() {
        assert!(fits(0, 1024 * 1024), "unknown means try");
        let mib = 1024 * 1024;
        assert!(fits(320 * mib, SYNC_MEMORY_KIB));
        assert!(!fits(300 * mib, SYNC_MEMORY_KIB), "256 MiB plus 64 MiB of room");
        assert!(!fits(1024 * mib, 1024 * 1024));
    }

    #[test]
    fn hkdf_matches_rfc_5869_case_1() {
        let ikm = [0x0b; 22];
        let salt = hex::decode("000102030405060708090a0b0c").unwrap();
        let info = hex::decode("f0f1f2f3f4f5f6f7f8f9").unwrap();
        let mut out = [0; 42];
        Hkdf::<Sha256>::new(Some(&salt), &ikm).expand(&info, &mut out).unwrap();
        assert_eq!(
            hex::encode(out),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
    }

    #[test]
    fn sealed_key_rejects_wrong_key_context_and_changes() {
        let (key, secret) = (Key::random(), Key::random());
        let mut sealed = Sealed::new(&key, b"vault", &secret);
        assert_eq!(sealed.open(&key, b"vault").unwrap().bytes(), secret.bytes());
        assert!(sealed.open(&Key::random(), b"vault").is_err());
        assert!(sealed.open(&key, b"field").is_err());
        sealed.data[0] ^= 1;
        assert!(sealed.open(&key, b"vault").is_err());
    }

    #[test]
    fn purposes_give_different_keys() {
        let key = Key::random();
        assert_ne!(key.derive(b"id", "a").bytes(), key.derive(b"id", "b").bytes());
    }

    #[test]
    fn weakened_kdf_is_refused() {
        let mut kdf = Kdf::new();
        kdf.memory_kib = 1024;
        assert_eq!(kdf.derive("anything").err(), Some(AppError::Damaged));
    }
}
