//! One encrypted file that holds the whole vault.
//!
//! Layout: magic, format number, header length, header, then 1 MiB chunks sealed with AES-256-GCM.
//! The header holds the passphrase wraps and a salt. Every chunk binds the header, its number and
//! whether it is the last, so a change, a swap or a cut anywhere fails. Inside the chunks are the
//! SQLCipher database and the encrypted document files, then a manifest with counts and checksums.

pub mod commands;
pub mod restore;
pub mod schedule;

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use sha2::{Digest, Sha256};

use super::{KeyFile, VERSION, Vault, crypto, crypto::Key, db, db_key, files, store::Store};
use crate::error::{AppError, Result};

const MAGIC: &[u8; 8] = b"NSBACKUP";
const FORMAT: u32 = 1;
const CHUNK: usize = 1 << 20;
const TAG: usize = 16;
const MAX_HEADER: u32 = 64 * 1024;
const MAX_MANIFEST: u64 = 256 << 20;
const DATABASE: &str = "records.db";

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Manual,
    Daily,
    Weekly,
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize)]
pub struct Header {
    created_at: u64,
    kind: Kind,
    #[serde_as(as = "Base64")]
    salt: [u8; 32],
    /// The key file without Touch ID, which belongs to one Mac.
    keys: KeyFile,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Entry {
    size: u64,
    sha256: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
pub struct Manifest {
    counts: BTreeMap<String, u64>,
    files: BTreeMap<String, Entry>,
    /// Documents whose file was already gone from the vault when the backup was made.
    missing: BTreeSet<String>,
    /// Documents whose content was already damaged in the vault. Every check finds them again.
    #[serde(skip)]
    damaged: BTreeSet<String>,
}

/// What opens one document and proves its content.
struct Version {
    wrapped: Vec<u8>,
    size: u64,
    sha256: String,
}

/// Opens document files of an unpacked database as they pass by.
struct Contents {
    store: Store,
    versions: BTreeMap<String, Version>,
}

impl Contents {
    fn load(folder: &Path, keys: &KeyFile, key: &Key) -> Result<Self> {
        let db = db::inspect(&folder.join(DATABASE), &db_key(keys, key))?;
        let versions = db
            .prepare("SELECT file, wrapped_key, size, sha256 FROM document_version")?
            .query_map([], |r| {
                let version =
                    Version { wrapped: r.get(1)?, size: r.get::<_, i64>(2)? as u64, sha256: r.get(3)? };
                Ok((format!("files/{}", r.get::<_, String>(0)?), version))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self { store: Vault::files_store(folder, &keys.vault_id, key), versions })
    }

    /// Reads one file to its end. Returns its entry, and whether its content is what the record says.
    fn read(&self, name: &str, input: &mut impl Read, size: u64, work: &Work) -> Result<(Entry, bool)> {
        // A file that no record uses has nothing to be compared with.
        let Some(version) = self.versions.get(name) else {
            return Ok((copy_hashed(input, &mut io::sink(), size, work)?, true));
        };
        let file = name.strip_prefix("files/").unwrap_or(name);
        let mut passing = Passing { input: input.take(size), hash: Sha256::new(), work, failed: None };
        let opened = self.store.matches(
            BufReader::with_capacity(256 * 1024, &mut passing),
            size,
            (file, &version.wrapped, version.size),
            &version.sha256,
        );
        // The rest after the first damage still counts for the checksum of the file as a whole.
        io::copy(&mut passing, &mut io::sink()).ok();
        if let Some(error) = passing.failed {
            return Err(error);
        }
        if passing.input.limit() > 0 {
            return Err(AppError::Damaged);
        }
        let entry = Entry { size, sha256: hex::encode(passing.hash.finalize()) };
        Ok((entry, opened.is_ok()))
    }
}

/// Hashes what is read through it and remembers the first problem with the backup itself.
struct Passing<'a, 'b, R> {
    input: io::Take<R>,
    hash: Sha256,
    work: &'a Work<'b>,
    failed: Option<AppError>,
}

impl<R: Read> Read for Passing<'_, '_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.failed.is_some() {
            return Err(io::ErrorKind::Other.into());
        }
        let got = self.input.read(out).map_err(io_error).and_then(|got| {
            self.work.step(got)?;
            Ok(got)
        });
        match got {
            Ok(got) => {
                self.hash.update(&out[..got]);
                Ok(got)
            }
            Err(error) => {
                self.failed = Some(error);
                Err(io::ErrorKind::Other.into())
            }
        }
    }
}

/// Lets a long job report progress and stop early.
pub struct Work<'a> {
    pub stop: &'a (dyn Fn() -> bool + Sync),
    pub progress: &'a Progress,
}

pub struct Progress {
    pub running: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// Counts the passes over the data. A backup is written, then read again.
    pub pass: AtomicU64,
}

impl Progress {
    pub const fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            pass: AtomicU64::new(0),
        }
    }
}

impl Work<'_> {
    fn step(&self, bytes: usize) -> Result<()> {
        if (self.stop)() {
            return Err(AppError::Locked);
        }
        self.progress.done.fetch_add(bytes as u64, Ordering::Relaxed);
        Ok(())
    }

    fn expect(&self, bytes: u64) {
        self.progress.done.store(0, Ordering::Relaxed);
        self.progress.total.store(bytes, Ordering::Relaxed);
        self.progress.pass.fetch_add(1, Ordering::Relaxed);
    }
}

/// Damage shows up as bad data or an early end. A full disk must not look like damage.
fn io_error(error: io::Error) -> AppError {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => AppError::Damaged,
        io::ErrorKind::StorageFull => AppError::NoSpace { needed: 0 },
        _ => AppError::Storage,
    }
}

fn chunk_nonce(number: u64, last: bool) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[..8].copy_from_slice(&number.to_be_bytes());
    nonce[11] = u8::from(last);
    nonce
}

struct Sealer<W> {
    out: W,
    cipher: Aes256Gcm,
    aad: [u8; 32],
    buffer: Vec<u8>,
    number: u64,
}

impl<W: Write> Sealer<W> {
    fn flush_chunk(&mut self, last: bool) -> io::Result<()> {
        let sealed = self
            .cipher
            .encrypt(
                Nonce::from_slice(&chunk_nonce(self.number, last)),
                Payload { msg: &self.buffer, aad: &self.aad },
            )
            .map_err(|_| io::Error::other("seal"))?;
        self.out.write_all(&sealed)?;
        self.number += 1;
        self.buffer.clear();
        Ok(())
    }

    fn finish(mut self) -> io::Result<W> {
        self.flush_chunk(true)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.buffer.len() == CHUNK {
            self.flush_chunk(false)?;
        }
        let take = bytes.len().min(CHUNK - self.buffer.len());
        self.buffer.extend_from_slice(&bytes[..take]);
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Opener<R> {
    input: R,
    cipher: Aes256Gcm,
    aad: [u8; 32],
    /// The next sealed chunk. Reading one ahead tells which chunk is last.
    ahead: Vec<u8>,
    plain: Vec<u8>,
    at: usize,
    number: u64,
    ended: bool,
}

impl<R: Read> Opener<R> {
    fn new(mut input: R, key: &Key, aad: [u8; 32]) -> io::Result<Self> {
        let ahead = read_up_to(&mut input, CHUNK + TAG)?;
        let cipher = Aes256Gcm::new(key.bytes().into());
        Ok(Self { input, cipher, aad, ahead, plain: vec![], at: 0, number: 0, ended: false })
    }

    fn next_chunk(&mut self) -> io::Result<()> {
        let sealed = std::mem::replace(&mut self.ahead, read_up_to(&mut self.input, CHUNK + TAG)?);
        let last = self.ahead.is_empty();
        self.plain = self
            .cipher
            .decrypt(
                Nonce::from_slice(&chunk_nonce(self.number, last)),
                Payload { msg: &sealed, aad: &self.aad },
            )
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        self.at = 0;
        self.number += 1;
        self.ended = last;
        Ok(())
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.plain.len() && !self.ended {
            self.next_chunk()?;
        }
        let take = out.len().min(self.plain.len() - self.at);
        out[..take].copy_from_slice(&self.plain[self.at..self.at + take]);
        self.at += take;
        Ok(take)
    }
}

fn read_up_to(input: &mut impl Read, size: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    input.by_ref().take(size as u64).read_to_end(&mut out)?;
    Ok(out)
}

fn backup_key(vault: &Key, header: &Header) -> Key {
    vault.derive(&header.salt, "nura/backup/v1")
}

fn write_header(out: &mut impl Write, header: &Header) -> Result<[u8; 32]> {
    let json = serde_json::to_vec(header).map_err(|_| AppError::Storage)?;
    let mut prefix = MAGIC.to_vec();
    prefix.extend(FORMAT.to_le_bytes());
    prefix.extend((json.len() as u32).to_le_bytes());
    prefix.extend(json);
    out.write_all(&prefix).map_err(io_error)?;
    Ok(Sha256::digest(&prefix).into())
}

fn read_header(input: &mut impl Read) -> Result<(Header, [u8; 32])> {
    let mut prefix = vec![0; 16];
    input.read_exact(&mut prefix).map_err(io_error)?;
    if &prefix[..8] != MAGIC {
        return Err(AppError::Damaged);
    }
    let number = |at: usize| u32::from_le_bytes([prefix[at], prefix[at + 1], prefix[at + 2], prefix[at + 3]]);
    let (format, length) = (number(8), number(12));
    if format > FORMAT {
        return Err(AppError::NewerVersion);
    }
    if format == 0 || length > MAX_HEADER {
        return Err(AppError::Damaged);
    }
    let mut json = vec![0; length as usize];
    input.read_exact(&mut json).map_err(io_error)?;
    let header: Header = serde_json::from_slice(&json).map_err(|_| AppError::Damaged)?;
    if header.keys.version > VERSION {
        return Err(AppError::NewerVersion);
    }
    prefix.extend(json);
    Ok((header, Sha256::digest(&prefix).into()))
}

pub fn header_of(path: &Path) -> Result<Header> {
    Ok(read_header(&mut File::open(path).map_err(io_error)?)?.0)
}

/// True when the vault key made this file. The first chunk proves the header.
fn made_by(path: &Path, vault_id: &str, key: &Key) -> bool {
    let check = || -> Result<bool> {
        let mut file = File::open(path)?;
        let (header, aad) = read_header(&mut file)?;
        if header.keys.vault_id != vault_id {
            return Ok(false);
        }
        let mut opener = Opener::new(file, &backup_key(key, &header), aad).map_err(io_error)?;
        Ok(opener.next_chunk().is_ok())
    };
    check().unwrap_or(false)
}

/// A folder that is removed when the job ends, however it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(root: &Path) -> Result<Self> {
        let path = work_dir(root).join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work_dir(root: &Path) -> PathBuf {
    root.join("backup.work")
}

/// Everything a backup needs, frozen at one moment, so the vault is free while the file is written.
pub struct Source {
    _scratch: Scratch,
    root: PathBuf,
    header: Header,
    key: Key,
    manifest: Manifest,
    /// Name in the backup, then where its frozen copy is.
    parts: Vec<(String, PathBuf, u64)>,
}

impl Source {
    /// Room for the backup, with a little for headers and file system overhead.
    pub fn needed(&self) -> u64 {
        let bytes: u64 = self.parts.iter().map(|p| p.2).sum();
        bytes + bytes / 100 + 4 * CHUNK as u64
    }
}

impl Vault {
    pub fn backup_source(&self, kind: Kind, now: u64) -> Result<Source> {
        let open = self.open.as_ref().ok_or(AppError::Locked)?;
        let mut keys = self.load_keys()?;
        keys.touch = None;
        keys.touch_stale = false;
        let scratch = Scratch::new(&self.root)?;
        let copy = scratch.0.join(DATABASE);
        // SQLCipher gives the copy the same key. It also leaves out deleted pages.
        open.db.execute("VACUUM INTO ?1", [copy.to_str().ok_or(AppError::Storage)?])?;
        let mut parts = vec![(DATABASE.to_owned(), copy.clone(), fs::metadata(&copy)?.len())];
        let documents = self.dir().join("files");
        for name in document_files(&documents)? {
            // Hard links keep a file readable here even if a purge removes it meanwhile.
            let frozen = scratch.0.join(format!("part-{}", parts.len()));
            fs::hard_link(documents.join(&name), &frozen)?;
            let size = fs::metadata(&frozen)?.len();
            parts.push((format!("files/{name}"), frozen, size));
        }
        let present: BTreeSet<&str> = parts.iter().map(|p| p.0.as_str()).collect();
        let missing =
            referenced(&open.db)?.into_iter().filter(|name| !present.contains(name.as_str())).collect();
        Ok(Source {
            _scratch: scratch,
            root: self.root.clone(),
            manifest: Manifest {
                counts: counts(&open.db)?,
                files: BTreeMap::new(),
                missing,
                damaged: BTreeSet::new(),
            },
            header: Header { created_at: now, kind, salt: crypto::random(), keys },
            key: open.key.clone(),
            parts,
        })
    }
}

/// Rows in every table, including ones added by later migrations.
fn counts(db: &Connection) -> Result<BTreeMap<String, u64>> {
    let names: Vec<String> = db
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    names
        .into_iter()
        .map(|name| {
            let sql = format!("SELECT count(*) FROM \"{}\"", name.replace('"', "\"\""));
            let n: i64 = db.query_row(&sql, [], |r| r.get(0))?;
            Ok((name, n as u64))
        })
        .collect()
}

/// The document files that records point at, by their name in a backup.
fn referenced(db: &Connection) -> Result<BTreeSet<String>> {
    let found = db
        .prepare("SELECT file FROM document_version")?
        .query_map([], |r| Ok(format!("files/{}", r.get::<_, String>(0)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(found)
}

/// Every finished file below the documents folder, by relative path. The folder may be absent.
fn document_files(folder: &Path) -> Result<Vec<String>> {
    fn walk(folder: &Path, prefix: &str, out: &mut Vec<String>) -> Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            let path = format!("{prefix}{name}");
            if !safe_name(&name) || name.ends_with(".tmp") {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &format!("{path}/"), out)?;
            } else if kind.is_file() {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = vec![];
    if folder.exists() {
        walk(folder, "", &mut out)?;
    }
    out.sort();
    Ok(out)
}

/// One path part that can't leave its folder.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn safe_path(path: &str) -> bool {
    path == DATABASE
        || path.strip_prefix("files/").is_some_and(|rest| !rest.is_empty() && rest.split('/').all(safe_name))
}

fn copy_hashed(input: &mut impl Read, out: &mut dyn Write, size: u64, work: &Work) -> Result<Entry> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    let mut left = size;
    while left > 0 {
        let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let got = input.read(&mut buffer[..want]).map_err(io_error)?;
        if got == 0 {
            return Err(AppError::Damaged);
        }
        hash.update(&buffer[..got]);
        out.write_all(&buffer[..got]).map_err(io_error)?;
        left -= got as u64;
        work.step(got)?;
    }
    Ok(Entry { size, sha256: hex::encode(hash.finalize()) })
}

/// Writes the backup to a new file. The caller verifies it before giving it its final name.
fn write(source: &Source, path: &Path, work: &Work) -> Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    let aad = write_header(&mut file, &source.header)?;
    let cipher = Aes256Gcm::new(backup_key(&source.key, &source.header).bytes().into());
    let mut out = Sealer { out: file, cipher, aad, buffer: Vec::with_capacity(CHUNK), number: 0 };
    let mut manifest = source.manifest.clone();
    for (name, from, size) in &source.parts {
        out.write_all(&[1]).map_err(io_error)?;
        out.write_all(&(name.len() as u16).to_le_bytes()).map_err(io_error)?;
        out.write_all(name.as_bytes()).map_err(io_error)?;
        out.write_all(&size.to_le_bytes()).map_err(io_error)?;
        let entry = copy_hashed(&mut File::open(from)?, &mut out, *size, work)?;
        manifest.files.insert(name.clone(), entry);
    }
    let json = serde_json::to_vec(&manifest).map_err(|_| AppError::Storage)?;
    out.write_all(&[2]).map_err(io_error)?;
    out.write_all(&(json.len() as u64).to_le_bytes()).map_err(io_error)?;
    out.write_all(&json).map_err(io_error)?;
    let file = out.finish().map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    Ok(())
}

/// Reads a whole backup into `folder`. Without `documents`, document files are opened and checked but not kept.
fn unpack(path: &Path, key: &Key, folder: &Path, documents: bool, work: &Work) -> Result<Manifest> {
    let mut file = File::open(path).map_err(io_error)?;
    work.expect(file.metadata()?.len());
    let (header, aad) = read_header(&mut file)?;
    let mut input = Opener::new(file, &backup_key(key, &header), aad).map_err(io_error)?;
    let mut found = BTreeMap::new();
    let mut folders = BTreeSet::new();
    let mut contents = None;
    let mut damaged = BTreeSet::new();
    loop {
        let mut tag = [0];
        input.read_exact(&mut tag).map_err(io_error)?;
        if tag[0] == 2 {
            break;
        }
        let mut length = [0; 2];
        input.read_exact(&mut length).map_err(io_error)?;
        let mut name = vec![0; u16::from_le_bytes(length) as usize];
        input.read_exact(&mut name).map_err(io_error)?;
        let name = String::from_utf8(name).map_err(|_| AppError::Damaged)?;
        if tag[0] != 1 || !safe_path(&name) || found.contains_key(&name) {
            return Err(AppError::Damaged);
        }
        let mut size = [0; 8];
        input.read_exact(&mut size).map_err(io_error)?;
        let size = u64::from_le_bytes(size);
        let entry = if documents || name == DATABASE {
            let target = folder.join(&name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&target)
                .map_err(io_error)?;
            let entry = copy_hashed(&mut input, &mut out, size, work)?;
            out.sync_all().map_err(io_error)?;
            folders.extend(target.parent().map(Path::to_owned));
            if !documents {
                contents = Some(Contents::load(folder, &header.keys, key)?);
            }
            entry
        } else {
            // A backup always starts with the database.
            let contents = contents.as_ref().ok_or(AppError::Damaged)?;
            let (entry, whole) = contents.read(&name, &mut input, size, work)?;
            if !whole {
                damaged.insert(name.clone());
            }
            entry
        };
        found.insert(name, entry);
    }
    let mut size = [0; 8];
    input.read_exact(&mut size).map_err(io_error)?;
    let size = u64::from_le_bytes(size);
    if size > MAX_MANIFEST {
        return Err(AppError::Damaged);
    }
    let mut json = vec![0; size as usize];
    input.read_exact(&mut json).map_err(io_error)?;
    // Nothing may follow, and the final chunk must have been the marked one.
    if input.read(&mut [0]).map_err(io_error)? != 0 {
        return Err(AppError::Damaged);
    }
    for folder in folders {
        File::open(folder)?.sync_all()?;
    }
    let mut manifest: Manifest = serde_json::from_slice(&json).map_err(|_| AppError::Damaged)?;
    if manifest.files != found || !found.contains_key(DATABASE) {
        return Err(AppError::Damaged);
    }
    manifest.damaged = damaged;
    Ok(manifest)
}

/// Opens the unpacked database and compares every count and document reference.
fn check_records(folder: &Path, keys: &KeyFile, key: &Key, manifest: &Manifest) -> Result<()> {
    let db = db::inspect(&folder.join(DATABASE), &db_key(keys, key))?;
    if counts(&db)? != manifest.counts {
        return Err(AppError::Damaged);
    }
    let missing: BTreeSet<String> =
        referenced(&db)?.into_iter().filter(|name| !manifest.files.contains_key(name)).collect();
    if missing != manifest.missing {
        return Err(AppError::Damaged);
    }
    db::close(db)
}

/// Opens a backup in isolation. Only ciphertext reaches the disk, and it is removed again.
fn verify(root: &Path, path: &Path, key: &Key, work: &Work) -> Result<Manifest> {
    let scratch = Scratch::new(root)?;
    let header = header_of(path)?;
    header.keys.check_tag(key)?;
    let manifest = unpack(path, key, &scratch.0, false, work)?;
    check_records(&scratch.0, &header.keys, key, &manifest)?;
    Ok(manifest)
}

#[derive(Debug)]
pub struct Made {
    pub path: PathBuf,
    pub size: u64,
    pub manifest: Manifest,
}

/// Writes, verifies and only then names the backup. A stopped or failed run leaves no backup behind.
pub fn make(source: &Source, folder: &Path, work: &Work) -> Result<Made> {
    if !folder.is_dir() {
        return Err(AppError::FolderMissing);
    }
    let id: String = source.header.keys.vault_id.chars().take(8).collect();
    remove_partial(folder, &id);
    if free_space(folder)? < source.needed() {
        return Err(AppError::NoSpace { needed: source.needed() });
    }
    let partial = folder.join(format!(".nura-{id}-{}.partial", uuid::Uuid::new_v4()));
    let result = (|| {
        work.expect(source.parts.iter().map(|p| p.2).sum());
        write(source, &partial, work)?;
        let manifest = verify(&source.root, &partial, &source.key, work)?;
        work.step(0)?;
        let path = final_path(folder, source.header.created_at);
        fs::rename(&partial, &path)?;
        files::sync_parent(&path)?;
        Ok(Made { size: fs::metadata(&path)?.len(), path, manifest })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    match result {
        Err(AppError::NoSpace { .. }) => Err(AppError::NoSpace { needed: source.needed() }),
        // The folder can vanish half way, when a drive is pulled out.
        Err(AppError::Storage) if !folder.is_dir() => Err(AppError::FolderMissing),
        other => other,
    }
}

fn final_path(folder: &Path, created_at: u64) -> PathBuf {
    let time = schedule::local(created_at).format("%Y-%m-%d %H%M");
    let mut path = folder.join(format!("Nura {time}.nurabackup"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("Nura {time} {number}.nurabackup"));
        number += 1;
    }
    path
}

/// Partial files of this vault come from a run that was cut off. Only one run happens at a time.
fn remove_partial(folder: &Path, id: &str) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&format!(".nura-{id}-")) && name.ends_with(".partial") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn free_space(path: &Path) -> Result<u64> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| AppError::Storage)?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` is a C string and `stat` is large enough. It is read only after success.
    let stat = unsafe {
        if libc::statfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
            return Err(AppError::FolderMissing);
        }
        stat.assume_init()
    };
    Ok(stat.f_bavail * u64::from(stat.f_bsize))
}

#[cfg(test)]
pub mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::{records::Batch, row, vault::touch};

    pub const GOOD: &str = "orchard teacup sunday";
    pub const NEXT: &str = "marble lantern tuesday";
    pub const DOC: &str = "d0c1d0c1d0c1d0c1d0c1d0c1d0c1d0c1";
    pub const SECRET: &str = "Wilhelmina Quill";

    pub fn quiet() -> Work<'static> {
        static NEVER: Progress = Progress::new();
        Work { stop: &|| false, progress: &NEVER }
    }

    /// A vault with one customer and one document of a little over two chunks.
    pub fn filled() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().join("app")).unwrap();
        vault.create(GOOD).unwrap();
        add_customer(&mut vault, SECRET);
        add_document(&vault, DOC, &vec![7; 2 * CHUNK + 5]);
        (dir, vault)
    }

    pub fn add_customer(vault: &mut Vault, name: &str) {
        let batch = Batch::begin(vault.require_open_mut().unwrap(), "Add").unwrap();
        batch.create("customer", row! { "name" => name }).unwrap();
        batch.commit(None).unwrap();
    }

    pub fn add_document(vault: &Vault, file: &str, bytes: &[u8]) {
        let open = vault.open.as_ref().unwrap();
        let staged = open.store.stage_as(file.into(), bytes, &|| true).unwrap();
        open.store.publish(&[&staged]).unwrap();
        let db = &open.db;
        db.execute(
            "INSERT INTO document (id, name, version, created_at, updated_at) VALUES (?1, 'scan', 1, 0, 0)",
            [file],
        )
        .unwrap();
        db.execute(
            "INSERT INTO document_version VALUES (?1, ?1, ?1, ?2, ?3, ?4, 'm', 0)",
            rusqlite::params![file, staged.wrapped, staged.size as i64, staged.sha256],
        )
        .unwrap();
    }

    pub fn backed_up(dir: &Path, vault: &Vault, kind: Kind, now: u64) -> Made {
        let folder = dir.join("out");
        fs::create_dir_all(&folder).unwrap();
        make(&vault.backup_source(kind, now).unwrap(), &folder, &quiet()).unwrap()
    }

    /// The files a backup holds besides its database, by their name in it, with the database's own name.
    pub fn held(made: &Made) -> Vec<String> {
        let mut out: Vec<String> = made.manifest.files.keys().cloned().collect();
        out.push(DATABASE.to_owned());
        out
    }

    fn names(folder: &Path) -> Vec<String> {
        fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
    }

    fn key(vault: &Vault) -> Key {
        vault.open.as_ref().unwrap().key.clone()
    }

    #[test]
    fn backup_is_complete_private_and_leaves_nothing_behind() {
        let (dir, vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1_800_000_000);
        assert_eq!(made.manifest.counts["customer"], 1);
        assert_eq!(made.manifest.counts["document_version"], 1);
        assert_eq!(made.manifest.files.len(), 2);
        assert!(made.size > 2 * CHUNK as u64);
        assert_eq!(names(&dir.path().join("out")).len(), 1);
        assert!(made.path.extension().is_some_and(|e| e == "nurabackup"));
        assert_eq!(fs::metadata(&made.path).unwrap().permissions().mode() & 0o777, 0o600);
        let bytes = fs::read(&made.path).unwrap();
        for plain in [SECRET, "SQLite format 3", "customer"] {
            assert!(!bytes.windows(plain.len()).any(|w| w == plain.as_bytes()), "{plain}");
        }
        assert_eq!(fs::read_dir(work_dir(&vault.root)).unwrap().count(), 0);
    }

    #[test]
    fn frozen_copy_of_the_database_is_encrypted() {
        let (_dir, vault) = filled();
        let source = vault.backup_source(Kind::Manual, 1).unwrap();
        for entry in fs::read_dir(&source._scratch.0).unwrap() {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
            assert!(!bytes.starts_with(b"SQLite format 3"));
        }
    }

    #[test]
    fn touch_wraps_never_leave_the_mac() {
        let (dir, mut vault) = filled();
        if touch::available() {
            vault.enable_touch(GOOD).unwrap();
        }
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let header = header_of(&made.path).unwrap();
        assert!(header.keys.touch.is_none() && !header.keys.touch_stale);
        assert!(header.keys.open_passphrase(GOOD).is_ok());
    }

    #[test]
    fn any_changed_byte_is_damage() {
        let (dir, vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let whole = fs::read(&made.path).unwrap();
        let copy = dir.path().join("copy");
        let check = || verify(&vault.root, &copy, &key(&vault), &quiet());
        fs::write(&copy, &whole).unwrap();
        check().unwrap();
        // Skip the format number, which has its own meaning.
        let mut spots: Vec<usize> = vec![0, 13, 20, 60];
        spots.extend((200..whole.len()).step_by(whole.len() / 12));
        spots.push(whole.len() - 1);
        for at in spots {
            let mut bytes = whole.clone();
            bytes[at] ^= 1;
            fs::write(&copy, bytes).unwrap();
            assert_eq!(check(), Err(AppError::Damaged), "byte {at}");
        }
        for end in [0, 10, 300, whole.len() - 1, whole.len() - CHUNK] {
            fs::write(&copy, &whole[..end]).unwrap();
            assert_eq!(check(), Err(AppError::Damaged), "cut at {end}");
        }
        let mut longer = whole.clone();
        longer.extend([0; 32]);
        fs::write(&copy, longer).unwrap();
        assert_eq!(check(), Err(AppError::Damaged));
        // Swap two whole chunks.
        let start = 16 + u32::from_le_bytes(whole[12..16].try_into().unwrap()) as usize;
        let mut swapped = whole.clone();
        let (a, b) = (start, start + CHUNK + TAG);
        swapped[a..a + CHUNK + TAG].copy_from_slice(&whole[b..b + CHUNK + TAG]);
        swapped[b..b + CHUNK + TAG].copy_from_slice(&whole[a..a + CHUNK + TAG]);
        fs::write(&copy, swapped).unwrap();
        assert_eq!(check(), Err(AppError::Damaged));
        assert_eq!(fs::read_dir(work_dir(&vault.root)).unwrap().count(), 0);
    }

    #[test]
    fn contents_that_fit_exactly_one_chunk_round_trip() {
        for size in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK] {
            let key = Key::random();
            let cipher = || Aes256Gcm::new(key.bytes().into());
            let mut out = Sealer { out: vec![], cipher: cipher(), aad: [1; 32], buffer: vec![], number: 0 };
            out.write_all(&vec![9; size]).unwrap();
            let sealed = out.finish().unwrap();
            let mut plain = vec![];
            Opener::new(&sealed[..], &key, [1; 32]).unwrap().read_to_end(&mut plain).unwrap();
            assert_eq!(plain, vec![9; size]);
        }
    }

    #[test]
    fn newer_formats_are_refused() {
        let (dir, vault) = filled();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let mut bytes = fs::read(&made.path).unwrap();
        bytes[8] = 2;
        fs::write(&made.path, bytes).unwrap();
        assert_eq!(header_of(&made.path).err(), Some(AppError::NewerVersion));
        assert_eq!(verify(&vault.root, &made.path, &key(&vault), &quiet()), Err(AppError::NewerVersion));
    }

    #[test]
    fn a_count_that_does_not_match_is_damage() {
        let (dir, vault) = filled();
        let mut source = vault.backup_source(Kind::Manual, 1).unwrap();
        source.manifest.counts.insert("customer".into(), 2);
        let folder = dir.path().join("out");
        fs::create_dir(&folder).unwrap();
        assert_eq!(make(&source, &folder, &quiet()).unwrap_err(), AppError::Damaged);
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn interrupted_backup_is_never_listed_and_is_cleared_next_time() {
        let (dir, vault) = filled();
        let folder = dir.path().join("out");
        fs::create_dir(&folder).unwrap();
        // A crash leaves the partial file, so write one by hand.
        let source = vault.backup_source(Kind::Manual, 1).unwrap();
        let id: String = source.header.keys.vault_id.chars().take(8).collect();
        fs::write(folder.join(format!(".nura-{id}-x.partial")), b"half").unwrap();
        fs::write(folder.join(".nura-other000-x.partial"), b"half").unwrap();
        let steps = AtomicU64::new(0);
        let stop = || steps.fetch_add(1, Ordering::SeqCst) > 3;
        let stopping = Work { stop: &stop, progress: quiet().progress };
        assert_eq!(make(&source, &folder, &stopping).unwrap_err(), AppError::Locked);
        assert_eq!(names(&folder), [".nura-other000-x.partial"]);
    }

    #[test]
    fn missing_folder_and_full_disk_keep_earlier_backups() {
        let (dir, vault) = filled();
        let first = backed_up(dir.path(), &vault, Kind::Manual, 1);
        let mut source = vault.backup_source(Kind::Manual, 2).unwrap();
        let gone = dir.path().join("gone");
        assert_eq!(make(&source, &gone, &quiet()).unwrap_err(), AppError::FolderMissing);
        assert!(!gone.exists());
        source.parts[0].2 = u64::MAX / 8;
        let folder = dir.path().join("out");
        let needed = source.needed();
        assert_eq!(make(&source, &folder, &quiet()).unwrap_err(), AppError::NoSpace { needed });
        assert_eq!(names(&folder).len(), 1);
        assert!(first.path.exists());
    }

    #[test]
    fn a_file_purged_during_the_backup_is_still_in_it() {
        let (dir, vault) = filled();
        let source = vault.backup_source(Kind::Manual, 1).unwrap();
        fs::remove_file(vault.dir().join("files").join(DOC)).unwrap();
        let folder = dir.path().join("out");
        fs::create_dir(&folder).unwrap();
        assert_eq!(make(&source, &folder, &quiet()).unwrap().manifest.files.len(), 2);
    }

    #[test]
    fn a_document_that_was_already_lost_is_reported_not_hidden() {
        let (dir, vault) = filled();
        fs::remove_file(vault.dir().join("files").join(DOC)).unwrap();
        let made = backed_up(dir.path(), &vault, Kind::Manual, 1);
        assert_eq!(made.manifest.missing.iter().collect::<Vec<_>>(), [&format!("files/{DOC}")]);
    }

    #[test]
    fn a_document_that_was_already_damaged_is_reported_by_every_check() {
        let (dir, vault) = filled();
        add_document(&vault, &"a".repeat(32), b"whole");
        let path = vault.dir().join("files").join(DOC);
        let whole = fs::read(&path).unwrap();
        let named = [format!("files/{DOC}")];
        let mut flipped = whole.clone();
        flipped[CHUNK] ^= 1;
        for (n, bad) in [flipped, whole[..whole.len() - 9].to_vec(), vec![]].into_iter().enumerate() {
            fs::write(&path, bad).unwrap();
            let made = backed_up(dir.path(), &vault, Kind::Manual, n as u64);
            assert_eq!(made.manifest.damaged.iter().collect::<Vec<_>>(), [&named[0]]);
            let again = verify(&vault.root, &made.path, &key(&vault), &quiet()).unwrap();
            assert_eq!(again.damaged, made.manifest.damaged);
        }
        fs::write(&path, &whole).unwrap();
        assert!(backed_up(dir.path(), &vault, Kind::Manual, 9).manifest.damaged.is_empty());
        // The bytes open, but they are not the ones the record describes.
        let db = vault.require_open().unwrap();
        db.execute("UPDATE document_version SET sha256 = 'x' WHERE file = ?1", [DOC]).unwrap();
        assert_eq!(backed_up(dir.path(), &vault, Kind::Manual, 10).manifest.damaged.len(), 1);
    }

    #[test]
    fn locked_vault_makes_no_backup_and_absent_files_folder_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().join("app")).unwrap();
        vault.create(GOOD).unwrap();
        assert_eq!(backed_up(dir.path(), &vault, Kind::Manual, 1).manifest.files.len(), 1);
        vault.lock();
        assert_eq!(vault.backup_source(Kind::Manual, 1).err(), Some(AppError::Locked));
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for bad in ["keys.json", "files/", "files/../x", "files//x", "/etc/x", "files/.x", "records.db/x"] {
            assert!(!safe_path(bad), "{bad}");
        }
        assert!(safe_path("records.db") && safe_path("files/ab12") && safe_path("files/ab/12.enc"));
    }
}
