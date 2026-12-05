//! Encrypted files. Content is never written to disk unencrypted, except by `export`.
//!
//! A stored file is `MAGIC` followed by sealed chunks. Each chunk is tied to the file id, its number
//! and whether it is the last one, so moved, missing or added chunks fail. Every file has its own random
//! key, so the chunk number alone is a safe nonce.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use chacha20poly1305::{
    AeadCore, AeadInPlace, KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, OsRng, Payload},
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{attempts::now, crypto::Key, files::sync_parent};
use crate::error::{AppError, Reason, Result, invalid};

const MAGIC: &[u8; 8] = b"NSFILE01";
const CHUNK: usize = 256 * 1024;
const TAG: usize = 16;
/// 250 MB, counted the way Finder does.
pub const MAX_SIZE: u64 = 250_000_000;
const QUARANTINE_SECONDS: u64 = 30 * 24 * 60 * 60;
/// While this file exists in the vault folder, cleanup does nothing. Restoring a database snapshot must
/// create it, because an older database doesn't know about newer files.
pub const HOLD: &str = "keep-unlisted-files";
const PURGED: &str = "purged_file:";
const EXPORTING: &str = "exporting:";

/// Asked between chunks. False stops the work, for example because the vault locked.
pub type Alive<'a> = &'a dyn Fn() -> bool;

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    key: Key,
}

/// An encrypted file that no record uses yet. Dropping it deletes it, unless it was published.
pub struct Staged {
    pub file: String,
    pub wrapped: Vec<u8>,
    pub size: u64,
    pub sha256: String,
    /// The first bytes, to recognize the type.
    pub head: Zeroizing<Vec<u8>>,
    path: PathBuf,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Files on their way in or out. It belongs to an open vault, so locking drops it.
#[derive(Default)]
pub struct Desk {
    pub waiting: HashMap<String, Waiting>,
    pub exports: HashMap<String, Export>,
    /// CMS zips or folders picked for a plan data import, by token.
    pub cms_files: HashMap<String, PathBuf>,
}

pub struct Waiting {
    pub name: String,
    pub path: PathBuf,
    pub staged: Option<Staged>,
}

pub struct Export {
    pub folder: PathBuf,
    /// Version ids.
    pub versions: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clash {
    Refuse,
    Rename,
    Replace,
}

impl Store {
    pub fn new(vault: &Path, key: Key) -> Self {
        Self { root: vault.to_owned(), key }
    }

    /// The same key in a folder of its own, for scanned pages that no record uses yet.
    pub fn nested(&self, name: &str) -> Self {
        Self { root: self.root.join(name), key: self.key.clone() }
    }

    /// Removes one file that no record uses.
    pub fn discard(&self, file: &str) -> Result<()> {
        remove(&self.path(file)?)
    }

    /// Removes every file but these, and anything half written. Only for a nested store.
    pub fn keep_only(&self, listed: &[String]) -> Result<()> {
        for (_, path) in entries(&self.folder("staged"))? {
            remove(&path)?;
        }
        for (name, path) in entries(&self.folder("files"))? {
            if !listed.contains(&name) {
                remove(&path)?;
            }
        }
        Ok(())
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn path(&self, file: &str) -> Result<PathBuf> {
        // Names come from our own database. This keeps a damaged one inside the folder.
        if valid_file(file) { Ok(self.folder("files").join(file)) } else { Err(AppError::Damaged) }
    }

    /// Encrypts a file next to the vault, then reads the copy back and compares it.
    pub fn stage(&self, source: &Path, alive: Alive) -> Result<Staged> {
        let unreadable = |_| AppError::Invalid { field: "file", reason: Reason::NotAllowed };
        let meta = fs::metadata(source).map_err(unreadable)?;
        if !meta.is_file() {
            return invalid("file", Reason::NotAllowed);
        }
        if meta.len() > MAX_SIZE {
            return invalid("file", Reason::TooLong);
        }
        let input = File::open(source).map_err(unreadable)?;
        self.stage_from(input, alive)
    }

    pub fn stage_from(&self, input: impl Read, alive: Alive) -> Result<Staged> {
        self.stage_as(hex::encode(super::crypto::random::<16>()), input, alive)
    }

    pub(super) fn stage_as(&self, file: String, mut input: impl Read, alive: Alive) -> Result<Staged> {
        let folder = self.folder("staged");
        fs::create_dir_all(&folder)?;
        let key = Key::random();
        let path = folder.join(&file);
        let out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        // From here on an early return deletes the partial file.
        let mut staged = Staged {
            wrapped: self.wrap(&file, &key)?,
            file,
            size: 0,
            sha256: String::new(),
            head: Zeroizing::default(),
            path,
        };
        let mut out = BufWriter::with_capacity(CHUNK + TAG, out);
        out.write_all(MAGIC)?;
        let mut hash = Sha256::new();
        let (mut chunk, mut next) = (Zeroizing::new(vec![]), Zeroizing::new(vec![]));
        fill(&mut input, &mut chunk)?;
        staged.head = Zeroizing::new(chunk[..chunk.len().min(512)].to_vec());
        for index in 0.. {
            check(alive)?;
            fill(&mut input, &mut next)?;
            staged.size += chunk.len() as u64;
            // The source can grow while it is read.
            if staged.size > MAX_SIZE {
                return invalid("file", Reason::TooLong);
            }
            hash.update(&chunk[..]);
            let last = next.is_empty();
            cipher(&key)
                .encrypt_in_place(&nonce(index), &chunk_aad(&staged.file, index, last), &mut *chunk)
                .map_err(|_| AppError::Storage)?;
            out.write_all(&chunk)?;
            if last {
                break;
            }
            std::mem::swap(&mut chunk, &mut next);
        }
        staged.sha256 = hex::encode(hash.finalize());
        let out = out.into_inner().map_err(|_| AppError::Storage)?;
        out.sync_all()?;
        let mut again = Sha256::new();
        self.open_chunks(&staged.path, &staged.file, &staged.wrapped, staged.size, alive, |bytes| {
            again.update(bytes);
            Ok(())
        })?;
        if hex::encode(again.finalize()) != staged.sha256 {
            return Err(AppError::Storage);
        }
        Ok(staged)
    }

    /// Moves staged files to their final place. All of them move, or none does.
    /// Commit the records right after. If that fails, cleanup finds the unlisted files later.
    pub fn publish(&self, staged: &[&Staged]) -> Result<()> {
        fs::create_dir_all(self.folder("files"))?;
        let mut moved = vec![];
        for item in staged {
            let to = self.path(&item.file)?;
            if let Err(error) = fs::rename(&item.path, &to) {
                for (from, to) in moved {
                    let _ = fs::rename(to, from);
                }
                return Err(error.into());
            }
            moved.push((&item.path, to));
        }
        for path in [self.folder("files").join("x"), self.folder("staged").join("x"), self.folder("files")] {
            sync_parent(&path)?;
        }
        Ok(())
    }

    /// Reads a whole file into memory, or nothing at all.
    pub fn read(&self, file: &str, wrapped: &[u8], size: u64, alive: Alive) -> Result<Vec<u8>> {
        // A changed size must not reserve unlimited memory.
        let mut out = Zeroizing::new(Vec::with_capacity(size.min(MAX_SIZE) as usize));
        self.stream(file, wrapped, size, alive, |bytes| {
            out.extend_from_slice(bytes);
            Ok(())
        })?;
        Ok(std::mem::take(&mut *out))
    }

    /// Hands over checked chunks. The content is complete only when this returns `Ok`.
    pub fn stream(
        &self,
        file: &str,
        wrapped: &[u8],
        size: u64,
        alive: Alive,
        sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.open_chunks(&self.path(file)?, file, wrapped, size, alive, sink)
    }

    fn open_chunks(
        &self,
        path: &Path,
        file: &str,
        wrapped: &[u8],
        size: u64,
        alive: Alive,
        sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let input = match File::open(path) {
            Ok(input) => input,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(AppError::Damaged),
            Err(error) => return Err(error.into()),
        };
        let length = input.metadata()?.len();
        self.open_input(input, length, (file, wrapped, size), alive, sink)
    }

    /// Opens a file that is read from somewhere else, such as a backup, and compares its checksum.
    pub(super) fn matches(
        &self,
        input: impl Read,
        length: u64,
        version: (&str, &[u8], u64),
        sha256: &str,
    ) -> Result<()> {
        let mut hash = Sha256::new();
        self.open_input(input, length, version, &|| true, |bytes| {
            hash.update(bytes);
            Ok(())
        })?;
        if hex::encode(hash.finalize()) == sha256 { Ok(()) } else { Err(AppError::Damaged) }
    }

    fn open_input(
        &self,
        mut input: impl Read,
        length: u64,
        (file, wrapped, size): (&str, &[u8], u64),
        alive: Alive,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let key = self.unwrap(file, wrapped)?;
        let chunks = size.div_ceil(CHUNK as u64).max(1);
        // Saturating, because a damaged size can be anything.
        let expected = size.saturating_add(chunks * TAG as u64).saturating_add(MAGIC.len() as u64);
        if length != expected {
            return Err(AppError::Damaged);
        }
        let mut magic = [0; MAGIC.len()];
        input.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(AppError::Damaged);
        }
        let mut left = size;
        let mut chunk = Zeroizing::new(vec![]);
        for index in 0..chunks {
            check(alive)?;
            let length = left.min(CHUNK as u64);
            left -= length;
            chunk.resize(length as usize + TAG, 0);
            input.read_exact(&mut chunk)?;
            cipher(&key)
                .decrypt_in_place(&nonce(index), &chunk_aad(file, index, index + 1 == chunks), &mut *chunk)
                .map_err(|_| AppError::Damaged)?;
            sink(&chunk)?;
        }
        Ok(())
    }

    fn wrap(&self, file: &str, key: &Key) -> Result<Vec<u8>> {
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let sealed = cipher(&self.key)
            .encrypt(&nonce, Payload { msg: key.bytes(), aad: &key_aad(file) })
            .map_err(|_| AppError::Storage)?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    fn unwrap(&self, file: &str, wrapped: &[u8]) -> Result<Key> {
        let (nonce, sealed) = wrapped.split_at_checked(24).ok_or(AppError::Damaged)?;
        let plain = cipher(&self.key)
            .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad: &key_aad(file) })
            .map(Zeroizing::new)
            .map_err(|_| AppError::Damaged)?;
        Ok(Key::from_bytes(plain.as_slice().try_into().map_err(|_| AppError::Damaged)?))
    }

    /// The file key of `file`, wrapped by this store's key, wrapped again by `to`'s key. Resetting the
    /// encryption keys does this for every file: the file itself doesn't change.
    pub fn rewrap(&self, to: &Store, file: &str, wrapped: &[u8]) -> Result<Vec<u8>> {
        let key = self.unwrap(file, wrapped)?;
        to.wrap(file, &key)
    }

    /// Whether this device holds the file. A file another device added may not be downloaded yet.
    pub fn has(&self, file: &str) -> bool {
        self.path(file).is_ok_and(|path| path.is_file())
    }

    /// Reads the whole stored file once, as it is on disk: its length and the sha256 of those bytes. It also
    /// opens every chunk and compares the content with `plain_sha256`, so a damaged copy is never sent.
    pub fn digest(
        &self,
        (file, wrapped, size): (&str, &[u8], u64),
        plain_sha256: &str,
        alive: Alive,
    ) -> Result<(u64, String)> {
        let input = match File::open(self.path(file)?) {
            Ok(input) => input,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(AppError::Damaged),
            Err(error) => return Err(error.into()),
        };
        let length = input.metadata()?.len();
        let mut raw = Hashing { input, hash: Sha256::new() };
        let mut plain = Sha256::new();
        self.open_input(&mut raw, length, (file, wrapped, size), alive, |bytes| {
            plain.update(bytes);
            Ok(())
        })?;
        if hex::encode(plain.finalize()) != plain_sha256 {
            return Err(AppError::Damaged);
        }
        Ok((length, hex::encode(raw.hash.finalize())))
    }

    /// Up to `limit` bytes of the stored file, as they are on disk, from `offset`.
    pub fn piece(&self, file: &str, offset: u64, limit: u64) -> Result<Vec<u8>> {
        use std::io::{Seek, SeekFrom};
        let mut input = File::open(self.path(file)?)?;
        input.seek(SeekFrom::Start(offset))?;
        let mut out = Vec::with_capacity(limit.min(64 * 1024 * 1024) as usize);
        input.take(limit).read_to_end(&mut out)?;
        Ok(out)
    }

    /// Puts together a file another device stored, from its pieces in order. It is kept only when its
    /// length and the sha256 of its bytes are the ones the record gave, and false means they weren't.
    /// The bytes are the other device's file byte for byte, so the vault key opens them as usual.
    pub fn receive(
        &self,
        file: &str,
        parts: &[PathBuf],
        length: u64,
        sha256: &str,
        alive: Alive,
    ) -> Result<bool> {
        let home = self.path(file)?;
        if home.is_file() {
            return Ok(true);
        }
        let folder = self.folder("staged");
        fs::create_dir_all(&folder)?;
        let path = folder.join(file);
        let _ = fs::remove_file(&path);
        let staged = Partial(Some(path.clone()));
        let out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        let mut out = BufWriter::with_capacity(1024 * 1024, out);
        let mut hash = Sha256::new();
        let mut written = 0u64;
        let mut buffer = vec![0; 1024 * 1024];
        for part in parts {
            let mut input = File::open(part)?;
            loop {
                check(alive)?;
                let read = input.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                written += read as u64;
                if written > length {
                    return Ok(false);
                }
                hash.update(&buffer[..read]);
                out.write_all(&buffer[..read])?;
            }
        }
        if written != length || hex::encode(hash.finalize()) != sha256 {
            return Ok(false);
        }
        let out = out.into_inner().map_err(|_| AppError::Storage)?;
        out.sync_all()?;
        drop(out);
        fs::create_dir_all(self.folder("files"))?;
        fs::rename(&path, &home)?;
        staged.keep();
        sync_parent(&home)?;
        Ok(true)
    }

    /// Removes the files of purged documents. Call it after `records::purge` commits.
    pub fn finish_purges(&self, db: &Connection) -> Result<()> {
        let mut first = Ok(());
        for file in settings(db, PURGED)? {
            if let Ok(path) = self.path(&file) {
                let removed = remove(&path).and_then(|()| {
                    sync_parent(&path)
                        .or_else(|e| if path.parent().is_some_and(Path::exists) { Err(e) } else { Ok(()) })
                });
                // A file that can't go now keeps its entry and must not hold up the others.
                if removed.is_err() {
                    first = first.and(removed);
                    continue;
                }
            }
            forget(db, PURGED, &file)?;
        }
        first
    }

    /// Runs after an unlock that passed its integrity check, before any other file work.
    pub fn clean_up(&self, db: &Connection, at: u64) -> Result<()> {
        for partial in settings(db, EXPORTING)? {
            // The name check means a changed setting can't delete anything else.
            let path = PathBuf::from(&partial);
            if path.file_name().and_then(|n| n.to_str()).is_some_and(is_partial) {
                // A disk that isn't connected keeps its entry for next time.
                // So does one that can't be removed, for example after access to the folder was refused.
                if !path.parent().is_some_and(Path::exists) || remove(&path).is_err() {
                    continue;
                }
            }
            forget(db, EXPORTING, &partial)?;
        }
        if self.folder(HOLD).exists() {
            return Ok(());
        }
        let mut result = self.finish_purges(db);
        let purging = settings(db, PURGED)?;
        for (_, path) in entries(&self.folder("staged"))? {
            result = result.and(remove(&path));
        }
        let (files, quarantine) = (self.folder("files"), self.folder("quarantine"));
        let listed: Vec<String> = db
            .prepare("SELECT file FROM document_version")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let listed: std::collections::HashSet<String> = listed.into_iter().collect();
        let mut moved = false;
        for (name, path) in entries(&files)? {
            if !listed.contains(&name) && !purging.contains(&name) && self.path(&name).is_ok() {
                fs::create_dir_all(&quarantine)?;
                fs::rename(&path, quarantine.join(format!("{at}-{name}")))?;
                moved = true;
            }
        }
        for (name, path) in entries(&quarantine)? {
            let Some((since, file)) = name.split_once('-') else { continue };
            let Ok(since) = since.parse::<u64>() else { continue };
            if listed.contains(file) {
                let home = self.path(file)?;
                if !home.exists() {
                    fs::create_dir_all(&files)?;
                    fs::rename(&path, home)?;
                    moved = true;
                }
            } else if at.saturating_sub(since) > QUARANTINE_SECONDS {
                result = result.and(remove(&path));
            }
        }
        if moved {
            sync_parent(&files.join("x"))?;
            sync_parent(&quarantine.join("x"))?;
        }
        result
    }

    /// Writes one unencrypted copy. Nothing is left behind unless the whole file was checked.
    /// `begin` and `end` record the temporary path, so a crash can be cleaned up at the next unlock.
    #[allow(clippy::too_many_arguments)]
    pub fn export(
        &self,
        version: (&str, &[u8], u64),
        folder: &Path,
        name: &str,
        clash: Clash,
        alive: Alive,
        begin: impl FnOnce(&Path) -> Result<()>,
        end: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<PathBuf> {
        let partial = folder.join(format!(".nura-{}.partial", hex::encode(super::crypto::random::<16>())));
        begin(&partial)?;
        let written = self.export_to(version, &partial, folder, name, clash, alive);
        if written.is_err() {
            // If this fails, the recorded path lets the next unlock try again.
            remove(&partial).map_err(|_| AppError::PartialLeft)?;
        }
        // The copy is finished or gone either way. A leftover entry is checked again at unlock.
        let _ = end(&partial);
        written
    }

    fn export_to(
        &self,
        (file, wrapped, size): (&str, &[u8], u64),
        partial: &Path,
        folder: &Path,
        name: &str,
        clash: Clash,
        alive: Alive,
    ) -> Result<PathBuf> {
        let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(partial)?;
        self.stream(file, wrapped, size, alive, |bytes| Ok(out.write_all(bytes)?))?;
        out.sync_all()?;
        drop(out);
        check(alive)?;
        let target = match clash {
            Clash::Replace => {
                let target = folder.join(name);
                // Replacing a folder or following a link is never what the user meant.
                if fs::symlink_metadata(&target).is_ok_and(|m| !m.is_file()) {
                    return Err(AppError::Conflict);
                }
                fs::rename(partial, &target)?;
                return Ok(target);
            }
            Clash::Refuse => reserve(&folder.join(name))?.ok_or(AppError::Conflict)?,
            Clash::Rename => {
                let mut found = None;
                for number in 1..1000 {
                    if let Some(path) = reserve(&folder.join(numbered(name, number)))? {
                        found = Some(path);
                        break;
                    }
                }
                found.ok_or(AppError::Conflict)?
            }
        };
        // The empty file that held the name is ours, so this replaces nothing of the user's.
        if let Err(error) = fs::rename(partial, &target) {
            let _ = fs::remove_file(&target);
            return Err(error.into());
        }
        Ok(target)
    }
}

/// Whether `file` is a stored file's name: 32 hex digits.
pub fn valid_file(file: &str) -> bool {
    file.len() == 32 && file.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The length on disk of a stored file whose content is `size` bytes.
pub fn sealed_len(size: u64) -> u64 {
    let chunks = size.div_ceil(CHUNK as u64).max(1);
    size.saturating_add(chunks * TAG as u64).saturating_add(MAGIC.len() as u64)
}

/// A reader that hashes what passes through it.
struct Hashing<R> {
    input: R,
    hash: Sha256,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.input.read(buffer)?;
        self.hash.update(&buffer[..read]);
        Ok(read)
    }
}

/// A half-written file. Dropping it removes the file, unless it was kept.
struct Partial(Option<PathBuf>);

impl Partial {
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Remembers a purged file until it is gone from disk. Call it in the transaction that deletes the rows.
pub fn note_purge(db: &Connection, file: &str) -> Result<()> {
    note(db, PURGED, file)
}

pub fn note_export(db: &Connection, partial: &Path) -> Result<()> {
    note(db, EXPORTING, &partial.to_string_lossy())
}

pub fn forget_export(db: &Connection, partial: &Path) -> Result<()> {
    forget(db, EXPORTING, &partial.to_string_lossy())
}

fn note(db: &Connection, prefix: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO setting VALUES (?1, ?2)",
        [format!("{prefix}{value}"), now().to_string()],
    )?;
    Ok(())
}

fn forget(db: &Connection, prefix: &str, value: &str) -> Result<()> {
    db.execute("DELETE FROM setting WHERE name = ?1", [format!("{prefix}{value}")])?;
    Ok(())
}

fn settings(db: &Connection, prefix: &str) -> Result<Vec<String>> {
    let mut query = db
        .prepare("SELECT substr(name, length(?1) + 1) FROM setting WHERE substr(name, 1, length(?1)) = ?1")?;
    Ok(query.query_map([prefix], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

fn is_partial(name: &str) -> bool {
    name.strip_prefix(".nura-")
        .and_then(|n| n.strip_suffix(".partial"))
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Takes a file name if it is free.
fn reserve(path: &Path) -> Result<Option<PathBuf>> {
    match OpenOptions::new().write(true).create_new(true).mode(0o600).open(path) {
        Ok(_) => Ok(Some(path.to_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// "a.pdf" becomes "a 2.pdf". The first try keeps the name.
pub fn numbered(name: &str, number: usize) -> String {
    match (number, name.rsplit_once('.')) {
        (..=1, _) => name.to_owned(),
        (_, Some((stem, extension))) if !stem.is_empty() => format!("{stem} {number}.{extension}"),
        _ => format!("{name} {number}"),
    }
}

fn check(alive: Alive) -> Result<()> {
    if alive() { Ok(()) } else { Err(AppError::Locked) }
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Regular files in a folder. A missing folder is empty.
fn entries(folder: &Path) -> Result<Vec<(String, PathBuf)>> {
    let list = match fs::read_dir(folder) {
        Ok(list) => list,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    let mut out = vec![];
    for entry in list {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Ok(name) = entry.file_name().into_string()
        {
            out.push((name, entry.path()));
        }
    }
    Ok(out)
}

/// Fills the buffer with up to one chunk. A short chunk means the end.
fn fill(input: &mut impl Read, buffer: &mut Vec<u8>) -> Result<()> {
    buffer.clear();
    // One allocation, with room for the tag, so no plaintext stays behind in an old buffer.
    buffer.reserve_exact(CHUNK + TAG);
    input.take(CHUNK as u64).read_to_end(buffer)?;
    Ok(())
}

fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.bytes().into())
}

fn nonce(index: u64) -> XNonce {
    let mut out = [0; 24];
    out[..8].copy_from_slice(&index.to_le_bytes());
    out.into()
}

fn chunk_aad(file: &str, index: u64, last: bool) -> Vec<u8> {
    format!("nura/file/v1/{file}/{index}/{last}").into_bytes()
}

fn key_aad(file: &str) -> Vec<u8> {
    format!("nura/file-key/v1/{file}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::db::memory;

    const ON: Alive = &|| true;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path(), Key::random());
        (dir, store)
    }

    fn put(store: &Store, bytes: &[u8]) -> Staged {
        let staged = store.stage_from(bytes, ON).unwrap();
        store.publish(&[&staged]).unwrap();
        staged
    }

    fn get(store: &Store, s: &Staged) -> Result<Vec<u8>> {
        store.read(&s.file, &s.wrapped, s.size, ON)
    }

    fn list(db: &Connection, s: &Staged) {
        db.execute_batch("INSERT OR IGNORE INTO document (id, name, version, created_at, updated_at) VALUES ('d', 'd', 1, 0, 0)").unwrap();
        db.execute(
            "INSERT INTO document_version VALUES (?1, 'd', ?1, ?2, 1, 'x', 'text/plain', 0)",
            rusqlite::params![s.file, s.wrapped],
        )
        .unwrap();
    }

    #[test]
    fn every_size_around_a_chunk_comes_back() {
        let (_dir, store) = store();
        for size in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 7] {
            let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let s = put(&store, &bytes);
            assert_eq!((s.size, get(&store, &s).unwrap() == bytes), (size as u64, true), "{size}");
            assert_eq!(s.sha256, hex::encode(Sha256::digest(&bytes)));
        }
    }

    #[test]
    fn no_plaintext_or_name_reaches_the_vault_folder() {
        let (dir, store) = store();
        let secret = b"synthetic prescription for Wilhelmina Quill";
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("wilhelmina.txt");
        fs::write(&path, secret).unwrap();
        let staged = store.stage(&path, ON).unwrap();
        let leaks = |folder: &Path| {
            entries(folder).unwrap().iter().any(|(name, path)| {
                name.contains("wilhelmina")
                    || fs::read(path).unwrap().windows(secret.len()).any(|w| w == secret)
            })
        };
        assert!(!leaks(&dir.path().join("staged")));
        store.publish(&[&staged]).unwrap();
        assert!(!leaks(&dir.path().join("files")));
        assert_eq!(fs::read(&path).unwrap(), secret, "the original stays as it was");
    }

    #[test]
    fn changed_reordered_truncated_extended_or_swapped_content_is_damage() {
        let (_dir, store) = store();
        let bytes = vec![7; 3 * CHUNK];
        let s = put(&store, &bytes);
        let other = put(&store, &bytes);
        let path = store.path(&s.file).unwrap();
        let good = fs::read(&path).unwrap();
        let (head, sealed) = (MAGIC.len(), CHUNK + TAG);
        let mut changes: Vec<(&str, Vec<u8>)> = vec![];
        for (what, at) in
            [("magic", 0), ("first", head), ("middle", head + sealed + 5), ("tag", good.len() - 1)]
        {
            let mut bad = good.clone();
            bad[at] ^= 1;
            changes.push((what, bad));
        }
        let mut swapped = good.clone();
        swapped[head..head + sealed].copy_from_slice(&good[head + sealed..head + 2 * sealed]);
        swapped[head + sealed..head + 2 * sealed].copy_from_slice(&good[head..head + sealed]);
        changes.push(("reordered", swapped));
        changes.push(("cut inside a chunk", good[..good.len() - 9].to_vec()));
        changes.push(("cut between chunks", good[..good.len() - sealed].to_vec()));
        changes.push(("longer", [&good[..], &[0; 4]].concat()));
        changes.push(("another file", fs::read(store.path(&other.file).unwrap()).unwrap()));
        changes.push(("empty", vec![]));
        for (what, bad) in changes {
            fs::write(&path, bad).unwrap();
            assert_eq!(get(&store, &s).err(), Some(AppError::Damaged), "{what}");
            // Even a size that agrees with a shorter file does not pass.
            for size in [0, CHUNK as u64, 2 * CHUNK as u64] {
                assert!(store.read(&s.file, &s.wrapped, size, ON).is_err(), "{what}");
            }
        }
        fs::remove_file(&path).unwrap();
        assert_eq!(get(&store, &s).err(), Some(AppError::Damaged));
    }

    #[test]
    fn a_wrapped_key_opens_only_its_own_file_and_vault() {
        let (dir, store) = store();
        let (a, b) = (put(&store, b"a"), put(&store, b"b"));
        assert_eq!(store.read(&a.file, &b.wrapped, 1, ON).err(), Some(AppError::Damaged));
        assert_eq!(store.read(&a.file, &a.wrapped[..10], 1, ON).err(), Some(AppError::Damaged));
        let stranger = Store::new(dir.path(), Key::random());
        assert_eq!(stranger.read(&a.file, &a.wrapped, 1, ON).err(), Some(AppError::Damaged));
        assert_eq!(store.read("../../etc/passwd", &a.wrapped, 1, ON).err(), Some(AppError::Damaged));
    }

    #[test]
    fn size_limit_counts_the_bytes_actually_read() {
        let (dir, store) = store();
        let path = dir.path().join("big");
        let file = File::create(&path).unwrap();
        file.set_len(MAX_SIZE + 1).unwrap();
        assert_eq!(
            store.stage(&path, ON).err(),
            Some(AppError::Invalid { field: "file", reason: Reason::TooLong })
        );
        // A source that grows after its size was checked.
        let endless = std::io::repeat(1).take(MAX_SIZE + 1);
        assert!(matches!(store.stage_from(endless, ON), Err(AppError::Invalid { .. })));
        assert!(entries(&dir.path().join("staged")).unwrap().is_empty());
        file.set_len(MAX_SIZE).unwrap();
        assert_eq!(store.stage(&path, ON).unwrap().size, MAX_SIZE);
        assert!(store.stage(dir.path(), ON).is_err(), "a folder is not a document");
    }

    #[test]
    fn lock_or_read_error_midway_leaves_nothing() {
        let (dir, store) = store();
        let turns = std::cell::Cell::new(0);
        let alive = || {
            turns.set(turns.get() + 1);
            turns.get() < 3
        };
        assert_eq!(store.stage_from(&vec![0; 4 * CHUNK][..], &alive).err(), Some(AppError::Locked));
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("unplugged"))
            }
        }
        assert!(store.stage_from((&[1; CHUNK][..]).chain(Broken), ON).is_err());
        drop(store.stage_from(&b"never saved"[..], ON).unwrap());
        assert!(entries(&dir.path().join("staged")).unwrap().is_empty());
    }

    #[test]
    fn failed_publish_moves_nothing() {
        let (dir, store) = store();
        let a = store.stage_from(&b"a"[..], ON).unwrap();
        let b = store.stage_from(&b"b"[..], ON).unwrap();
        // A folder in the way of the second file.
        fs::create_dir_all(dir.path().join("files").join(&b.file).join("x")).unwrap();
        assert!(store.publish(&[&a, &b]).is_err());
        assert!(entries(&dir.path().join("files")).unwrap().is_empty());
        assert!(a.path.exists() && b.path.exists());
    }

    #[test]
    fn cleanup_removes_staged_files_and_quarantines_unlisted_ones_for_30_days() {
        let (dir, store) = store();
        let db = memory();
        let (kept, lost) = (put(&store, b"kept"), put(&store, b"lost"));
        list(&db, &kept);
        let half = store.stage_from(&b"half"[..], ON).unwrap();
        store.clean_up(&db, 1000).unwrap();
        assert!(!half.path.exists());
        assert_eq!(get(&store, &kept).unwrap(), b"kept");
        assert!(get(&store, &lost).is_err());
        let held = dir.path().join("quarantine").join(format!("1000-{}", lost.file));
        store.clean_up(&db, 1000 + QUARANTINE_SECONDS).unwrap();
        assert!(held.exists());
        store.clean_up(&db, 1001 + QUARANTINE_SECONDS).unwrap();
        assert!(!held.exists());
        assert!(get(&store, &kept).is_ok());
    }

    #[test]
    fn a_quarantined_file_returns_when_a_record_lists_it() {
        let (_dir, store) = store();
        let db = memory();
        let s = put(&store, b"back");
        store.clean_up(&db, 5).unwrap();
        list(&db, &s);
        store.clean_up(&db, 5 + 2 * QUARANTINE_SECONDS).unwrap();
        assert_eq!(get(&store, &s).unwrap(), b"back");
    }

    #[test]
    fn cleanup_waits_after_a_snapshot_restore() {
        let (dir, store) = store();
        let db = memory();
        let s = put(&store, b"newer than the snapshot");
        let half = store.stage_from(&b"half"[..], ON).unwrap();
        fs::write(dir.path().join(HOLD), b"").unwrap();
        store.clean_up(&db, 5).unwrap();
        assert!(get(&store, &s).is_ok() && half.path.exists());
    }

    #[test]
    fn purged_files_go_at_once_even_after_a_crash() {
        let (dir, store) = store();
        let db = memory();
        let s = put(&store, b"gone");
        note_purge(&db, &s.file).unwrap();
        // The app stopped between the commit and the removal.
        store.clean_up(&db, 5).unwrap();
        assert!(!store.path(&s.file).unwrap().exists());
        assert!(entries(&dir.path().join("quarantine")).unwrap().is_empty());
        assert!(settings(&db, PURGED).unwrap().is_empty());
        // Finishing twice, or with no folder at all, is fine.
        let (_empty, fresh) = self::store();
        note_purge(&db, &s.file).unwrap();
        fresh.finish_purges(&db).unwrap();
    }

    fn export(
        store: &Store,
        db: &Connection,
        s: &Staged,
        to: &Path,
        name: &str,
        clash: Clash,
    ) -> Result<PathBuf> {
        let version = (s.file.as_str(), s.wrapped.as_slice(), s.size);
        store.export(version, to, name, clash, ON, |p| note_export(db, p), |p| forget_export(db, p))
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = entries(folder).unwrap().into_iter().map(|(n, _)| n).collect();
        names.sort();
        names
    }

    #[test]
    fn export_refuses_renames_or_replaces_an_existing_name() {
        let (_dir, store) = store();
        let db = memory();
        let out = tempfile::tempdir().unwrap();
        let s = put(&store, b"new");
        let path = out.path().join("a.pdf");
        fs::write(&path, b"old").unwrap();
        assert_eq!(export(&store, &db, &s, out.path(), "a.pdf", Clash::Refuse), Err(AppError::Conflict));
        assert_eq!(fs::read(&path).unwrap(), b"old");
        for _ in 0..2 {
            export(&store, &db, &s, out.path(), "a.pdf", Clash::Rename).unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(names(out.path()), ["a 2.pdf", "a 3.pdf", "a.pdf"]);
        export(&store, &db, &s, out.path(), "a.pdf", Clash::Replace).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        export(&store, &db, &s, out.path(), "b", Clash::Refuse).unwrap();
        fs::create_dir(out.path().join("folder")).unwrap();
        assert!(export(&store, &db, &s, out.path(), "folder", Clash::Replace).is_err());
        assert!(settings(&db, EXPORTING).unwrap().is_empty());
        assert!(!names(out.path()).iter().any(|n| n.starts_with('.')));
    }

    #[test]
    fn failed_export_leaves_no_readable_part() {
        let (_dir, store) = store();
        let db = memory();
        let out = tempfile::tempdir().unwrap();
        let s = put(&store, &vec![3; 3 * CHUNK]);
        let path = store.path(&s.file).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&path, bytes).unwrap();
        fs::write(out.path().join("a"), b"old").unwrap();
        for clash in [Clash::Refuse, Clash::Rename, Clash::Replace] {
            assert_eq!(export(&store, &db, &s, out.path(), "a", clash), Err(AppError::Damaged));
        }
        assert_eq!(names(out.path()), ["a"]);
        assert_eq!(fs::read(out.path().join("a")).unwrap(), b"old");
        let turns = std::cell::Cell::new(0);
        let alive = || {
            turns.set(turns.get() + 1);
            turns.get() < 3
        };
        let version = (s.file.as_str(), s.wrapped.as_slice(), s.size);
        let locked = store.export(version, out.path(), "b", Clash::Refuse, &alive, |_| Ok(()), |_| Ok(()));
        assert_eq!(locked, Err(AppError::Locked));
        assert_eq!(names(out.path()), ["a"]);
    }

    #[test]
    fn a_partial_export_that_cannot_be_removed_is_reported_and_stays_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, store) = store();
        let db = memory();
        let out = tempfile::tempdir().unwrap();
        let allow = |mode| fs::set_permissions(out.path(), fs::Permissions::from_mode(mode)).unwrap();
        let s = put(&store, &vec![3; 3 * CHUNK]);
        let turns = std::cell::Cell::new(0);
        // The folder becomes read-only half way.
        let alive = || {
            turns.set(turns.get() + 1);
            if turns.get() == 2 {
                allow(0o555);
            }
            turns.get() < 2
        };
        let version = (s.file.as_str(), s.wrapped.as_slice(), s.size);
        let failed = store.export(
            version,
            out.path(),
            "a",
            Clash::Refuse,
            &alive,
            |p| note_export(&db, p),
            |p| forget_export(&db, p),
        );
        assert_eq!(failed, Err(AppError::PartialLeft));
        assert_eq!(settings(&db, EXPORTING).unwrap().len(), 1);
        // Cleanup can't remove it yet, and still does everything else.
        let (half, lost) = (store.stage_from(&b"half"[..], ON).unwrap(), put(&store, b"lost"));
        store.clean_up(&db, 5).unwrap();
        assert!(!half.path.exists() && get(&store, &lost).is_err());
        assert_eq!(settings(&db, EXPORTING).unwrap().len(), 1);
        allow(0o755);
        store.clean_up(&db, 6).unwrap();
        assert!(names(out.path()).is_empty() && settings(&db, EXPORTING).unwrap().is_empty());
    }

    #[test]
    fn one_purged_file_that_cannot_go_does_not_hold_up_the_rest() {
        let (dir, store) = store();
        let db = memory();
        let (stuck, gone) = ("a".repeat(32), put(&store, b"gone"));
        // A folder in its place can't be removed as a file.
        fs::create_dir_all(dir.path().join("files").join(&stuck)).unwrap();
        note_purge(&db, &stuck).unwrap();
        note_purge(&db, &gone.file).unwrap();
        let lost = put(&store, b"lost");
        assert!(store.clean_up(&db, 5).is_err());
        assert!(!store.path(&gone.file).unwrap().exists() && !store.path(&lost.file).unwrap().exists());
        assert_eq!(settings(&db, PURGED).unwrap(), [stuck]);
    }

    #[test]
    fn an_export_cut_short_by_a_crash_is_removed_at_the_next_unlock() {
        let (_dir, store) = store();
        let db = memory();
        let out = tempfile::tempdir().unwrap();
        let partial = out.path().join(format!(".nura-{}.partial", "a".repeat(32)));
        let mine = out.path().join("notes.txt");
        for path in [&partial, &mine] {
            fs::write(path, b"plain").unwrap();
            note_export(&db, path).unwrap();
        }
        store.clean_up(&db, 5).unwrap();
        assert!(!partial.exists());
        assert!(mine.exists(), "only our own temporary name is ever removed");
        assert!(settings(&db, EXPORTING).unwrap().is_empty());
    }
}
