//! The sync keys of one generation, derived from the vault key, and the names CloudKit sees.
//!
//! Each key is HKDF-SHA256 over the vault key with `vault_id` as salt, like every other key the vault
//! derives (`vault::crypto::Key::derive`). The label names the purpose and the generation, which re-keying
//! raises by one. Record and zone names are HMAC-SHA256 under the name key, so CloudKit never sees a table
//! name or a row id.

use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::vault::crypto::Key;

/// The generation a vault starts at. Re-keying moves to the next one.
pub const FIRST_GENERATION: u32 = 1;

/// The two zones of a vault: one for records, one for document files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Data,
    Blobs,
}

impl Zone {
    fn label(self) -> &'static str {
        match self {
            Zone::Data => "data",
            Zone::Blobs => "blobs",
        }
    }
}

/// The keys of one generation. Each `Key` is wiped when this is dropped.
pub struct SyncKeys {
    vault_id: String,
    generation: u32,
    /// Encrypts records, the zone header and later the keyring.
    pub(super) record: Key,
    /// Names records and zones.
    name: Key,
    /// Wraps file keys for the blob zone, if a later ticket needs it. Document files are already ciphertext.
    blob: Key,
}

impl SyncKeys {
    pub fn derive(vault: &Key, vault_id: &str, generation: u32) -> Self {
        let salt = vault_id.as_bytes();
        Self {
            vault_id: vault_id.to_owned(),
            generation,
            record: vault.derive(salt, &format!("nura/sync/record/{generation}")),
            name: vault.derive(salt, &format!("nura/sync/name/{generation}")),
            blob: vault.derive(salt, &format!("nura/sync/blob/{generation}")),
        }
    }

    pub fn vault_id(&self) -> &str {
        &self.vault_id
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// `HMAC(name key, text)` as 64 lowercase hex digits.
    fn name_of(&self, text: &str) -> String {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(self.name.bytes()).expect("HMAC takes any key length");
        mac.update(text.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    /// The record name of one row: `HMAC(name key, "table:id")`. Table names hold no colon.
    pub fn record_name(&self, table: &str, id: &str) -> String {
        self.name_of(&format!("{table}:{id}"))
    }

    /// The zone name: `HMAC(name key, "data")` or `HMAC(name key, "blobs")`.
    pub fn zone_name(&self, zone: Zone) -> String {
        self.name_of(zone.label())
    }

    /// The name of the record in the data zone that holds `sync_format` and `min_reader`. It has no colon,
    /// so no row can take it.
    pub fn header_name(&self) -> String {
        self.name_of("header")
    }

    /// The name of the keyring record in the data zone. Like the header's, it has no colon.
    pub fn keyring_name(&self) -> String {
        self.name_of("keyring")
    }

    /// The name of the re-key record that a reset of these keys leaves in the keys zone (`rekey`). Devices
    /// that still hold these keys find the next generation under it.
    pub fn rekey_name(&self) -> String {
        self.name_of("rekey")
    }

    /// The record name of one piece of a stored document file in the blob zone: `HMAC(name key,
    /// "file:<file>:<n>")`, counting from 0. No table is called `file`, so no row can take it.
    pub fn chunk_name(&self, file: &str, n: u32) -> String {
        self.name_of(&format!("file:{file}:{n}"))
    }

    /// The same keys under another vault id and generation, so a test can change only the AAD.
    #[cfg(test)]
    pub(super) fn with_context(&self, vault_id: &str, generation: u32) -> Self {
        Self {
            vault_id: vault_id.to_owned(),
            generation,
            record: self.record.clone(),
            name: self.name.clone(),
            blob: self.blob.clone(),
        }
    }

    #[cfg(test)]
    pub(super) fn blob(&self) -> &Key {
        &self.blob
    }
}

#[cfg(test)]
mod tests {
    use hkdf::Hkdf;

    use super::*;

    const VAULT_ID: &str = "0b7c3f4e-2a51-4c1e-9d0e-5f6a7b8c9d01";

    #[test]
    fn keys_are_hkdf_of_the_vault_key_with_the_spec_labels() {
        let vault = Key::from_bytes(&[7; 32]);
        let keys = SyncKeys::derive(&vault, VAULT_ID, 3);
        for (label, key) in [
            ("nura/sync/record/3", &keys.record),
            ("nura/sync/name/3", &keys.name),
            ("nura/sync/blob/3", keys.blob()),
        ] {
            let mut expect = [0; 32];
            Hkdf::<Sha256>::new(Some(VAULT_ID.as_bytes()), &[7; 32])
                .expand(label.as_bytes(), &mut expect)
                .unwrap();
            assert_eq!(key.bytes(), &expect, "{label}");
        }
        assert_eq!(keys.generation(), 3);
        assert_eq!(keys.vault_id(), VAULT_ID);
        let next = SyncKeys::derive(&vault, VAULT_ID, 4);
        assert_ne!(next.record.bytes(), keys.record.bytes());
        assert_ne!(keys.record.bytes(), keys.name.bytes());
        let other = SyncKeys::derive(&vault, "another vault", 3);
        assert_ne!(other.record.bytes(), keys.record.bytes());
    }

    #[test]
    fn names_are_hmac_sha256_hex_and_differ_per_generation() {
        let keys = SyncKeys::derive(&Key::from_bytes(&[7; 32]), VAULT_ID, 1);
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(keys.name.bytes()).unwrap();
        mac.update(b"customer:c-1");
        assert_eq!(keys.record_name("customer", "c-1"), hex::encode(mac.finalize().into_bytes()));
        let name = keys.record_name("customer", "c-1");
        assert_eq!(name.len(), 64);
        assert!(name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        let names = [
            keys.zone_name(Zone::Data),
            keys.zone_name(Zone::Blobs),
            keys.header_name(),
            keys.keyring_name(),
            keys.rekey_name(),
            keys.record_name("customer", "c-2"),
            name.clone(),
        ];
        for (n, a) in names.iter().enumerate() {
            assert!(names[n + 1..].iter().all(|b| a != b));
        }
        let next = SyncKeys::derive(&Key::from_bytes(&[7; 32]), VAULT_ID, 2);
        assert_ne!(next.record_name("customer", "c-1"), name);
        assert_ne!(next.zone_name(Zone::Data), keys.zone_name(Zone::Data));
    }

    /// RFC 4231 test case 2, so the HMAC crate is wired the standard way.
    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(b"Jefe").unwrap();
        mac.update(b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(mac.finalize().into_bytes()),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
