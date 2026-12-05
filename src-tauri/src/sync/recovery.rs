//! The iCloud recovery record (spec, "Recovery record", owner decision 1): off unless the owner turns it on.
//!
//! When on, the keys zone holds the vault identity (`keys.json` without Touch ID) encrypted under a key
//! that Argon2id makes from the passphrase, at more than three times the cost of a normal wrap
//! (`Kdf::strong`). A new device with no other member can then restore the vault from iCloud with the
//! passphrase alone. The price: anyone who gets the record, Apple included, can try passphrases against it
//! without a device, so it is only as strong as the passphrase. Turning it on asks for a passphrase that
//! isn't weak, and the page shows how strong it is.
//!
//! Whether it is on travels in the keyring, so a passphrase change on any device writes it again.

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{keyring, rekey::KeyCloud, worker::Link};
use crate::{
    error::{AppError, Result},
    vault::{
        Vault,
        crypto::{Kdf, random},
    },
};

const FORMAT: u8 = 1;
const AAD: &[u8] = b"nura/recovery/v1";
/// The most a recovery record may hold. `keys.json` is under 2 KiB.
const MAX: usize = 64 * 1024;

/// The record's name in the keys zone. There is one per Apple Account.
pub fn name() -> String {
    hex::encode(Sha256::digest(b"nura/recovery/name/v1"))
}

#[serde_as]
#[derive(Serialize, Deserialize)]
struct Sealed {
    format: u8,
    kdf: Kdf,
    #[serde_as(as = "Base64")]
    nonce: [u8; 24],
    #[serde_as(as = "Base64")]
    data: Vec<u8>,
}

/// How hard a passphrase is to guess, as a rough count of bits, and the word for it. The page shows it
/// while the owner decides; `weak` can't turn the record on.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strength {
    pub bits: u32,
    pub label: &'static str,
}

/// A deliberately cautious guess: the characters used, at half their face value since people pick
/// patterns, or about 11 bits per word for a phrase of separate words, whichever is more. The page uses the
/// same rule (`src/lib/settings/strength.ts`).
pub fn strength(passphrase: &str) -> Strength {
    let has = |test: fn(&char) -> bool| passphrase.chars().any(|c| test(&c));
    let pool = [
        (has(char::is_ascii_lowercase), 26.0),
        (has(char::is_ascii_uppercase), 26.0),
        (has(char::is_ascii_digit), 10.0),
        (has(|c| !c.is_ascii_alphanumeric()), 33.0),
    ]
    .iter()
    .filter(|(used, _)| *used)
    .map(|(_, n)| n)
    .sum::<f64>()
    .max(1.0);
    let chars = passphrase.chars().count() as f64 * pool.log2() * 0.5;
    let words = passphrase.split_whitespace().filter(|w| w.chars().count() >= 3).count() as f64 * 11.0;
    let bits = chars.max(words).floor() as u32;
    let label = match bits {
        0..45 => "weak",
        45..60 => "fair",
        60..75 => "good",
        _ => "strong",
    };
    Strength { bits, label }
}

/// Encrypts the identity under the passphrase at the strong cost.
fn seal(identity: &serde_json::Value, passphrase: &str) -> Result<Vec<u8>> {
    let kdf = Kdf::strong();
    let key = kdf.derive(passphrase)?;
    let text = Zeroizing::new(serde_json::to_vec(identity).map_err(|_| AppError::Storage)?);
    let nonce: [u8; 24] = random();
    let data = XChaCha20Poly1305::new(key.bytes().into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: &text, aad: AAD })
        .map_err(|_| AppError::Storage)?;
    serde_json::to_vec(&Sealed { format: FORMAT, kdf, nonce, data }).map_err(|_| AppError::Storage)
}

/// The identity, or `None` when the passphrase is wrong.
fn open(bytes: &[u8], passphrase: &str) -> Result<Option<Zeroizing<String>>> {
    if bytes.len() > MAX {
        return Err(AppError::Damaged);
    }
    let sealed: Sealed = serde_json::from_slice(bytes).map_err(|_| AppError::Damaged)?;
    if sealed.format > FORMAT {
        return Err(AppError::NewerVersion);
    }
    if sealed.format != FORMAT {
        return Err(AppError::Damaged);
    }
    let key = sealed.kdf.derive(passphrase)?;
    let Ok(text) = XChaCha20Poly1305::new(key.bytes().into())
        .decrypt(XNonce::from_slice(&sealed.nonce), Payload { msg: &sealed.data, aad: AAD })
    else {
        return Ok(None);
    };
    let text = Zeroizing::new(text);
    let text = std::str::from_utf8(&text).map_err(|_| AppError::Damaged)?;
    Ok(Some(Zeroizing::new(text.to_owned())))
}

/// Whether the recovery record is on for this vault, as the keyring says.
pub fn on(vault: &Vault) -> Result<bool> {
    keyring::recovery(vault.require_open()?)
}

/// Turns the recovery record on: checks the passphrase and its strength, then writes the record.
pub fn turn_on(vault: &Vault, cloud: &dyn KeyCloud, passphrase: &str) -> Result<()> {
    let db = vault.require_open()?;
    if !super::enabled(db)? {
        return Err(AppError::KeyReset { problem: "off" });
    }
    vault.confirm_passphrase(passphrase)?;
    if strength(passphrase).label == "weak" {
        return Err(AppError::KeyReset { problem: "weak" });
    }
    write(vault, cloud, passphrase)?;
    keyring::note_recovery(db, true)?;
    super::worker::poke();
    Ok(())
}

/// Turns the recovery record off and deletes it from iCloud.
pub fn turn_off(vault: &Vault, cloud: &dyn KeyCloud) -> Result<()> {
    let db = vault.require_open()?;
    cloud.delete(&name())?;
    keyring::note_recovery(db, false)?;
    super::worker::poke();
    Ok(())
}

/// Writes the record from the vault's identity as it is now. A passphrase change or a key reset with the
/// record on calls this with the passphrase in use from then on.
pub fn write(vault: &Vault, cloud: &dyn KeyCloud, passphrase: &str) -> Result<()> {
    let identity = vault.identity_for_pairing()?;
    cloud.set(&name(), &seal(&identity, passphrase)?)
}

/// Whether iCloud holds a recovery record, for a device with no vault yet.
pub fn exists(cloud: &dyn KeyCloud) -> Result<bool> {
    Ok(cloud.get(&name())?.is_some())
}

/// Makes this device's vault from the recovery record and the passphrase, then starts sync on it, as
/// joining by pairing does. The vault is open afterwards.
pub fn restore(
    vault: &mut Vault,
    link: &Link,
    cloud: &dyn KeyCloud,
    passphrase: &str,
    me: impl Fn() -> keyring::Me,
) -> Result<super::folder::Config> {
    if vault.status().state != crate::vault::State::New {
        return Err(AppError::AlreadyExists);
    }
    let bytes = cloud.get(&name())?.ok_or(AppError::KeyReset { problem: "none" })?;
    let identity = vault.guarded(|| open(&bytes, passphrase))?;
    super::commands::join_finish(vault, link, &identity, passphrase, me)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strength_is_cautious_and_words_count() {
        assert_eq!(strength("abcdefghijklmn").label, "weak");
        assert_eq!(strength("orchard teacup sunday").label, "good");
        assert!(strength("orchard teacup sunday marble lantern").bits >= 75);
        // Cautious on purpose: random characters count at half their worth.
        assert_eq!(strength("Tr4!x#9qLm@2Zp&7Vw").label, "fair");
        assert_eq!(strength("Tr4!x#9qLm@2Zp&7Vw-Kd8%nQ3^").label, "strong");
        assert_eq!(strength("").bits, 0);
    }

    #[test]
    fn the_record_opens_with_its_passphrase_only_and_holds_no_plain_identity() {
        let identity = serde_json::json!({ "vault_id": "synthetic-vault-id", "kdf": "x" });
        let bytes = seal(&identity, "orchard teacup sunday").unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("synthetic-vault-id"));
        assert!(open(&bytes, "marble lantern tuesday").unwrap().is_none());
        let found = open(&bytes, "orchard teacup sunday").unwrap().unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&found).unwrap(), identity);
        let mut sealed: Sealed = serde_json::from_slice(&bytes).unwrap();
        assert_eq!((sealed.kdf.memory_kib(), sealed.kdf.iterations()), (256 * 1024, 10));
        sealed.data[0] ^= 1;
        let changed = serde_json::to_vec(&sealed).unwrap();
        assert!(open(&changed, "orchard teacup sunday").unwrap().is_none());
        assert_eq!(open(b"not json", "x").err(), Some(AppError::Damaged));
    }
}
