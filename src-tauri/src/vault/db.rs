use std::{
    fs,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, ErrorCode, OpenFlags};
use zeroize::Zeroizing;

use super::{attempts::now, crypto::Key, files};
use crate::error::{AppError, Result};

impl From<rusqlite::Error> for AppError {
    /// A full disk or a permission problem must not be reported as damage.
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => Self::Damaged,
            Some(ErrorCode::ConstraintViolation) => Self::Conflict,
            _ => Self::Storage,
        }
    }
}

/// Each entry runs once, in order. All that are due run in one transaction.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE setting (
        name TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;",
    include_str!("../records/schema.sql"),
    crate::records::consent::MIGRATION,
    crate::records::protected::MIGRATION,
    crate::records::plan_types::REUSABLE_NAMES,
    // Earlier test builds made tables for an importer here. The place stays taken, so that a vault
    // they made is not refused as newer and gets every later entry.
    "",
    REMOVE_IMPORT,
    crate::scan::MIGRATION,
    crate::records::allowance::MIGRATION,
    crate::scan::LINES,
    crate::records::customers::NAME_PARTS,
    crate::records::cms::files::MIGRATION,
    crate::records::customers::MEMBER_ID,
    crate::records::plan_types::STAND_INS,
    crate::sync::MIGRATION,
    crate::sync::PARKING,
    crate::sync::TRASH,
    crate::sync::REPAIRS,
    crate::sync::outbox::MIGRATION,
    crate::sync::keyring::MIGRATION,
    crate::sync::blobs::MIGRATION,
    crate::sync::restore::MIGRATION,
    crate::sync::unknown::MIGRATION,
    crate::scan::FILL,
    AI_TABLES,
    crate::records::ai_sent::MIGRATION,
    crate::records::assistant::PLAN_TABLE,
    crate::records::assistant::COMPARISON_TABLE,
];

/// The assistant's tables (Nura assistant spec, "Storage and sync classes"). The synced ones are record
/// tables, so Trash, undo and sync treat them like any record. `ai_message` rows never change once written:
/// a trigger refuses any edit apart from the trash columns. The device-only tables get their other columns
/// from the tickets that use them. It only adds to the schema, and running this twice changes nothing.
pub const AI_TABLES: &str = "
CREATE TABLE IF NOT EXISTS ai_conversation (
    id TEXT PRIMARY KEY, title TEXT, pinned INTEGER NOT NULL DEFAULT 0, has_person INTEGER NOT NULL DEFAULT 0,
    public_only INTEGER NOT NULL DEFAULT 0, snapshot_id TEXT, week_cut TEXT, day_cut TEXT, watermark TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS ai_message (
    id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES ai_conversation ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'tool')), parts TEXT NOT NULL, cost REAL,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS ai_message_conversation ON ai_message (conversation_id);
CREATE TRIGGER IF NOT EXISTS ai_message_insert_only BEFORE UPDATE ON ai_message
WHEN OLD.conversation_id IS NOT NEW.conversation_id OR OLD.role IS NOT NEW.role OR OLD.parts IS NOT NEW.parts
    OR OLD.cost IS NOT NEW.cost OR OLD.created_at IS NOT NEW.created_at
BEGIN SELECT RAISE(ABORT, 'ai_message is insert-only'); END;
CREATE TABLE IF NOT EXISTS ai_handle (
    id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES ai_conversation ON DELETE CASCADE,
    handle TEXT NOT NULL, kind TEXT NOT NULL, origin TEXT NOT NULL CHECK (origin IN ('user', 'tool')),
    records TEXT, figure TEXT, lineage TEXT, member_kind TEXT, sort TEXT,
    withheld INTEGER NOT NULL DEFAULT 0, person_scoped INTEGER NOT NULL DEFAULT 0, scope TEXT, spec TEXT, former TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS ai_handle_name ON ai_handle (conversation_id, handle) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS ai_handle_conversation ON ai_handle (conversation_id, handle);
CREATE TABLE IF NOT EXISTS ai_chart (
    id TEXT PRIMARY KEY, handle_id TEXT NOT NULL REFERENCES ai_handle ON DELETE CASCADE,
    figures TEXT NOT NULL, as_of TEXT NOT NULL,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS ai_chart_handle ON ai_chart (handle_id);
CREATE TABLE IF NOT EXISTS ai_release (
    id TEXT PRIMARY KEY, conversation_id TEXT REFERENCES ai_conversation ON DELETE CASCADE, digest_week TEXT,
    cell_key TEXT NOT NULL, value TEXT NOT NULL,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT,
    CHECK ((conversation_id IS NULL) <> (digest_week IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS ai_release_conversation ON ai_release (conversation_id);
CREATE INDEX IF NOT EXISTS ai_release_week ON ai_release (digest_week);
CREATE TABLE IF NOT EXISTS ai_insight (
    id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL,
    refs TEXT NOT NULL DEFAULT '[]', charts TEXT NOT NULL DEFAULT '[]',
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS ai_digest (
    id TEXT PRIMARY KEY, week TEXT NOT NULL, findings TEXT NOT NULL DEFAULT '[]', narration TEXT, narrated_by TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS ai_tpmo_count (
    id TEXT PRIMARY KEY, county_fips TEXT NOT NULL, organizations INTEGER NOT NULL, plans INTEGER NOT NULL,
    represents_all INTEGER NOT NULL DEFAULT 0,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS ai_egress (
    id INTEGER PRIMARY KEY, device_id TEXT NOT NULL, at INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS ai_usage (
    month TEXT NOT NULL, device_id TEXT NOT NULL, cost REAL NOT NULL DEFAULT 0, requests INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (month, device_id)
) STRICT;
CREATE TABLE IF NOT EXISTS ai_snapshot (
    id INTEGER PRIMARY KEY, cut TEXT NOT NULL, cut_kind TEXT NOT NULL CHECK (cut_kind IN ('week', 'day')),
    watermark TEXT NOT NULL, projections TEXT NOT NULL,
    UNIQUE (cut, cut_kind)
) STRICT;
CREATE TABLE IF NOT EXISTS ai_mcp_client (
    signer TEXT PRIMARY KEY, display_name TEXT NOT NULL, allowed INTEGER NOT NULL DEFAULT 0, last_used INTEGER
) STRICT;";

/// Takes out what that importer left. Its columns on other tables stay unused in such a vault, so that
/// earlier changes can still be undone.
const REMOVE_IMPORT: &str = "
DROP TRIGGER IF EXISTS import_forget_plan_type;
DROP TRIGGER IF EXISTS import_forget_activity_type;
DROP TRIGGER IF EXISTS import_forget_customer;
DROP TRIGGER IF EXISTS import_forget_customer_interest;
DROP TRIGGER IF EXISTS import_forget_status_history;
DROP TRIGGER IF EXISTS import_forget_appointment_proof;
DROP TRIGGER IF EXISTS import_forget_plan;
DROP TRIGGER IF EXISTS import_forget_policy;
DROP TRIGGER IF EXISTS import_forget_policy_residual;
DROP TRIGGER IF EXISTS import_forget_policy_history;
DROP TRIGGER IF EXISTS import_forget_event;
DROP TRIGGER IF EXISTS import_forget_event_attendee;
DROP TRIGGER IF EXISTS import_forget_event_policy;
DROP TRIGGER IF EXISTS import_forget_event_outcome;
DROP TRIGGER IF EXISTS import_forget_activity;
DROP TRIGGER IF EXISTS import_forget_task;
DROP TRIGGER IF EXISTS import_forget_folder;
DROP TRIGGER IF EXISTS import_forget_document;
DROP TRIGGER IF EXISTS import_forget_document_link;
DROP TABLE IF EXISTS import_record;
DROP TABLE IF EXISTS import_run;
UPDATE customer SET had_in_force = 0 WHERE had_in_force = 2;";

/// Makes a new database. The file must not exist yet.
pub fn create(path: &Path, key: &Key) -> Result<Connection> {
    if path.exists() {
        return Err(AppError::AlreadyExists);
    }
    let mut db = connect(path, key, OpenFlags::SQLITE_OPEN_CREATE)?;
    configure(&db)?;
    migrate(&mut db, MIGRATIONS)?;
    crate::sync::attach(&db)?;
    Ok(db)
}

/// Opens an existing database and checks it before anything is written. An update first keeps a snapshot.
pub fn open(path: &Path, key: &Key) -> Result<Connection> {
    open_with(path, key, true)
}

/// The same for an unpacked backup, which needs no snapshot because the backup is one.
pub fn open_copy(path: &Path, key: &Key) -> Result<Connection> {
    open_with(path, key, false)
}

fn open_with(path: &Path, key: &Key, keep: bool) -> Result<Connection> {
    // SQLite treats a missing or empty file as a valid empty database.
    if !path.exists() {
        return Err(AppError::Damaged);
    }
    let mut db = connect(path, key, OpenFlags::empty())?;
    check_version(&db)?;
    configure(&db)?;
    // A crash during a checkpoint can leave a torn page whose good copy is in the WAL. The
    // integrity check reads the main file only, so the WAL has to be applied first.
    checkpoint(&db)?;
    check_integrity(&db)?;
    let version = schema_version(&db)?;
    if keep && version < MIGRATIONS.len() {
        snapshot(&db, path, key, version)?;
    }
    add_missed_stand_ins(&mut db)?;
    migrate(&mut db, MIGRATIONS)?;
    crate::sync::attach(&db)?;
    Ok(db)
}

/// A copy of the database from before a migration, or one that going back replaced. It has the same key.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub path: PathBuf,
    pub replaced: bool,
    pub at: u64,
    pub size: u64,
}

const SNAPSHOT_SECONDS: u64 = 7 * 24 * 60 * 60;

impl Snapshot {
    pub fn expires(&self) -> u64 {
        self.at.saturating_add(SNAPSHOT_SECONDS)
    }
}

/// Copies the database and checks the copy. SQLCipher gives it the same key. A failure stops the migration.
fn snapshot(db: &Connection, path: &Path, key: &Key, version: usize) -> Result<()> {
    let folder = path.parent().ok_or(AppError::Storage)?;
    let temporary = folder.join("records.pre.tmp");
    let made = (|| {
        // Left by an update that was cut off.
        remove_database(&temporary)?;
        db.execute("VACUUM INTO ?1", [temporary.to_str().ok_or(AppError::Storage)?])?;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        fs::OpenOptions::new().write(true).open(&temporary)?.sync_all()?;
        close(inspect(&temporary, key)?)?;
        let old = snapshots(folder);
        let kept = folder.join(format!("records.pre-{version}-{}.db", free_time(folder)));
        fs::rename(&temporary, &kept)?;
        files::sync_parent(&kept)?;
        // One is kept.
        for other in old.into_iter().filter(|o| !o.replaced) {
            remove_database(&other.path)?;
        }
        Ok(())
    })();
    if made.is_err() {
        let _ = remove_database(&temporary);
    }
    made
}

/// Snapshots in the vault folder, newest first. The name tells what each one is.
pub fn snapshots(folder: &Path) -> Vec<Snapshot> {
    let mut out = vec![];
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(middle) = name.strip_prefix("records.").and_then(|n| n.strip_suffix(".db")) else {
            continue;
        };
        let Some((kind, at)) = middle.rsplit_once('-') else { continue };
        let replaced = kind == "replaced";
        if !replaced && !kind.strip_prefix("pre-").is_some_and(|v| v.parse::<u32>().is_ok()) {
            continue;
        }
        if let (Ok(at), Ok(meta)) = (at.parse(), entry.metadata()) {
            out.push(Snapshot { path: entry.path(), replaced, at, size: meta.len() });
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.at));
    out
}

/// Deletes snapshots that are 7 days old.
pub fn drop_old_snapshots(folder: &Path, now: u64) {
    for old in snapshots(folder) {
        if old.expires() <= now {
            let _ = remove_database(&old.path);
        }
    }
}

/// Checks a snapshot and gives it the name that the replaced records will have.
/// Doing that first means a crash can't leave those under a name that a migration reuses.
pub fn prepare_snapshot(path: &Path, key: &Key, snapshot: &Snapshot) -> Result<PathBuf> {
    close(inspect(&snapshot.path, key)?)?;
    // A WAL next to the wrong database would be damage.
    for side in sides(&snapshot.path) {
        remove(&side)?;
    }
    let folder = path.parent().ok_or(AppError::Storage)?;
    let place = folder.join(format!("records.replaced-{}.db", free_time(folder)));
    fs::rename(&snapshot.path, &place)?;
    Ok(place)
}

/// Puts a prepared snapshot in place of the closed and checkpointed database, which is kept for 7 days.
/// Opening the snapshot migrates it again.
pub fn swap_snapshot(path: &Path, place: &Path) -> Result<()> {
    for side in sides(path) {
        remove(&side)?;
    }
    files::exchange(path, place)
}

/// A time that no snapshot has yet, because the time is how the user picks one.
fn free_time(folder: &Path) -> u64 {
    let taken = snapshots(folder);
    let mut at = now();
    while taken.iter().any(|s| s.at == at) {
        at += 1;
    }
    at
}

/// The files that SQLite keeps next to a database.
fn sides(path: &Path) -> [PathBuf; 3] {
    ["wal", "shm", "journal"].map(|end| PathBuf::from(format!("{}-{end}", path.display())))
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn remove_database(path: &Path) -> Result<()> {
    for side in sides(path) {
        remove(&side)?;
    }
    remove(path)
}

/// Opens a copy to check it, without migrating it.
pub fn inspect(path: &Path, key: &Key) -> Result<Connection> {
    if !path.exists() {
        return Err(AppError::Damaged);
    }
    let db = connect(path, key, OpenFlags::empty())?;
    check_version(&db)?;
    db.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA cipher_memory_security = ON;")?;
    check_integrity(&db)?;
    Ok(db)
}

fn check_version(db: &Connection) -> Result<()> {
    match schema_version(db)? {
        0 => Err(AppError::Damaged),
        v if v > MIGRATIONS.len() => Err(AppError::NewerVersion),
        _ => Ok(()),
    }
}

fn connect(path: &Path, key: &Key, extra: OpenFlags) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX | extra;
    let db = Connection::open_with_flags(path, flags)?;
    let pragma =
        Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", Zeroizing::new(hex::encode(key.bytes())).as_str()));
    db.execute_batch(&pragma)?;
    // A wrong key or a changed header fails at the first read.
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
    Ok(db)
}

fn configure(db: &Connection) -> Result<()> {
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = FULL;
         PRAGMA fullfsync = ON;
         PRAGMA checkpoint_fullfsync = ON;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA secure_delete = ON;
         PRAGMA cipher_memory_security = ON;",
    )?;
    Ok(())
}

pub fn checkpoint(db: &Connection) -> Result<()> {
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

fn schema_version(db: &Connection) -> Result<usize> {
    let version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    Ok(version as usize)
}

fn check_integrity(db: &Connection) -> Result<()> {
    // Both return problems as rows. The first verifies every page's authentication tag.
    let mut cipher = db.prepare("PRAGMA cipher_integrity_check")?;
    if cipher.query([])?.next()?.is_some() {
        return Err(AppError::Damaged);
    }
    let result: String = db.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if result == "ok" { Ok(()) } else { Err(AppError::Damaged) }
}

/// Where the stand-in amounts sit in `MIGRATIONS`. Mac releases ran it right after the member ID.
const STAND_INS_AT: usize = 13;

/// Test builds of the iOS companion put the sync entries where the stand-in amounts now sit, so their
/// vaults ran every sync entry but never the stand-ins. Such a vault is past this place without the
/// columns: it gets them now and counts one more, so the entries it ran are not run again.
fn add_missed_stand_ins(db: &mut Connection) -> Result<()> {
    let version = schema_version(db)?;
    if version <= STAND_INS_AT {
        return Ok(());
    }
    let has: bool = db.query_row(
        "SELECT count(*) > 0 FROM pragma_table_info('plan_type') WHERE name = 'stand_in_commission'",
        [],
        |row| row.get(0),
    )?;
    if has {
        return Ok(());
    }
    let transaction = db.transaction()?;
    transaction.execute_batch(MIGRATIONS[STAND_INS_AT])?;
    transaction.pragma_update(None, "user_version", (version + 1) as i64)?;
    transaction.commit()?;
    Ok(())
}

fn migrate(db: &mut Connection, migrations: &[&str]) -> Result<()> {
    let version = schema_version(db)?;
    if version > migrations.len() {
        return Err(AppError::NewerVersion);
    }
    if version == migrations.len() {
        return Ok(());
    }
    // A migration may rebuild a table. With keys enforced, dropping the old one would touch rows that
    // point at it. SQLite ignores this setting inside a transaction, so it goes around all of them.
    db.pragma_update(None, "foreign_keys", false)?;
    let result = (|| {
        let transaction = db.transaction()?;
        for sql in &migrations[version..] {
            transaction.execute_batch(sql)?;
            if transaction.prepare("PRAGMA foreign_key_check")?.query([])?.next()?.is_some() {
                return Err(AppError::Storage);
            }
        }
        transaction.pragma_update(None, "user_version", migrations.len() as i64)?;
        transaction.commit()?;
        Ok(())
    })();
    db.pragma_update(None, "foreign_keys", true)?;
    result
}

/// Writes a copy of the database `db` holds to `target` under another key, with SQLCipher's export, and
/// waits for the disk. Resetting the encryption keys uses it; `target` must not exist yet.
pub fn export(db: &Connection, target: &Path, key: &Key) -> Result<()> {
    // The vault's connection opens files without creating them, and an attached file takes its flags. An
    // empty file is an empty database to SQLite.
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists { AppError::AlreadyExists } else { e.into() }
    })?;
    let version: i64 = db.query_row("PRAGMA main.user_version", [], |row| row.get(0))?;
    let path = target.to_str().ok_or(AppError::Storage)?;
    let raw = Zeroizing::new(format!("x'{}'", Zeroizing::new(hex::encode(key.bytes())).as_str()));
    db.execute("ATTACH DATABASE ?1 AS rekey KEY ?2", rusqlite::params![path, raw.as_str()])?;
    // Rows are copied table by table, so a key check would see a child before its parent.
    db.pragma_update(None, "foreign_keys", false)?;
    let copied = (|| {
        db.query_row("SELECT sqlcipher_export('rekey')", [], |_| Ok(()))?;
        db.execute_batch(&format!("PRAGMA rekey.user_version = {version};"))?;
        Ok::<_, AppError>(())
    })();
    let keys = db.pragma_update(None, "foreign_keys", true);
    let detached = db.execute("DETACH DATABASE rekey", []);
    copied?;
    keys?;
    detached?;
    fs::set_permissions(target, fs::Permissions::from_mode(0o600))?;
    fs::OpenOptions::new().write(true).open(target)?.sync_all()?;
    Ok(())
}

pub fn close(db: Connection) -> Result<()> {
    let result = checkpoint(&db);
    db.close().map_err(|_| AppError::Storage)?;
    result
}

/// A migrated database in memory, for tests of record rules.
#[cfg(test)]
pub fn memory() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    migrate(&mut db, MIGRATIONS).unwrap();
    crate::sync::attach(&db).unwrap();
    db
}

/// Every text and blob value in every table, with its table, for tests that a value is stored nowhere.
#[cfg(test)]
pub fn every_value(db: &Connection) -> Vec<(String, Vec<u8>)> {
    use rusqlite::types::Value;
    let mut tables = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").unwrap();
    let names: Vec<String> = tables.query_map([], |r| r.get(0)).unwrap().map(|t| t.unwrap()).collect();
    let mut out = vec![];
    for table in names {
        let mut query = db.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
        let width = query.column_count();
        let mut rows = query.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for at in 0..width {
                match row.get::<_, Value>(at).unwrap() {
                    Value::Text(text) => out.push((table.clone(), text.into_bytes())),
                    Value::Blob(blob) => out.push((table.clone(), blob)),
                    _ => {}
                }
            }
        }
    }
    out
}

/// A closed vault at the schema before sync, with one customer, for migration tests.
#[cfg(test)]
pub fn make_previous(path: &Path, key: &Key) {
    make_before(path, key, crate::sync::MIGRATION);
}

/// A closed vault at the schema just before `migration`, with one customer, for migration tests.
#[cfg(test)]
pub fn make_before(path: &Path, key: &Key, migration: &str) {
    let before = MIGRATIONS.iter().position(|m| *m == migration).unwrap();
    let mut db = connect(path, key, OpenFlags::SQLITE_OPEN_CREATE).unwrap();
    configure(&db).unwrap();
    migrate(&mut db, &MIGRATIONS[..before]).unwrap();
    db.execute(
        "INSERT INTO customer (id, name, version, created_at, updated_at) VALUES ('c', 'Ada Lark', 1, 0, 0)",
        [],
    )
    .unwrap();
    close(db).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "synthetic customer Wilhelmina Quill";

    fn filled(path: &Path, key: &Key) -> Connection {
        let db = create(path, key).unwrap();
        db.execute("INSERT INTO setting VALUES ('a', ?1)", [SECRET]).unwrap();
        db
    }

    #[test]
    fn no_file_contains_plaintext_even_while_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = filled(&dir.path().join("v.db"), &Key::random());
        let mut files = 0;
        for entry in fs::read_dir(dir.path()).unwrap() {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
            assert!(!bytes.starts_with(b"SQLite format 3"));
            files += 1;
        }
        assert!(files >= 2, "the database and its WAL should exist");
        close(db).unwrap();
    }

    #[test]
    fn wrong_key_and_changed_page_are_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.db");
        let key = Key::random();
        close(filled(&path, &key)).unwrap();
        assert_eq!(open(&path, &Key::random()).err(), Some(AppError::Damaged));
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 200;
        bytes[last] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert_eq!(open(&path, &key).err(), Some(AppError::Damaged));
    }

    #[test]
    fn emptied_file_is_damage_and_stays_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.db");
        let key = Key::random();
        close(filled(&path, &key)).unwrap();
        fs::write(&path, b"").unwrap();
        assert_eq!(open(&path, &key).err(), Some(AppError::Damaged));
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    }

    #[test]
    fn torn_page_is_repaired_from_the_wal() {
        let dir = tempfile::tempdir().unwrap();
        let (live, copy) = (dir.path().join("v.db"), dir.path().join("c.db"));
        let key = Key::random();
        close(filled(&live, &key)).unwrap();
        let db = open(&live, &key).unwrap();
        db.execute("UPDATE setting SET value = 'new'", []).unwrap();
        // Copy the state a crash would leave, then tear the page that the WAL also holds.
        fs::copy(dir.path().join("v.db-wal"), dir.path().join("c.db-wal")).unwrap();
        let mut bytes = fs::read(&live).unwrap();
        // Page 2 is the table that the update rewrote.
        bytes[2 * 4096 - 200] ^= 1;
        fs::write(&copy, bytes).unwrap();
        let recovered = open(&copy, &key).unwrap();
        let value: String = recovered.query_row("SELECT value FROM setting", [], |r| r.get(0)).unwrap();
        assert_eq!(value, "new");
    }

    #[test]
    fn a_scan_left_open_before_fill_mode_goes_on_adding() {
        let mut db = Connection::open_in_memory().unwrap();
        let at = MIGRATIONS.iter().position(|m| *m == crate::scan::FILL).unwrap();
        migrate(&mut db, &MIGRATIONS[..at]).unwrap();
        db.execute("INSERT INTO scan (id, started_at, confirmed_at) VALUES ('s', 1, 1)", []).unwrap();
        migrate(&mut db, MIGRATIONS).unwrap();
        assert_eq!(text(&db, "SELECT mode FROM scan"), "add");
        assert!(db.execute("UPDATE scan SET mode = 'other'", []).is_err());
    }

    #[test]
    fn names_saved_before_there_were_parts_are_split() {
        let mut db = Connection::open_in_memory().unwrap();
        let at = MIGRATIONS.iter().position(|m| *m == crate::records::customers::NAME_PARTS).unwrap();
        migrate(&mut db, &MIGRATIONS[..at]).unwrap();
        for (id, name) in [("a", "Winifred Abbott"), ("b", " Mary Ann  Abbott "), ("c", "Cher")] {
            db.execute(
                "INSERT INTO customer (id, name, version, created_at, updated_at) VALUES (?1, ?2, 1, 0, 0)",
                [id, name],
            )
            .unwrap();
        }
        migrate(&mut db, MIGRATIONS).unwrap();
        let parts = |id: &str| -> (Option<String>, Option<String>) {
            db.query_row("SELECT first_name, last_name FROM customer WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
        };
        assert_eq!(parts("a"), (Some("Winifred".into()), Some("Abbott".into())));
        assert_eq!(parts("b"), (Some("Mary Ann".into()), Some("Abbott".into())));
        assert_eq!(parts("c"), (Some("Cher".into()), None));
    }

    #[test]
    fn member_ids_kept_as_policy_numbers_move_to_their_customer() {
        let mut db = Connection::open_in_memory().unwrap();
        let at = MIGRATIONS.iter().position(|m| *m == crate::records::customers::MEMBER_ID).unwrap();
        migrate(&mut db, &MIGRATIONS[..at]).unwrap();
        for id in ["one", "two", "differ", "plain"] {
            db.execute(
                "INSERT INTO customer (id, name, version, created_at, updated_at) VALUES (?1, 'Ada Lark', 1, 0, 0)",
                [id],
            )
            .unwrap();
        }
        for (id, customer, number) in [
            ("p1", "one", "H10000001"),
            ("p2", "two", "H10000002"),
            ("p3", "two", "H10000002"),
            ("p4", "differ", "H10000003"),
            ("p5", "differ", "H10000004"),
            ("p6", "plain", "ABC-55"),
        ] {
            db.execute(
                "INSERT INTO policy (id, customer_id, plan_name, plan_type, carrier, policy_number, version,
                    created_at, updated_at) VALUES (?1, ?2, 'Plan', 'PPO', 'Carrier', ?3, 1, 0, 0)",
                [id, customer, number],
            )
            .unwrap();
        }
        migrate(&mut db, MIGRATIONS).unwrap();
        let member = |id: &str| -> Option<String> {
            db.query_row("SELECT member_id FROM customer WHERE id = ?1", [id], |r| r.get(0)).unwrap()
        };
        assert_eq!(member("one").as_deref(), Some("H10000001"));
        assert_eq!(member("two").as_deref(), Some("H10000002"));
        // Two numbers can't say which one is the person's.
        assert_eq!(member("differ"), None);
        assert_eq!(member("plain"), None);
        let kept: String =
            db.query_row("SELECT policy_number FROM policy WHERE id = 'p1'", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, "H10000001");
    }

    #[test]
    fn the_assistant_tables_are_additive_and_idempotent_on_a_vault_from_the_previous_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.db");
        let key = Key::random();
        make_before(&path, &key, AI_TABLES);
        let db = open(&path, &key).unwrap();
        assert_eq!(schema_version(&db).unwrap(), MIGRATIONS.len());
        let name: String =
            db.query_row("SELECT name FROM customer WHERE id = 'c'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Ada Lark");
        let schema = |db: &Connection| -> (i64, String) {
            db.query_row(
                "SELECT count(*) FILTER (WHERE type = 'table'), group_concat(sql, ';')
                 FROM (SELECT type, sql FROM sqlite_schema WHERE name LIKE 'ai!_%' ESCAPE '!' ORDER BY name)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        let before = schema(&db);
        assert_eq!(
            before.0, 14,
            "ten synced tables, the plan's and the comparisons' among them, and four that stay on the device"
        );
        db.execute_batch(AI_TABLES).unwrap();
        db.execute_batch(AI_TABLES).unwrap();
        assert_eq!(schema(&db), before);
        close(db).unwrap();
    }

    #[test]
    fn a_later_migration_that_fails_takes_the_earlier_ones_back() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, &MIGRATIONS[..1]).unwrap();
        let steps = [MIGRATIONS[0], "CREATE TABLE first (id INTEGER);", "CREATE TABLE first (id INTEGER);"];
        assert!(migrate(&mut db, &steps).is_err());
        assert_eq!(schema_version(&db).unwrap(), 1);
        assert_eq!(text(&db, "SELECT CAST(count(*) AS TEXT) FROM sqlite_schema WHERE name = 'first'"), "0");
    }

    #[test]
    fn deleted_content_is_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let db = filled(&dir.path().join("v.db"), &Key::random());
        let on: i64 = db.query_row("PRAGMA secure_delete", [], |r| r.get(0)).unwrap();
        assert_eq!(on, 1);
    }

    #[test]
    fn a_migration_keeps_one_checked_copy_for_7_days() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.db");
        let key = Key::random();
        // A vault from before the last migration.
        let mut db = connect(&path, &key, OpenFlags::SQLITE_OPEN_CREATE).unwrap();
        configure(&db).unwrap();
        let before = MIGRATIONS.len() - 1;
        migrate(&mut db, &MIGRATIONS[..before]).unwrap();
        db.execute("INSERT INTO setting VALUES ('a', ?1)", [SECRET]).unwrap();
        close(db).unwrap();
        fs::write(dir.path().join("records.pre.tmp"), b"cut off").unwrap();
        let db = open(&path, &key).unwrap();
        assert!(!dir.path().join("records.pre.tmp").exists());
        assert_eq!(schema_version(&db).unwrap(), MIGRATIONS.len());
        db.execute("UPDATE setting SET value = 'newer'", []).unwrap();
        close(db).unwrap();
        let one = || <[Snapshot; 1]>::try_from(snapshots(dir.path())).unwrap()[0].clone();
        let kept = one();
        assert!(!kept.replaced);
        assert_eq!(schema_version(&inspect(&kept.path, &key).unwrap()).unwrap(), before);
        assert_eq!(fs::metadata(&kept.path).unwrap().permissions().mode() & 0o777, 0o600);
        let bytes = fs::read(&kept.path).unwrap();
        assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
        // An open that migrates nothing leaves it alone.
        close(open(&path, &key).unwrap()).unwrap();
        assert_eq!(one().path, kept.path);
        // Going back brings the old value, and the replaced records are kept.
        let value = |path: &Path| -> String {
            let db = inspect(path, &key).unwrap();
            db.query_row("SELECT value FROM setting WHERE name = 'a'", [], |r| r.get(0)).unwrap()
        };
        swap_snapshot(&path, &prepare_snapshot(&path, &key, &kept).unwrap()).unwrap();
        let newer = one();
        assert!(newer.replaced);
        assert_eq!((value(&path), value(&newer.path)), (SECRET.into(), "newer".into()));
        // Migrating again makes its own copy and does not touch the replaced records.
        close(open(&path, &key).unwrap()).unwrap();
        let both = snapshots(dir.path());
        assert_eq!(both.len(), 2);
        assert_ne!(both[0].at, both[1].at);
        assert_eq!((value(&path), value(&newer.path)), (SECRET.into(), "newer".into()));
        // A damaged copy is refused and changes nothing.
        let mut bytes = fs::read(&newer.path).unwrap();
        let last = bytes.len() - 200;
        bytes[last] ^= 1;
        fs::write(&newer.path, bytes).unwrap();
        assert_eq!(prepare_snapshot(&path, &key, &newer), Err(AppError::Damaged));
        assert_eq!(value(&path), SECRET);
        // Within one second the newer copy can take a later time than the one made after it.
        let first = both.iter().map(|s| s.at).min().unwrap();
        drop_old_snapshots(dir.path(), first + SNAPSHOT_SECONDS - 1);
        assert_eq!(snapshots(dir.path()).len(), 2);
        drop_old_snapshots(dir.path(), now() + SNAPSHOT_SECONDS + 9);
        assert!(snapshots(dir.path()).is_empty());
        assert!(path.exists());
    }

    #[test]
    fn no_copy_means_no_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.db");
        let key = Key::random();
        let mut db = connect(&path, &key, OpenFlags::SQLITE_OPEN_CREATE).unwrap();
        configure(&db).unwrap();
        migrate(&mut db, &MIGRATIONS[..1]).unwrap();
        close(db).unwrap();
        // An unpacked backup is a copy already, so it needs none.
        fs::copy(&path, dir.path().join("copy.db")).unwrap();
        close(open_copy(&dir.path().join("copy.db"), &key).unwrap()).unwrap();
        assert!(snapshots(dir.path()).is_empty());
        // A folder in the way makes the copy fail.
        fs::create_dir(dir.path().join("records.pre.tmp")).unwrap();
        assert!(open(&path, &key).is_err());
        assert_eq!(schema_version(&inspect(&path, &key).unwrap()).unwrap(), 1);
    }

    #[test]
    fn a_vault_from_an_ios_test_build_gets_the_stand_ins_it_missed() {
        assert_eq!(MIGRATIONS[STAND_INS_AT], crate::records::plan_types::STAND_INS);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.db");
        let key = Key::random();
        let mut db = connect(&path, &key, OpenFlags::SQLITE_OPEN_CREATE).unwrap();
        configure(&db).unwrap();
        // The order those builds had: everything but the stand-ins.
        let old: Vec<&str> =
            MIGRATIONS.iter().enumerate().filter(|(i, _)| *i != STAND_INS_AT).map(|(_, m)| *m).collect();
        migrate(&mut db, &old).unwrap();
        assert_eq!(schema_version(&db).unwrap(), MIGRATIONS.len() - 1);
        close(db).unwrap();
        let db = open(&path, &key).unwrap();
        assert_eq!(schema_version(&db).unwrap(), MIGRATIONS.len());
        db.execute("UPDATE plan_type SET stand_in_commission = 1, stand_in_residual = 2", []).unwrap();
        close(db).unwrap();
        // A Mac vault from beta 6 stopped right after the stand-ins and takes the sync entries as usual.
        let path = dir.path().join("mac.db");
        let mut db = connect(&path, &key, OpenFlags::SQLITE_OPEN_CREATE).unwrap();
        configure(&db).unwrap();
        migrate(&mut db, &MIGRATIONS[..=STAND_INS_AT]).unwrap();
        close(db).unwrap();
        let db = open(&path, &key).unwrap();
        assert_eq!(schema_version(&db).unwrap(), MIGRATIONS.len());
        close(db).unwrap();
    }

    #[test]
    fn failed_migration_rolls_back_and_newer_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let key = Key::random();
        let mut db = create(&dir.path().join("v.db"), &key).unwrap();
        let mut broken = MIGRATIONS.to_vec();
        broken.push("CREATE TABLE half (id INTEGER); CREATE TABLE half (id INTEGER);");
        assert!(migrate(&mut db, &broken).is_err());
        let tables: i64 =
            db.query_row("SELECT count(*) FROM sqlite_schema WHERE name = 'half'", [], |r| r.get(0)).unwrap();
        assert_eq!(tables, 0);
        db.pragma_update(None, "user_version", 99).unwrap();
        assert_eq!(migrate(&mut db, MIGRATIONS), Err(AppError::NewerVersion));
    }

    #[test]
    fn a_vault_from_a_build_with_the_importer_opens_and_loses_its_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.db");
        let key = Key::random();
        let mut db = connect(&path, &key, OpenFlags::SQLITE_OPEN_CREATE).unwrap();
        configure(&db).unwrap();
        migrate(&mut db, &MIGRATIONS[..5]).unwrap();
        db.execute_batch(
            "ALTER TABLE customer ADD COLUMN imported TEXT;
             ALTER TABLE customer ADD COLUMN source_id TEXT;
             CREATE TABLE import_run (id TEXT PRIMARY KEY) STRICT;
             CREATE TABLE import_record (tbl TEXT NOT NULL, record_id TEXT NOT NULL, body TEXT NOT NULL) STRICT;
             CREATE TRIGGER import_forget_customer AFTER DELETE ON customer BEGIN
                UPDATE import_record SET body = '' WHERE tbl = 'customer' AND record_id = OLD.id; END;
             INSERT INTO customer (id, name, had_in_force, source_id, version, created_at, updated_at)
                VALUES ('a', 'Ann', 2, 's', 1, 0, 0), ('b', 'Bo', 1, NULL, 1, 0, 0);
             PRAGMA user_version = 6;",
        )
        .unwrap();
        close(db).unwrap();
        let db = open(&path, &key).unwrap();
        assert_eq!(schema_version(&db).unwrap(), MIGRATIONS.len());
        assert_eq!(
            text(
                &db,
                "SELECT CAST(count(*) AS TEXT) FROM sqlite_schema WHERE name LIKE 'import!_%' ESCAPE '!'"
            ),
            "0"
        );
        assert_eq!(text(&db, "SELECT group_concat(id || had_in_force, ' ') FROM customer"), "a0 b1");
        db.execute("DELETE FROM customer", []).unwrap();
        close(db).unwrap();
        assert_eq!(snapshots(dir.path()).len(), 1);
    }

    /// A database as it was before type names became reusable, with one record on each type.
    fn before_reusable_names() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        migrate(&mut db, &MIGRATIONS[..4]).unwrap();
        db.execute_batch(
            "INSERT INTO plan_type (id, name, description, active, version, created_at, updated_at, deleted_at, deleted_batch)
                VALUES ('old', 'Dental', 'd', 0, 3, 1, 2, 9, 'b');
             INSERT INTO activity_type (id, name, icon, color, version, created_at, updated_at)
                VALUES ('mine', 'Text', 'message', 'peach', 5, 6, 7);
             INSERT INTO customer (id, name, version, created_at, updated_at) VALUES ('c', 'Ann', 1, 0, 0);
             INSERT INTO customer_interest (id, customer_id, plan_type_id, version, created_at, updated_at)
                VALUES ('i', 'c', 'pt-drug', 1, 0, 0);
             INSERT INTO plan (id, name, plan_type_id, carrier, version, created_at, updated_at)
                VALUES ('p', 'P', 'pt-drug', 'C', 1, 0, 0);
             INSERT INTO activity (id, type_id, date, version, created_at, updated_at)
                VALUES ('a', 'mine', '2026-01-01', 1, 0, 0);",
        )
        .unwrap();
        db
    }

    fn text(db: &Connection, sql: &str) -> String {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn reusable_names_keep_every_row_and_foreign_key() {
        let mut db = before_reusable_names();
        let dump = "SELECT (SELECT group_concat(concat_ws('|', id, name, description, active, version, created_at, updated_at,
                deleted_at, deleted_batch)) FROM (SELECT * FROM plan_type ORDER BY id))
            || (SELECT group_concat(concat_ws('|', id, name, description, icon, color, active, version, created_at,
                updated_at, deleted_at, deleted_batch)) FROM (SELECT * FROM activity_type ORDER BY id))";
        let before = text(&db, dump);
        let columns =
            "SELECT group_concat(p.name || p.type || p.\"notnull\" || coalesce(p.dflt_value, '') || p.pk)
            FROM pragma_table_info('plan_type') p";
        let shape = text(&db, columns);
        migrate(&mut db, &MIGRATIONS[..5]).unwrap();
        assert_eq!(text(&db, dump), before);
        assert_eq!(text(&db, columns), shape);
        let on: i64 = db.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(on, 1);
        assert!(db.prepare("PRAGMA foreign_key_check").unwrap().query([]).unwrap().next().unwrap().is_none());
        // The keys still point at the new tables.
        for (table, id) in [("plan_type", "pt-drug"), ("activity_type", "mine")] {
            assert!(db.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id]).is_err(), "{table}");
        }
        assert!(db.execute("UPDATE plan SET plan_type_id = 'nope'", []).is_err());
        assert!(
            db.execute("UPDATE plan_type SET active = 'x' WHERE id = 'old'", []).is_err(),
            "still strict"
        );
        // A trashed name is free, and a live one is not.
        let add =
            "INSERT INTO plan_type (id, name, version, created_at, updated_at) VALUES (?1, ?2, 1, 0, 0)";
        db.execute(add, ["new", "dental"]).unwrap();
        assert!(db.execute(add, ["other", "DENTAL"]).is_err());
    }

    #[test]
    fn an_older_vault_keeps_its_plan_data_when_cms_figure_tables_arrive() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        let before = MIGRATIONS.iter().position(|m| *m == crate::records::cms::files::MIGRATION).unwrap();
        migrate(&mut db, &MIGRATIONS[..before]).unwrap();
        db.execute_batch(
            "INSERT INTO cms_dataset VALUES (2027, 'plans.csv, areas.csv', 'October', 100);
             INSERT INTO cms_plan VALUES (2027, 'H0001', '001', '000', 'Example Gold', 'Example Health', 'advantage', 1200);
             INSERT INTO cms_area VALUES (2027, 'H0001', '001', '000', '39165');",
        )
        .unwrap();
        let dump = "SELECT (SELECT group_concat(concat_ws('|', plan_year, source, release, imported_at)) FROM cms_dataset)
            || (SELECT group_concat(concat_ws('|', contract, plan, segment, name, carrier, kind, premium)) FROM cms_plan)
            || (SELECT group_concat(county_fips) FROM cms_area)";
        let old = text(&db, dump);
        migrate(&mut db, MIGRATIONS).unwrap();
        assert_eq!(text(&db, dump), old);
        assert_eq!(text(&db, "SELECT origin || files || pbp FROM cms_dataset"), "csv[]0");
        assert_eq!(
            text(&db, "SELECT value FROM setting WHERE name = 'cms_download'"),
            "0",
            "the download is off"
        );
        for table in ["cms_plan_detail", "cms_figure"] {
            assert_eq!(text(&db, &format!("SELECT CAST(count(*) AS TEXT) FROM {table}")), "0");
        }
        db.execute("DELETE FROM cms_dataset", []).unwrap();
        assert_eq!(text(&db, "SELECT CAST(count(*) AS TEXT) FROM cms_plan"), "0");
    }

    #[test]
    fn a_migration_that_breaks_a_key_rolls_back_and_keys_stay_on() {
        let mut db = before_reusable_names();
        let mut broken = MIGRATIONS[..4].to_vec();
        broken.push("DELETE FROM activity_type WHERE id = 'mine';");
        assert_eq!(migrate(&mut db, &broken), Err(AppError::Storage));
        assert_eq!(text(&db, "SELECT name FROM activity_type WHERE id = 'mine'"), "Text");
        assert!(db.execute("DELETE FROM activity_type WHERE id = 'mine'", []).is_err());
        assert_eq!(schema_version(&db).unwrap(), 4);
    }
}
