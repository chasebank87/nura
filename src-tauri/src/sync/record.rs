//! The record format: one synced row as padded CBOR, sealed with XChaCha20-Poly1305.
//!
//! What CloudKit stores for a record is
//!
//! ```text
//! format (1 byte) | generation (4 bytes, big endian) | nonce (24 bytes) | ciphertext and tag
//! ```
//!
//! and the whole thing is always one of the bucket sizes (`BUCKETS`, then 64 KiB steps), so its length
//! says little about its content. Inside the ciphertext is the CBOR length (4 bytes, big endian), the
//! CBOR itself and zeros up to the bucket. Nothing is compressed.
//!
//! The AAD binds the vault id, the generation, the zone name, the record name and the format, so a record
//! can't be moved to another vault, generation, zone or name. A record also has to carry the table and id
//! its name was made from.
//!
//! The CBOR is a map with text keys. A key this build doesn't know is kept and written back unchanged, as
//! is a column or a table it doesn't know (spec, "Schema changes").

use std::{collections::BTreeMap, fmt};

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use ciborium::value::{Integer, Value};
use rusqlite::{Connection, OptionalExtension, types::Value as Sql};
use zeroize::Zeroizing;

use super::{
    classes::{self, Class, PURGED},
    hlc::Hlc,
    keys::{SyncKeys, Zone},
};
use crate::{
    error::{AppError, Reason, Result},
    vault::crypto::{Key, random},
};

/// The format this build writes.
pub const SYNC_FORMAT: u8 = 1;
/// The oldest format a reader must understand to send to a zone this build writes to.
pub const MIN_READER: u8 = 1;

pub(super) const NONCE: usize = 24;
pub(super) const TAG: usize = 16;
pub(super) const HEAD: usize = 1 + 4 + NONCE;
pub(super) const LENGTH: usize = 4;

/// The small sizes. Above them, sizes go up in 64 KiB steps.
pub const BUCKETS: [usize; 4] = [256, 1024, 4096, 16 * 1024];
const STEP: usize = 64 * 1024;
/// Fifteen steps, under CloudKit's 1 MB limit for one record.
pub const MAX_RECORD: usize = 15 * STEP;

/// The size a record of `needed` bytes is padded to, or `None` when it is too big.
pub fn bucket(needed: usize) -> Option<usize> {
    BUCKETS.into_iter().chain((1..=MAX_RECORD / STEP).map(|n| n * STEP)).find(|b| *b >= needed)
}

pub fn is_bucket(len: usize) -> bool {
    bucket(len) == Some(len)
}

/// The generation a sealed record says it belongs to, read without a key. Re-keying uses it to tell an
/// old record from a damaged one.
pub fn generation_of(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(1..5)?.try_into().ok()?))
}

/// The entries of a CBOR map, in order.
pub type Entries = Vec<(Value, Value)>;

/// One column's value. `Other` holds a CBOR value that no SQLite type matches, written by a newer build.
#[derive(Clone, PartialEq)]
pub enum Field {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Bytes(Vec<u8>),
    Other(Value),
}

/// Shows the kind and size only, so a value never reaches a log or a test failure.
impl fmt::Debug for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Field::Null => write!(f, "Null"),
            Field::Int(_) => write!(f, "Int"),
            Field::Real(_) => write!(f, "Real"),
            Field::Text(t) => write!(f, "Text({} bytes)", t.len()),
            Field::Bytes(b) => write!(f, "Bytes({} bytes)", b.len()),
            Field::Other(_) => write!(f, "Other"),
        }
    }
}

impl Field {
    fn from_sql(value: Sql) -> Self {
        match value {
            Sql::Null => Field::Null,
            Sql::Integer(n) => Field::Int(n),
            Sql::Real(n) => Field::Real(n),
            Sql::Text(t) => Field::Text(t),
            Sql::Blob(b) => Field::Bytes(b),
        }
    }

    /// The value to write to SQLite, or `None` for a value no SQLite type holds.
    pub fn to_sql(&self) -> Option<Sql> {
        Some(match self {
            Field::Null => Sql::Null,
            Field::Int(n) => Sql::Integer(*n),
            Field::Real(n) => Sql::Real(*n),
            Field::Text(t) => Sql::Text(t.clone()),
            Field::Bytes(b) => Sql::Blob(b.clone()),
            Field::Other(_) => return None,
        })
    }

    pub(super) fn to_cbor(&self) -> Value {
        match self {
            Field::Null => Value::Null,
            Field::Int(n) => Value::Integer(Integer::from(*n)),
            Field::Real(n) => Value::Float(*n),
            Field::Text(t) => Value::Text(t.clone()),
            Field::Bytes(b) => Value::Bytes(b.clone()),
            Field::Other(v) => v.clone(),
        }
    }

    pub(super) fn from_cbor(value: Value) -> Self {
        match value {
            Value::Null => Field::Null,
            Value::Integer(n) => i64::try_from(n).map_or(Field::Other(Value::Integer(n)), Field::Int),
            Value::Float(n) => Field::Real(n),
            Value::Text(t) => Field::Text(t),
            Value::Bytes(b) => Field::Bytes(b),
            other => Field::Other(other),
        }
    }
}

/// What is left of a purged row: when it was purged, the trash clock the purge saw, and whether the
/// passphrase purge did it (which always wins). Ticket 06 decides how these merge.
#[derive(Debug, Clone, PartialEq)]
pub struct Tombstone {
    pub purged: Hlc,
    pub base_trash: Option<Hlc>,
    pub passphrase: bool,
    /// Keys this build doesn't know, kept in order.
    pub extra: Entries,
}

/// Where a `document_version`'s file is in the blob zone: the stored file (`NSFILE01` ciphertext) cut into
/// `chunks` pieces of `blobs::PIECE` bytes, its length and the sha256 of those bytes (ticket 11). The record
/// is sealed, so a device that downloads the pieces can check them before it keeps the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub chunks: u32,
    pub length: u64,
    pub sha256: [u8; 32],
}

impl Blob {
    const KEYS: [&str; 3] = ["chunks", "length", "sha256"];

    fn to_cbor(&self) -> Value {
        Value::Map(vec![
            (text("chunks"), Value::Integer(Integer::from(self.chunks))),
            (text("length"), Value::Integer(Integer::from(self.length))),
            (text("sha256"), Value::Bytes(self.sha256.to_vec())),
        ])
    }

    /// Extra keys inside are dropped: a newer build that needs more than this writes a new key.
    fn from_cbor(value: Value) -> Result<Self> {
        let (found, _) = split(map_from(value)?, &Self::KEYS)?;
        let [chunks, length, sha256]: [Option<Value>; 3] = found.try_into().map_err(|_| AppError::Damaged)?;
        let number = |v: Option<Value>| match v {
            Some(Value::Integer(n)) => u64::try_from(n).map_err(|_| AppError::Damaged),
            _ => damaged(),
        };
        Ok(Self {
            chunks: u32::try_from(number(chunks)?).map_err(|_| AppError::Damaged)?,
            length: number(length)?,
            sha256: match sha256 {
                Some(Value::Bytes(b)) => b.try_into().map_err(|_| AppError::Damaged)?,
                _ => return damaged(),
            },
        })
    }
}

/// One synced row, or the tombstone of one.
#[derive(Clone, PartialEq)]
pub struct Record {
    pub format: u8,
    pub table: String,
    pub id: String,
    /// The key columns and every synced column, by name. A derived column is here only while pinned.
    pub values: BTreeMap<String, Field>,
    /// The clock of each register, by name (`classes::register`).
    pub clocks: BTreeMap<String, Hlc>,
    pub batch: Option<String>,
    pub label: Option<String>,
    pub tombstone: Option<Tombstone>,
    /// Only on a `document_version`: where its file is in the blob zone.
    pub blob: Option<Blob>,
    /// Top-level keys this build doesn't know, kept in order.
    pub extra: Entries,
}

/// Leaves out the label, which can name a person, and shows values by kind only.
impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("format", &self.format)
            .field("table", &self.table)
            .field("id", &self.id)
            .field("values", &self.values)
            .field("clocks", &self.clocks)
            .field("batch", &self.batch)
            .field("label", &self.label.as_ref().map(|l| format!("{} bytes", l.len())))
            .field("tombstone", &self.tombstone)
            .field("blob", &self.blob.as_ref().map(|b| b.chunks))
            .field("extra", &self.extra.len())
            .finish()
    }
}

fn damaged<T>() -> Result<T> {
    Err(AppError::Damaged)
}

fn text(key: &str) -> Value {
    Value::Text(key.to_owned())
}

pub(super) fn clock_bytes(hlc: &Hlc) -> Value {
    // The text form is 32 hex digits, so it always decodes to 16 bytes.
    Value::Bytes(hex::decode(hlc.encode()).unwrap_or_default())
}

pub(super) fn clock_from(value: Value) -> Result<Hlc> {
    match value {
        Value::Bytes(b) if b.len() == 16 => Hlc::parse(&hex::encode(b)).ok_or(AppError::Damaged),
        _ => damaged(),
    }
}

fn text_from(value: Value) -> Result<String> {
    match value {
        Value::Text(t) => Ok(t),
        _ => damaged(),
    }
}

fn optional_text(value: Value) -> Result<Option<String>> {
    match value {
        Value::Null => Ok(None),
        other => text_from(other).map(Some),
    }
}

pub(super) fn map_from(value: Value) -> Result<Entries> {
    match value {
        Value::Map(entries) => Ok(entries),
        _ => damaged(),
    }
}

pub(super) fn format_from(value: Value) -> Result<u8> {
    match value {
        Value::Integer(n) => u8::try_from(n).ok().filter(|f| *f > 0).ok_or(AppError::Damaged),
        _ => damaged(),
    }
}

/// Splits a map into the known keys, in the order of `known`, and the rest. A repeated known key is damage.
pub(super) fn split(entries: Entries, known: &[&str]) -> Result<(Vec<Option<Value>>, Entries)> {
    let mut found: Vec<Option<Value>> = vec![None; known.len()];
    let mut extra = vec![];
    for (key, value) in entries {
        match key.as_text().and_then(|k| known.iter().position(|n| *n == k)) {
            Some(at) if found[at].is_some() => return damaged(),
            Some(at) => found[at] = Some(value),
            None => extra.push((key, value)),
        }
    }
    Ok((found, extra))
}

/// A map with text keys and no key twice.
fn named<T>(value: Value, mut each: impl FnMut(Value) -> Result<T>) -> Result<BTreeMap<String, T>> {
    let mut out = BTreeMap::new();
    for (key, value) in map_from(value)? {
        let Value::Text(key) = key else { return damaged() };
        if out.insert(key, each(value)?).is_some() {
            return damaged();
        }
    }
    Ok(out)
}

impl Tombstone {
    const KEYS: [&str; 3] = ["purged", "base_trash", "passphrase"];

    fn to_cbor(&self) -> Value {
        let mut out = vec![(text("purged"), clock_bytes(&self.purged))];
        if let Some(base) = &self.base_trash {
            out.push((text("base_trash"), clock_bytes(base)));
        }
        out.push((text("passphrase"), Value::Bool(self.passphrase)));
        out.extend(self.extra.iter().cloned());
        Value::Map(out)
    }

    fn from_cbor(value: Value) -> Result<Self> {
        let (found, extra) = split(map_from(value)?, &Self::KEYS)?;
        let [purged, base_trash, passphrase]: [Option<Value>; 3] =
            found.try_into().map_err(|_| AppError::Damaged)?;
        Ok(Self {
            purged: clock_from(purged.ok_or(AppError::Damaged)?)?,
            base_trash: base_trash.map(clock_from).transpose()?,
            passphrase: match passphrase {
                None => false,
                Some(Value::Bool(b)) => b,
                Some(_) => return damaged(),
            },
            extra,
        })
    }
}

impl Record {
    const KEYS: [&str; 9] =
        ["format", "table", "id", "values", "clocks", "batch", "label", "tombstone", "blob"];

    fn to_cbor(&self) -> Value {
        let mut out = vec![
            (text("format"), Value::Integer(Integer::from(self.format))),
            (text("table"), text(&self.table)),
            (text("id"), text(&self.id)),
            (text("values"), Value::Map(self.values.iter().map(|(k, v)| (text(k), v.to_cbor())).collect())),
            (
                text("clocks"),
                Value::Map(self.clocks.iter().map(|(k, v)| (text(k), clock_bytes(v))).collect()),
            ),
        ];
        if let Some(batch) = &self.batch {
            out.push((text("batch"), text(batch)));
        }
        if let Some(label) = &self.label {
            out.push((text("label"), text(label)));
        }
        if let Some(tombstone) = &self.tombstone {
            out.push((text("tombstone"), tombstone.to_cbor()));
        }
        if let Some(blob) = &self.blob {
            out.push((text("blob"), blob.to_cbor()));
        }
        out.extend(self.extra.iter().cloned());
        Value::Map(out)
    }

    fn from_cbor(value: Value) -> Result<Self> {
        let (found, extra) = split(map_from(value)?, &Self::KEYS)?;
        let [format, table, id, values, clocks, batch, label, tombstone, blob]: [Option<Value>; 9] =
            found.try_into().map_err(|_| AppError::Damaged)?;
        Ok(Self {
            format: format_from(format.ok_or(AppError::Damaged)?)?,
            table: text_from(table.ok_or(AppError::Damaged)?)?,
            id: text_from(id.ok_or(AppError::Damaged)?)?,
            values: values.map_or(Ok(BTreeMap::new()), |v| named(v, |f| Ok(Field::from_cbor(f))))?,
            clocks: clocks.map_or(Ok(BTreeMap::new()), |v| named(v, clock_from))?,
            batch: batch.map(optional_text).transpose()?.flatten(),
            label: label.map(optional_text).transpose()?.flatten(),
            tombstone: tombstone.map(Tombstone::from_cbor).transpose()?,
            blob: blob.map(Blob::from_cbor).transpose()?,
            extra,
        })
    }

    /// The CBOR plaintext, before padding.
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        encode(&self.to_cbor())
    }

    pub fn decode(cbor: &[u8]) -> Result<Self> {
        Self::from_cbor(decode(cbor)?)
    }

    /// Reads the record of one row from the vault: its synced columns and the clocks in `sync_row`.
    /// A row that is gone but was purged gives a tombstone. `None` when the row has no stamp.
    pub fn read(db: &Connection, table: &str, row_id: &str) -> Result<Option<Self>> {
        let spec = classes::table(table).ok_or(AppError::Storage)?;
        if !spec.syncs_key(row_id) {
            return Err(AppError::Storage);
        }
        let Some(stamps) = super::stamps(db, table, row_id)? else { return Ok(None) };
        let clocks = stamps
            .clocks
            .iter()
            .map(|(name, at)| Ok((name.clone(), at.as_str().and_then(Hlc::parse).ok_or(AppError::Damaged)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let key = spec.key_columns();
        let key_values: Vec<&str> = match key.len() {
            1 => vec![row_id],
            _ => row_id.split_once('/').map(|(a, b)| vec![a, b]).ok_or(AppError::Damaged)?,
        };
        let columns: Vec<(&str, Class)> = key
            .iter()
            .map(|c| (*c, Class::Sync))
            .chain(spec.columns.iter().copied().filter(|(_, class)| *class != Class::Device))
            .collect();
        // Every name here comes from the class registry, not from input.
        let sql = format!(
            "SELECT {} FROM main.{} WHERE {}",
            columns.iter().map(|(c, _)| *c).collect::<Vec<_>>().join(", "),
            spec.name,
            key.iter()
                .enumerate()
                .map(|(n, c)| format!("{c} = ?{}", n + 1))
                .collect::<Vec<_>>()
                .join(" AND "),
        );
        let row: Option<Vec<Sql>> = db
            .prepare_cached(&sql)?
            .query_row(rusqlite::params_from_iter(&key_values), |r| {
                (0..columns.len()).map(|n| r.get::<_, Sql>(n)).collect()
            })
            .optional()?;
        let mut record = Self {
            format: SYNC_FORMAT,
            table: spec.name.to_owned(),
            id: row_id.to_owned(),
            values: BTreeMap::new(),
            clocks,
            batch: stamps.last_batch,
            label: stamps.last_label,
            tombstone: None,
            blob: None,
            extra: vec![],
        };
        match row {
            Some(row) => {
                let pinned = columns
                    .iter()
                    .zip(&row)
                    .any(|((c, _), v)| *c == "status_pinned" && *v == Sql::Integer(1));
                for ((column, class), value) in columns.iter().zip(row) {
                    if *class != Class::Derived || pinned {
                        record.values.insert((*column).to_owned(), Field::from_sql(value));
                    }
                }
                if spec.name == "document_version"
                    && let Some(Field::Text(file)) = record.values.get("file")
                {
                    record.blob = super::blobs::info(db, file)?;
                }
                // What a newer build wrote that this one can't store goes back out with the row.
                super::unknown::fill(db, &mut record)?;
            }
            None => {
                let Some(purged) = record.clocks.get(PURGED).copied() else { return Ok(None) };
                let base_trash = record.clocks.get(classes::register("deleted_at")).copied();
                // A record row keeps the tombstone its purge wrote, with the passphrase flag.
                let kept = match crate::records::TABLES.contains(&spec.name) {
                    true => super::tombstone(db, spec.name, row_id)?,
                    false => None,
                };
                record.tombstone = Some(match kept {
                    Some(stone) => Tombstone {
                        purged: stone.purged,
                        base_trash: stone.base_trash,
                        passphrase: stone.passphrase,
                        extra: vec![],
                    },
                    None => Tombstone { purged, base_trash, passphrase: false, extra: vec![] },
                });
            }
        }
        Ok(Some(record))
    }
}

pub(super) fn encode(value: &Value) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(vec![]);
    ciborium::into_writer(value, &mut *out).map_err(|_| AppError::Storage)?;
    Ok(out)
}

/// CBOR nests a record three or four deep. Anything much deeper is refused.
const DEPTH: usize = 32;

pub(super) fn decode(cbor: &[u8]) -> Result<Value> {
    let mut rest = cbor;
    let value =
        ciborium::de::from_reader_with_recursion_limit(&mut rest, DEPTH).map_err(|_| AppError::Damaged)?;
    if !rest.is_empty() {
        return damaged();
    }
    Ok(value)
}

/// What CloudKit stores: the zone and record names and the sealed bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    pub zone: String,
    pub name: String,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for Sealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sealed").field("name", &self.name).field("len", &self.bytes.len()).finish()
    }
}

/// The authenticated data: each part with its length in front, so no two lists of parts give the same bytes.
pub(super) fn aad(vault_id: &str, generation: u32, zone: &str, name: &str, format: u8) -> Vec<u8> {
    let mut out = b"nura/sync/aad".to_vec();
    for part in [vault_id.as_bytes(), &generation.to_be_bytes(), zone.as_bytes(), name.as_bytes(), &[format]]
    {
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// Pads `cbor` to a bucket and seals it. The nonce is random except in fixture tests.
pub(super) fn seal_bytes(
    keys: &SyncKeys,
    zone: &str,
    name: &str,
    format: u8,
    cbor: &[u8],
    nonce: [u8; NONCE],
) -> Result<Vec<u8>> {
    let size = bucket(HEAD + TAG + LENGTH + cbor.len())
        .ok_or(AppError::Invalid { field: "record", reason: Reason::TooLong })?;
    let length = u32::try_from(cbor.len()).map_err(|_| AppError::Storage)?;
    let mut padded = Zeroizing::new(Vec::with_capacity(size - HEAD - TAG));
    padded.extend_from_slice(&length.to_be_bytes());
    padded.extend_from_slice(cbor);
    padded.resize(size - HEAD - TAG, 0);
    let aad = aad(keys.vault_id(), keys.generation(), zone, name, format);
    let sealed = cipher(&keys.record)
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: &padded, aad: &aad })
        .map_err(|_| AppError::Storage)?;
    let mut out = Vec::with_capacity(size);
    out.push(format);
    out.extend_from_slice(&keys.generation().to_be_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    debug_assert_eq!(out.len(), size);
    Ok(out)
}

/// Opens sealed bytes and gives back the format and the CBOR. Every failure is `Damaged`.
pub(super) fn open_bytes(
    keys: &SyncKeys,
    zone: &str,
    name: &str,
    bytes: &[u8],
) -> Result<(u8, Zeroizing<Vec<u8>>)> {
    if !is_bucket(bytes.len()) {
        return damaged();
    }
    let format = bytes[0];
    if format == 0 || generation_of(bytes) != Some(keys.generation()) {
        return damaged();
    }
    let aad = aad(keys.vault_id(), keys.generation(), zone, name, format);
    let padded = Zeroizing::new(
        cipher(&keys.record)
            .decrypt(XNonce::from_slice(&bytes[5..HEAD]), Payload { msg: &bytes[HEAD..], aad: &aad })
            .map_err(|_| AppError::Damaged)?,
    );
    let length = padded
        .get(..LENGTH)
        .and_then(|l| l.try_into().ok())
        .map(u32::from_be_bytes)
        .ok_or(AppError::Damaged)?;
    let end =
        LENGTH.checked_add(length as usize).filter(|end| *end <= padded.len()).ok_or(AppError::Damaged)?;
    if padded[end..].iter().any(|b| *b != 0) {
        return damaged();
    }
    Ok((format, Zeroizing::new(padded[LENGTH..end].to_vec())))
}

pub(super) fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.bytes().into())
}

/// Seals a record for the data zone under its HMAC name.
pub fn seal(keys: &SyncKeys, record: &Record) -> Result<Sealed> {
    seal_with(keys, record, random())
}

pub(super) fn seal_with(keys: &SyncKeys, record: &Record, nonce: [u8; NONCE]) -> Result<Sealed> {
    let zone = keys.zone_name(Zone::Data);
    let name = keys.record_name(&record.table, &record.id);
    let bytes = seal_bytes(keys, &zone, &name, record.format, &record.encode()?, nonce)?;
    Ok(Sealed { zone, name, bytes })
}

/// Opens a record that CloudKit holds under `zone` and `name`. Fails when anything was changed, when it
/// belongs to another vault, generation, zone or name, or when it names another row than `name` does.
pub fn open(keys: &SyncKeys, zone: &str, name: &str, bytes: &[u8]) -> Result<Record> {
    let (format, cbor) = open_bytes(keys, zone, name, bytes)?;
    let record = Record::decode(&cbor)?;
    if record.format != format || keys.record_name(&record.table, &record.id) != name {
        return damaged();
    }
    Ok(record)
}

/// The zone's own record: which format writers use and the oldest reader that may still send.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneHeader {
    pub sync_format: u8,
    pub min_reader: u8,
    pub extra: Entries,
}

impl ZoneHeader {
    const KEYS: [&str; 2] = ["sync_format", "min_reader"];

    /// The header this build writes.
    pub fn current() -> Self {
        Self { sync_format: SYNC_FORMAT, min_reader: MIN_READER, extra: vec![] }
    }

    /// The header a build that writes `mine` puts over this one, or `None` when this one already says as
    /// much. Each number only goes up, so an older build never lowers what a newer one set, and keys this
    /// build doesn't know stay. A build that may not send to this zone changes nothing.
    pub fn raised(&self, mine: &ZoneHeader) -> Option<ZoneHeader> {
        if may_send_as(Some(self), mine.sync_format).is_err() {
            return None;
        }
        let up = ZoneHeader {
            sync_format: self.sync_format.max(mine.sync_format),
            min_reader: self.min_reader.max(mine.min_reader),
            extra: self.extra.clone(),
        };
        (up.sync_format != self.sync_format || up.min_reader != self.min_reader).then_some(up)
    }

    fn to_cbor(&self) -> Value {
        let mut out = vec![
            (text("sync_format"), Value::Integer(Integer::from(self.sync_format))),
            (text("min_reader"), Value::Integer(Integer::from(self.min_reader))),
        ];
        out.extend(self.extra.iter().cloned());
        Value::Map(out)
    }

    fn from_cbor(value: Value) -> Result<Self> {
        let (found, extra) = split(map_from(value)?, &Self::KEYS)?;
        let [sync_format, min_reader]: [Option<Value>; 2] =
            found.try_into().map_err(|_| AppError::Damaged)?;
        Ok(Self {
            sync_format: format_from(sync_format.ok_or(AppError::Damaged)?)?,
            min_reader: format_from(min_reader.ok_or(AppError::Damaged)?)?,
            extra,
        })
    }
}

pub fn seal_header(keys: &SyncKeys, header: &ZoneHeader) -> Result<Sealed> {
    seal_header_with(keys, header, random())
}

pub(super) fn seal_header_with(keys: &SyncKeys, header: &ZoneHeader, nonce: [u8; NONCE]) -> Result<Sealed> {
    let zone = keys.zone_name(Zone::Data);
    let name = keys.header_name();
    let bytes = seal_bytes(keys, &zone, &name, header.sync_format, &encode(&header.to_cbor())?, nonce)?;
    Ok(Sealed { zone, name, bytes })
}

pub fn open_header(keys: &SyncKeys, zone: &str, name: &str, bytes: &[u8]) -> Result<ZoneHeader> {
    if name != keys.header_name() {
        return damaged();
    }
    let (format, cbor) = open_bytes(keys, zone, name, bytes)?;
    let header = ZoneHeader::from_cbor(decode(&cbor)?)?;
    if header.sync_format != format {
        return damaged();
    }
    Ok(header)
}

/// Whether this build may send to a zone with this header. A zone that a newer build marked as needing a
/// newer reader gets nothing from this one, and the user is asked to update ("Update Nura on this device").
pub fn may_send(header: Option<&ZoneHeader>) -> Result<()> {
    may_send_as(header, SYNC_FORMAT)
}

/// `may_send` for a build that reads formats up to `reads`.
pub fn may_send_as(header: Option<&ZoneHeader>, reads: u8) -> Result<()> {
    match header {
        Some(h) if h.min_reader > reads => Err(AppError::NewerVersion),
        _ => Ok(()),
    }
}
