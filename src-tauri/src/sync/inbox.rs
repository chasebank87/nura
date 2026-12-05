//! The inbox: fetched records wait in `sync/inbox/` as the ciphertext CloudKit holds, until the vault is
//! unlocked. The Swift callback only writes a file. The worker opens and applies them later.

use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
};

use rusqlite::Connection;

use super::{
    apply::{self, Applied, Devices},
    folder::{self, Folder, valid_name},
    keyring::{self, Keyring},
    keys::{SyncKeys, Zone},
    record::{self, Record, ZoneHeader},
    restore::Restoring,
};
use crate::error::{AppError, Result};

/// The most records one drain opens. A first sync of a large vault then applies in parts, and the vault is
/// free for the user between them.
pub const DRAIN_LIMIT: usize = 2000;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Keeps one fetched record. The file name starts with the time and a counter, so two fetches of the same
/// record never share a file, and it reaches the disk before CloudKit saves its change token.
pub fn on_fetched(folder: &Folder, name: &str, bytes: &[u8]) -> Result<()> {
    if !valid_name(name) {
        return Err(AppError::Storage);
    }
    folder.create()?;
    let at = super::hlc::wall_ms();
    let seq = SEQUENCE.fetch_add(1, Ordering::SeqCst);
    let file = format!("{at:013}-{seq:08}-{name}");
    folder::write(&folder.inbox().join(file), bytes, true)
}

/// The record name a file in the inbox holds, when the file is one the callback wrote.
fn name_of(file: &str) -> Option<&str> {
    let name = file.rsplit('-').next()?;
    (valid_name(name) && file.len() == 13 + 1 + 8 + 1 + 64).then_some(name)
}

/// What one drain did.
#[derive(Debug, Default)]
pub struct Drained {
    pub applied: Applied,
    /// Files that held no record this vault can open: damaged, another vault or another generation.
    pub damaged: usize,
    /// The zone header, when one came.
    pub header: Option<ZoneHeader>,
    /// The keyring, when one or more copies came, merged.
    pub keyring: Option<Keyring>,
    /// Whether files are left for the next drain.
    pub more: bool,
}

/// Opens and applies what waits in the inbox, oldest first, then removes the files it read. A failed
/// apply leaves every file for the next try.
/// During a restore, `restoring` names it, and records apply in restore mode (`restore`).
pub fn drain(
    folder: &Folder,
    db: &mut Connection,
    keys: &SyncKeys,
    devices: &Devices,
    restoring: Option<&Restoring>,
) -> Result<Drained> {
    let mut out = Drained::default();
    let mut files: Vec<String> = fs::read_dir(folder.inbox())
        .map(|entries| entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
        .unwrap_or_default();
    files.sort();
    if files.len() > DRAIN_LIMIT {
        files.truncate(DRAIN_LIMIT);
        out.more = true;
    }
    let zone = keys.zone_name(Zone::Data);
    let header = keys.header_name();
    let ring = keys.keyring_name();
    let mut records: Vec<Record> = vec![];
    let mut read = vec![];
    for file in files {
        let path = folder.inbox().join(&file);
        let Some(name) = name_of(&file) else {
            // A temporary file of a write that never finished, or something that isn't ours.
            if !file.ends_with(".tmp") {
                folder::remove(&path)?;
            }
            continue;
        };
        let bytes = fs::read(&path)?;
        if name == header {
            match record::open_header(keys, &zone, name, &bytes) {
                Ok(found) => out.header = Some(found),
                Err(_) => out.damaged += 1,
            }
        } else if name == ring {
            match keyring::open(keys, &zone, name, &bytes) {
                Ok(found) => {
                    out.keyring = Some(match out.keyring.take() {
                        Some(earlier) => earlier.merge(&found),
                        None => found,
                    })
                }
                Err(_) => out.damaged += 1,
            }
        } else {
            match record::open(keys, &zone, name, &bytes) {
                Ok(found) => records.push(found),
                Err(_) => out.damaged += 1,
            }
        }
        read.push(path);
    }
    if !records.is_empty() {
        out.applied = apply::apply_restoring(db, records, devices, restoring)?;
    }
    for path in read {
        folder::remove(&path)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_files_carry_their_record_name_and_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::new(dir.path().to_owned());
        let name = "e".repeat(64);
        on_fetched(&folder, &name, b"one").unwrap();
        on_fetched(&folder, &name, b"two").unwrap();
        let files: Vec<String> = fs::read_dir(folder.inbox())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| name_of(f) == Some(name.as_str())));
        assert!(on_fetched(&folder, "../../escape", b"x").is_err());
        assert_eq!(name_of("x-y"), None);
    }
}
