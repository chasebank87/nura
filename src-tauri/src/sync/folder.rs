//! The `sync/` folder beside the vault. It holds only ciphertext and transport state, never plaintext or a
//! key, so CloudKit can send and fetch while the vault is locked (spec, "Transport").
//!
//! - `config.json`: the zone names. Its presence means this device runs the transport.
//! - `outbox/<name>`: sealed records ready to send, written by Rust and read by Swift.
//! - `inbox/<seq>-<name>`: fetched sealed records, written by a Swift callback and applied by the worker.
//! - `sent/<name>`, `conflict/<name>`: what CloudKit answered, waiting for the vault to unlock.
//! - `fields/<name>`, `engine-state`: CloudKit's own state, which only Swift reads and writes.
//! - `status.json`: the last sync time and the last problem, for Settings.
//! - `blobs/`: pieces of document files on their way up or down, and what the blob zone holds (`blobs.rs`).
//!
//! Every record and zone name is 64 lowercase hex digits (an HMAC), and nothing else is used as a file name.

use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    error::{AppError, Result},
    vault::files,
};

/// The zone names this device sends to and fetches from. Names only, no keys.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub data_zone: String,
    pub blob_zone: String,
}

#[derive(Debug, Clone)]
pub struct Folder {
    root: PathBuf,
}

/// Whether `name` is a record or zone name: 64 lowercase hex digits. Names that come back from CloudKit are
/// checked with this before they touch a path.
pub fn valid_name(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Folder {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn outbox(&self) -> PathBuf {
        self.root.join("outbox")
    }

    pub fn inbox(&self) -> PathBuf {
        self.root.join("inbox")
    }

    pub fn sent(&self) -> PathBuf {
        self.root.join("sent")
    }

    pub fn conflicts(&self) -> PathBuf {
        self.root.join("conflict")
    }

    pub fn fields(&self) -> PathBuf {
        self.root.join("fields")
    }

    /// Document file pieces and their state, one folder per part (`blobs::Part`).
    pub fn blobs(&self) -> PathBuf {
        self.root.join("blobs")
    }

    pub fn status_path(&self) -> PathBuf {
        self.root.join("status.json")
    }

    fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    /// Makes the folder and its parts, readable by this user only.
    pub fn create(&self) -> Result<()> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        for dir in
            [self.root.clone(), self.outbox(), self.inbox(), self.sent(), self.conflicts(), self.fields()]
        {
            builder.create(&dir)?;
        }
        for part in super::blobs::Part::ALL {
            builder.create(self.blobs().join(part.dir()))?;
        }
        // On iOS, CloudKit must reach this folder while the device is locked. New files take its class.
        crate::vault::protect::sync_folder(&self.root);
        Ok(())
    }

    pub fn config(&self) -> Option<Config> {
        let text = fs::read(self.config_path()).ok()?;
        let config: Config = serde_json::from_slice(&text).ok()?;
        (valid_name(&config.data_zone) && valid_name(&config.blob_zone)).then_some(config)
    }

    pub fn save_config(&self, config: &Config) -> Result<()> {
        self.create()?;
        let text = serde_json::to_vec(config).map_err(|_| AppError::Storage)?;
        files::replace(&self.config_path(), &text)
    }

    /// Stops the transport on this device. The vault keeps sync on, so turning it on again sends everything.
    pub fn forget_config(&self) -> Result<()> {
        match fs::remove_file(self.config_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Removes everything in the folder: transport state left by an earlier vault in this data folder.
    pub fn reset(&self) -> Result<()> {
        match fs::remove_dir_all(&self.root) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => self.create(),
        }
    }

    /// The names of the files in `dir` that are record names, sorted.
    pub fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| valid_name(n))
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    /// Removes every file in one part of the folder.
    pub fn clear(dir: &Path) -> Result<()> {
        let Ok(entries) = fs::read_dir(dir) else { return Ok(()) };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

/// Writes a file in one step: a crash leaves the old content or the new, never part. `durable` waits for
/// the disk, which a fetched record needs before CloudKit moves its change token past it.
pub fn write(path: &Path, bytes: &[u8], durable: bool) -> Result<()> {
    if durable {
        return files::replace(path, bytes);
    }
    let temporary = path.with_extension("tmp");
    let mut file =
        fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    file.write_all(bytes)?;
    drop(file);
    fs::rename(&temporary, path)?;
    Ok(())
}

/// Removes a file that may already be gone.
pub fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hmac_names_are_file_names() {
        assert!(valid_name(&"a".repeat(64)));
        assert!(valid_name(&"0123456789abcdef".repeat(4)));
        for bad in
            ["", "../x", &"A".repeat(64), &"a".repeat(63), &"a".repeat(65), &format!("{}/", "a".repeat(63))]
        {
            assert!(!valid_name(bad), "{bad}");
        }
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::new(dir.path().join("sync"));
        folder.create().unwrap();
        for name in ["x", "notes.txt", &"b".repeat(64), &"a".repeat(64)] {
            fs::write(folder.outbox().join(name), b"").unwrap();
        }
        assert_eq!(Folder::names(&folder.outbox()), ["a".repeat(64), "b".repeat(64)]);
        assert_eq!(folder.config(), None);
        let config = Config { data_zone: "c".repeat(64), blob_zone: "d".repeat(64) };
        folder.save_config(&config).unwrap();
        assert_eq!(folder.config(), Some(config));
        folder.forget_config().unwrap();
        folder.forget_config().unwrap();
        assert_eq!(folder.config(), None);
    }
}
