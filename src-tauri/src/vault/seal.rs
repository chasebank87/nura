//! Seals protected fields to the field key. Writing needs no check, reading needs the private half.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use super::{
    Vault,
    crypto::{Key, random},
    public_of,
};
use crate::error::{AppError, Result};

const FORMAT: u8 = 1;
const NONCE: usize = 12;
const HEAD: usize = 1 + 32 + NONCE;

/// Holds only what a write needs: the public half and the key for duplicate tags.
pub struct Sealer {
    vault_id: String,
    public: [u8; 32],
    tag: Key,
}

impl Sealer {
    fn aad(&self, customer: &str, field: &str) -> Vec<u8> {
        format!("nura/protected/v1/{}/{customer}/{field}", self.vault_id).into_bytes()
    }

    pub fn seal(&self, customer: &str, field: &str, plain: &str) -> Result<Vec<u8>> {
        let ephemeral = StaticSecret::from(random::<32>());
        let point = *PublicKey::from(&ephemeral).as_bytes();
        let shared = ephemeral.diffie_hellman(&PublicKey::from(self.public));
        if !shared.was_contributory() {
            return Err(AppError::Damaged);
        }
        let nonce = random::<NONCE>();
        let data = Aes256Gcm::new(wrapping(shared.as_bytes(), &point, &self.public).bytes().into())
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload { msg: plain.as_bytes(), aad: &self.aad(customer, field) },
            )
            .map_err(|_| AppError::Storage)?;
        let mut out = Vec::with_capacity(HEAD + data.len());
        out.push(FORMAT);
        out.extend_from_slice(&point);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&data);
        Ok(out)
    }

    /// Fails for a wrong key, changed data, or data that belongs to another customer or field.
    pub fn open(&self, key: &Key, customer: &str, field: &str, sealed: &[u8]) -> Result<Zeroizing<String>> {
        if sealed.len() <= HEAD || sealed[0] != FORMAT {
            return Err(AppError::Damaged);
        }
        let point: [u8; 32] = sealed[1..33].try_into().map_err(|_| AppError::Damaged)?;
        let shared = StaticSecret::from(*key.bytes()).diffie_hellman(&PublicKey::from(point));
        if !shared.was_contributory() {
            return Err(AppError::Damaged);
        }
        let plain = Aes256Gcm::new(wrapping(shared.as_bytes(), &point, &self.public).bytes().into())
            .decrypt(
                Nonce::from_slice(&sealed[33..HEAD]),
                Payload { msg: &sealed[HEAD..], aad: &self.aad(customer, field) },
            )
            .map(Zeroizing::new)
            .map_err(|_| AppError::Damaged)?;
        std::str::from_utf8(&plain).map(|s| Zeroizing::new(s.to_owned())).map_err(|_| AppError::Damaged)
    }

    /// A keyed HMAC, so equal values can be found without opening them.
    pub fn match_tag(&self, field: &str, plain: &str) -> Vec<u8> {
        let mut out = vec![0; 32];
        // Expanding one block is HMAC-SHA256 of the info with this key.
        Hkdf::<Sha256>::from_prk(self.tag.bytes())
            .expect("a 32 byte key fits")
            .expand_multi_info(&[field.as_bytes(), b"/", plain.as_bytes()], &mut out)
            .expect("32 bytes is a valid HKDF length");
        out
    }
}

fn wrapping(shared: &[u8; 32], point: &[u8; 32], public: &[u8; 32]) -> Key {
    let salt = [point.as_slice(), public.as_slice()].concat();
    Key::from_bytes(shared).derive(&salt, "nura/protected-field/v1")
}

impl Sealer {
    /// The sealer of a vault identity that isn't the open one yet: a key reset seals every protected value
    /// again to the new field key before the new keys take over.
    pub(super) fn of(vault_id: &str, public: [u8; 32], vault: &Key) -> Self {
        Self {
            tag: vault.derive(vault_id.as_bytes(), "nura/protected-match/v1"),
            public,
            vault_id: vault_id.to_owned(),
        }
    }
}

impl Vault {
    pub fn sealer(&self) -> Result<Sealer> {
        let open = self.open.as_ref().ok_or(AppError::Locked)?;
        let file = self.load_keys()?;
        file.check_tag(&open.key)?;
        Ok(Sealer::of(&file.vault_id, file.field_public, &open.key))
    }

    /// Releases the field key for one use. Wrong passphrases count toward the delay.
    pub fn field_from_passphrase(&self, passphrase: &str) -> Result<Key> {
        self.require_open()?;
        let file = self.load_keys()?;
        Ok(self.verify(&file, passphrase)?.field)
    }

    /// A key that Touch ID released must be the one that writes were sealed to.
    pub fn check_field_key(&self, key: &Key) -> Result<()> {
        let file = self.load_keys()?;
        if public_of(key) == file.field_public { Ok(()) } else { Err(AppError::Damaged) }
    }
}

#[cfg(test)]
pub fn test_sealer() -> (Sealer, Key) {
    let field = Key::random();
    (Sealer { vault_id: "v".into(), public: public_of(&field), tag: Key::random() }, field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_value_opens_only_for_its_own_customer_field_and_key() {
        let (sealer, key) = test_sealer();
        let sealed = sealer.seal("c1", "ssn", "123456789").unwrap();
        assert_eq!(sealer.open(&key, "c1", "ssn", &sealed).unwrap().as_str(), "123456789");
        assert!(!sealed.windows(9).any(|w| w == b"123456789"));
        assert!(sealer.open(&key, "c2", "ssn", &sealed).is_err());
        assert!(sealer.open(&key, "c1", "medicare_id", &sealed).is_err());
        assert!(sealer.open(&Key::random(), "c1", "ssn", &sealed).is_err());
        for at in [0, 5, 40, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[at] ^= 1;
            assert_eq!(sealer.open(&key, "c1", "ssn", &bad).err(), Some(AppError::Damaged), "{at}");
        }
        assert!(sealer.open(&key, "c1", "ssn", &sealed[..20]).is_err());
        assert_ne!(sealed, sealer.seal("c1", "ssn", "123456789").unwrap());
    }

    #[test]
    fn match_tag_is_stable_and_keyed() {
        let (one, _) = test_sealer();
        let (two, _) = test_sealer();
        assert_eq!(one.match_tag("ssn", "1"), one.match_tag("ssn", "1"));
        assert_ne!(one.match_tag("ssn", "1"), one.match_tag("medicare_id", "1"));
        assert_ne!(one.match_tag("ssn", "1"), two.match_tag("ssn", "1"));
    }

    #[test]
    fn each_read_needs_the_passphrase_and_it_works_after_a_move() {
        const PASS: &str = "orchard teacup sunday";
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create(PASS).unwrap();
        let sealed = vault.sealer().unwrap().seal("c1", "ssn", "123456789").unwrap();
        assert!(matches!(
            vault.field_from_passphrase("marble lantern friday"),
            Err(AppError::WrongPassphrase { .. })
        ));
        vault.lock();
        assert_eq!(vault.sealer().err(), Some(AppError::Locked));
        assert_eq!(vault.field_from_passphrase(PASS).err(), Some(AppError::Locked));
        // A copy on another Mac has the same key file and database, and no Secure Enclave key.
        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir(other.path().join("vault")).unwrap();
        for entry in std::fs::read_dir(dir.path().join("vault")).unwrap() {
            let path = entry.unwrap().path();
            std::fs::copy(&path, other.path().join("vault").join(path.file_name().unwrap())).unwrap();
        }
        let mut moved = Vault::new(other.path().to_owned()).unwrap();
        moved.unlock_passphrase(PASS).unwrap();
        let key = moved.field_from_passphrase(PASS).unwrap();
        moved.check_field_key(&key).unwrap();
        assert_eq!(moved.check_field_key(&Key::random()), Err(AppError::Damaged));
        let plain = moved.sealer().unwrap().open(&key, "c1", "ssn", &sealed).unwrap();
        assert_eq!(plain.as_str(), "123456789");
    }
}
