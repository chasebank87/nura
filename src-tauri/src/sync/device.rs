//! Device identity (spec, "Device identity"). Each device has a random id that its clocks carry, kept in
//! the vault. A copy of the vault folder on another device, by hand, Migration Assistant or a device
//! backup, would carry the same id, and two devices with one id would overwrite each other's clocks.
//!
//! So the vault also keeps a random nonce, and the device keeps the same nonce in its Keychain as an item
//! that never leaves it (`ThisDeviceOnly`, never iCloud Keychain), named by the vault id and the vault's
//! folder. At each unlock with sync on, the two must match. A second folder of the same vault on the same
//! device is a copy too, so the folder is part of the name. When they don't, this is a copy: it takes a new device id and a new nonce, and joins the keyring
//! as a new member. The Keychain item holds only the nonce, never a key.

use rusqlite::{Connection, OptionalExtension};

use super::keyring::{self, Me};
use crate::{error::Result, vault::crypto::random};

/// What the check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checked {
    /// Sync is off, or this build has no Keychain to check against.
    Skipped,
    Same,
    /// The first check for this vault on this device: the nonce was made now.
    First,
    /// A copy: this device took a new id.
    Copied,
}

/// The Keychain item's name for the vault in `root`: its id and a hash of its folder.
pub fn account(vault_id: &str, root: &std::path::Path) -> String {
    use sha2::{Digest, Sha256};
    let folder = Sha256::digest(root.as_os_str().as_encoded_bytes());
    format!("{vault_id}/{}", hex::encode(&folder[..8]))
}

/// The device this app runs on: its name from the system, and its platform.
pub fn me() -> Me {
    let name = super::bridge::device_name().filter(|n| !n.trim().is_empty());
    #[cfg(target_os = "ios")]
    let (fallback, platform) = ("iPhone or iPad", "ios");
    #[cfg(not(target_os = "ios"))]
    let (fallback, platform) = ("Mac", "mac");
    Me { name: name.unwrap_or_else(|| fallback.to_owned()), platform: platform.to_owned() }
}

/// Checks the vault's nonce against this device's Keychain. Runs at every unlock while sync is on, before
/// anything is stamped. A failure leaves the id as it was.
pub fn check(db: &Connection, account: &str, me: impl FnOnce() -> Me) -> Result<Checked> {
    if !super::enabled(db)? {
        return Ok(Checked::Skipped);
    }
    let Some(kept) = keychain::get(account) else { return Ok(Checked::Skipped) };
    let ours: Option<String> =
        db.query_row("SELECT nonce FROM sync_device WHERE id = 1", [], |r| r.get(0)).optional()?;
    let found = match (&ours, &kept) {
        (Some(ours), Some(kept)) if ours == kept => Checked::Same,
        (None, _) => Checked::First,
        (Some(_), _) => Checked::Copied,
    };
    if found != Checked::Same {
        let nonce = hex::encode(random::<16>());
        // The Keychain first: if the vault write fails after it, the next unlock only takes one more id.
        if !keychain::set(account, &nonce) {
            return Ok(Checked::Skipped);
        }
        let tx = db.unchecked_transaction()?;
        if found == Checked::Copied {
            tx.execute("UPDATE sync_meta SET device_id = lower(hex(randomblob(8))) WHERE id = 1", [])?;
        }
        tx.execute(
            "INSERT INTO sync_device (id, nonce) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET nonce = excluded.nonce",
            [&nonce],
        )?;
        tx.commit()?;
        if found == Checked::Copied {
            // The clock functions carry the device id, so they are registered again with the new one.
            super::attach(db)?;
        }
    }
    keyring::enter(db, me)?;
    Ok(found)
}

/// The Keychain item that holds the nonce, by vault id. `get` gives `None` when this build has no
/// Keychain it can use, and `Some(None)` when there is no item.
mod keychain {
    #[cfg(not(test))]
    pub fn get(account: &str) -> Option<Option<String>> {
        super::super::bridge::nonce_get(account)
    }

    #[cfg(not(test))]
    pub fn set(account: &str, value: &str) -> bool {
        super::super::bridge::nonce_set(account, value)
    }

    #[cfg(test)]
    pub use super::tests::fake::{get, set};
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A Keychain per machine, by name. Each test thread is on the machine `default` until it moves.
    pub mod fake {
        use std::{cell::RefCell, collections::BTreeMap, sync::Mutex};

        static ITEMS: Mutex<BTreeMap<(String, String), String>> = Mutex::new(BTreeMap::new());

        thread_local! {
            static MACHINE: RefCell<String> = RefCell::new("default".into());
        }

        /// Moves this thread to another machine, with its own Keychain.
        pub fn on_machine(name: &str) {
            MACHINE.with(|m| *m.borrow_mut() = name.to_owned());
        }

        fn key(account: &str) -> (String, String) {
            (MACHINE.with(|m| m.borrow().clone()), account.to_owned())
        }

        pub fn get(account: &str) -> Option<Option<String>> {
            Some(ITEMS.lock().unwrap_or_else(|e| e.into_inner()).get(&key(account)).cloned())
        }

        pub fn set(account: &str, value: &str) -> bool {
            ITEMS.lock().unwrap_or_else(|e| e.into_inner()).insert(key(account), value.to_owned());
            true
        }
    }

    fn me() -> Me {
        Me { name: "Studio".into(), platform: "mac".into() }
    }

    #[test]
    fn a_copy_on_another_machine_takes_a_new_id_and_joins_the_keyring() {
        let mut db = crate::vault::db::memory();
        let vault = uuid::Uuid::new_v4().to_string();
        assert_eq!(check(&db, &vault, me).unwrap(), Checked::Skipped, "sync off");
        crate::sync::enable(&mut db).unwrap();
        let first = crate::sync::device_id(&db).unwrap();
        assert_eq!(check(&db, &vault, me).unwrap(), Checked::First);
        assert_eq!(check(&db, &vault, me).unwrap(), Checked::Same);
        assert_eq!(crate::sync::device_id(&db).unwrap(), first);
        fake::on_machine("other");
        assert_eq!(
            check(&db, &vault, || Me { name: "Copy".into(), platform: "mac".into() }).unwrap(),
            Checked::Copied
        );
        let second = crate::sync::device_id(&db).unwrap();
        assert_ne!(second, first);
        assert_eq!(check(&db, &vault, me).unwrap(), Checked::Same);
        // New stamps carry the new id.
        let stamp: String = db.query_row("SELECT nura_hlc()", [], |r| r.get(0)).unwrap();
        assert_eq!(crate::sync::hlc::Hlc::parse(&stamp).unwrap().device, second);
        let names: Vec<String> = keyring::list(&db).unwrap().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Studio", "Copy"]);
        fake::on_machine("default");
    }
}
