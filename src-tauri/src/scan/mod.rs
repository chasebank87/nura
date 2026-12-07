//! Turns paper printouts into customers that the user checks. Pages and text stay encrypted, and nothing
//! is added before the user approves it.

mod accept;
pub mod commands;
mod fields;
mod fill;
mod grid;
mod ink;
mod layout;
mod paper;
mod people;
mod pieces;
#[cfg(test)]
mod print;
#[cfg(test)]
mod print_random;
#[cfg(test)]
mod print_screen;
mod records;
mod secret;
mod sheet;
#[cfg(test)]
pub(crate) mod tests;
mod vision;

use std::{
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::{
    app::{LongWork, Shared},
    error::{AppError, Reason, Result, invalid},
    vault::{
        Vault,
        attempts::now,
        store::{HOLD, Store},
    },
};
use layout::Manual;

pub const MIGRATION: &str = "
CREATE TABLE scan (
    id TEXT PRIMARY KEY, started_at INTEGER NOT NULL, confirmed_at INTEGER NOT NULL,
    left_out TEXT NOT NULL DEFAULT '[]', unclear TEXT NOT NULL DEFAULT '[]'
) STRICT;
CREATE TABLE scan_page (
    id TEXT PRIMARY KEY, scan_id TEXT NOT NULL REFERENCES scan (id) ON DELETE CASCADE, position INTEGER NOT NULL,
    name TEXT NOT NULL, source_hash TEXT NOT NULL, text_hash TEXT, file TEXT NOT NULL, wrapped BLOB NOT NULL,
    size INTEGER NOT NULL, width INTEGER, height INTEGER, turn INTEGER NOT NULL DEFAULT 0,
    auto INTEGER NOT NULL DEFAULT 1, state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'read', 'unread')),
    words TEXT, manual TEXT
) STRICT;
CREATE TABLE scan_group (
    signature TEXT PRIMARY KEY, scan_id TEXT NOT NULL REFERENCES scan (id) ON DELETE CASCADE, position INTEGER NOT NULL,
    kind TEXT NOT NULL, headings TEXT NOT NULL, secret TEXT NOT NULL, mapping TEXT NOT NULL,
    remembered INTEGER NOT NULL DEFAULT 0, confirmed INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE scan_record (
    id TEXT PRIMARY KEY, scan_id TEXT NOT NULL REFERENCES scan (id) ON DELETE CASCADE, signature TEXT NOT NULL,
    position INTEGER NOT NULL, key TEXT NOT NULL, fingerprint TEXT NOT NULL, cells TEXT NOT NULL, doubts TEXT NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0, edits TEXT NOT NULL DEFAULT '{}', checked TEXT NOT NULL DEFAULT '[]',
    state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'approved', 'skipped', 'added', 'updated')),
    action TEXT CHECK (action IN ('add', 'update')), target TEXT, target_version INTEGER,
    fields TEXT NOT NULL DEFAULT '[]', batch TEXT
) STRICT;
CREATE TABLE scan_layout (signature TEXT PRIMARY KEY, mapping TEXT NOT NULL, used_at INTEGER NOT NULL) STRICT;
CREATE TABLE scan_seen (hash TEXT PRIMARY KEY, at INTEGER NOT NULL) STRICT;";

/// Printed lines, what their layout says once for all of them, and how lines belong to people.
pub const LINES: &str = "
ALTER TABLE scan_page ADD COLUMN lines TEXT;
ALTER TABLE scan_page ADD COLUMN columns TEXT;
ALTER TABLE scan_page ADD COLUMN fits INTEGER NOT NULL DEFAULT 0;
ALTER TABLE scan_group ADD COLUMN extra TEXT NOT NULL DEFAULT '{}';
ALTER TABLE scan_layout ADD COLUMN extra TEXT NOT NULL DEFAULT '{}';
ALTER TABLE scan_record ADD COLUMN person TEXT;
ALTER TABLE scan_record ADD COLUMN policy TEXT NOT NULL DEFAULT '{}';
ALTER TABLE scan_record ADD COLUMN policy_done TEXT;
CREATE TABLE scan_line (
    id TEXT PRIMARY KEY, page_id TEXT NOT NULL REFERENCES scan_page (id) ON DELETE CASCADE, position INTEGER NOT NULL,
    spot TEXT NOT NULL, state TEXT NOT NULL CHECK (state IN ('record', 'left', 'unclear', 'unread')),
    decision TEXT CHECK (decision IN ('dismissed', 'typed'))
) STRICT;";

/// A scan either adds new customers or fills what customers already in Nura are missing. Fill scans keep
/// Medicare match tags of hidden values beside the words, and say how each person was matched.
pub const FILL: &str = "
ALTER TABLE scan ADD COLUMN mode TEXT NOT NULL DEFAULT 'add' CHECK (mode IN ('add', 'fill'));
ALTER TABLE scan_page ADD COLUMN tags TEXT;
ALTER TABLE scan_record ADD COLUMN how TEXT CHECK (how IN ('auto', 'confirmed'));";

/// What a scan is for.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Adds the people on the pages as new customers.
    Add,
    /// Fills only the empty fields of customers who are in Nura already.
    Fill,
}

impl Mode {
    fn parse(text: Option<&str>) -> Result<Self> {
        match text {
            None | Some("add") => Ok(Self::Add),
            Some("fill") => Ok(Self::Fill),
            Some(_) => invalid("mode", Reason::NotAllowed),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Fill => "fill",
        }
    }
}

/// The mode of the scan in progress.
fn mode(db: &Connection) -> Result<Option<Mode>> {
    let text: Option<String> = db.query_row("SELECT mode FROM scan", [], |r| r.get(0)).optional()?;
    text.map(|t| Mode::parse(Some(&t))).transpose()
}

/// Refuses a step of one mode in a scan of the other.
fn only(db: &Connection, wanted: Mode) -> Result<()> {
    match mode(db)? {
        None => Err(AppError::NotFound),
        Some(found) if found == wanted => Ok(()),
        Some(_) => invalid("mode", Reason::NotAllowed),
    }
}

/// The steps that add customers refuse a fill scan.
fn not_fill(db: &Connection) -> Result<()> {
    if mode(db)? == Some(Mode::Fill) { invalid("mode", Reason::NotAllowed) } else { Ok(()) }
}

const MAX_PAGES: usize = 200;
const MAX_RECORDS: usize = 10_000;
const MAX_FILE: u64 = 100_000_000;

struct Progress {
    running: AtomicBool,
    stop: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

static PROGRESS: Progress = Progress {
    running: AtomicBool::new(false),
    stop: AtomicBool::new(false),
    done: AtomicU64::new(0),
    total: AtomicU64::new(0),
};

fn step(done: usize, total: usize) {
    PROGRESS.done.store(done as u64, Ordering::Relaxed);
    PROGRESS.total.store(total as u64, Ordering::Relaxed);
}

/// Only one scan step runs at a time.
struct Turn;

impl Turn {
    fn take() -> Result<Self> {
        if PROGRESS.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::Busy);
        }
        PROGRESS.stop.store(false, Ordering::SeqCst);
        vision::halt(false);
        step(0, 0);
        Ok(Self)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        PROGRESS.running.store(false, Ordering::SeqCst);
    }
}

/// Stops reading and drops pages from a device. Call it on every lock and on quit.
pub fn on_lock() {
    PROGRESS.stop.store(true, Ordering::SeqCst);
    vision::halt(true);
    vision::devices_run(false);
}

fn alive(shared: &Shared, epoch: u64) -> impl Fn() -> bool {
    move || shared.epoch.load(Ordering::SeqCst) == epoch
}

fn check(shared: &Shared, epoch: u64) -> Result<()> {
    if alive(shared, epoch)() { Ok(()) } else { Err(AppError::Locked) }
}

/// Page pictures are in a folder of their own, because no document lists them.
fn pictures(vault: &mut Vault) -> Result<Store> {
    Ok(vault.workspace()?.1.nested("scan"))
}

/// The scan in progress as `app_status(scan)` reads it: page and record counts only. No heading, cell or
/// image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totals {
    pub started: bool,
    pub running: bool,
    pub pages: usize,
    pub read: usize,
    pub unread: usize,
    pub waiting: usize,
    /// Printed lines on pages whose records weren't found yet.
    pub unclear: usize,
    pub found: usize,
    pub open: usize,
    pub approved: usize,
    pub skipped: usize,
    pub added: usize,
    pub people: usize,
    pub policies_added: usize,
    pub policies_updated: usize,
}

pub fn totals(db: &Connection) -> Result<Totals> {
    let running = PROGRESS.running.load(Ordering::SeqCst);
    if current(db)?.is_none() {
        return Ok(Totals { running, ..Totals::default() });
    }
    let t = accept::totals(db)?;
    Ok(Totals {
        started: true,
        running,
        pages: t.pages,
        read: t.read,
        unread: t.unread,
        waiting: t.waiting,
        unclear: t.lines.unclear,
        found: t.found,
        open: t.open,
        approved: t.approved,
        skipped: t.skipped,
        added: t.added,
        people: t.people,
        policies_added: t.policies_added,
        policies_updated: t.policies_updated,
    })
}

/// The scan in progress.
fn current(db: &Connection) -> Result<Option<String>> {
    Ok(db.query_row("SELECT id FROM scan", [], |r| r.get(0)).optional()?)
}

fn require(db: &Connection) -> Result<String> {
    current(db)?.ok_or(AppError::NotFound)
}

fn json<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| AppError::Storage)
}

fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|_| AppError::Damaged)
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Removes pictures that no page uses, such as those of a step that was cut off.
fn tidy(vault: &mut Vault) -> Result<()> {
    // After going back to older records, newer files must stay.
    if PROGRESS.running.load(Ordering::SeqCst) || vault.dir().join(HOLD).exists() {
        return Ok(());
    }
    let files: Vec<String> = vault
        .require_open()?
        .prepare("SELECT file FROM scan_page")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    pictures(vault)?.keep_only(&files)
}

/// Starts a scan. The user says first that they may keep what is on the pages. A scan of the other mode has to
/// be finished or discarded first, unless it has no pages yet: then it becomes a scan of the mode wanted.
fn start(db: &Connection, confirmed: bool, wanted: Mode) -> Result<()> {
    if !confirmed {
        return invalid("confirmed", Reason::Required);
    }
    match mode(db)? {
        None => {
            db.execute(
                "INSERT INTO scan (id, started_at, confirmed_at, mode) VALUES (?1, ?2, ?2, ?3)",
                params![uuid::Uuid::new_v4().to_string(), now() as i64, wanted.name()],
            )?;
            Ok(())
        }
        Some(found) if found == wanted => Ok(()),
        Some(_) if db.query_row("SELECT count(*) FROM scan_page", [], |r| r.get::<_, i64>(0))? == 0 => {
            db.execute("UPDATE scan SET mode = ?1", [wanted.name()])?;
            Ok(())
        }
        Some(_) => Err(AppError::Conflict),
    }
}

/// Reads a whole file that the user chose. The file itself is never changed.
fn load(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let refused = |_| AppError::Invalid { field: "file", reason: Reason::NotAllowed };
    let file = std::fs::File::open(path).map_err(refused)?;
    let meta = file.metadata().map_err(refused)?;
    if !meta.is_file() {
        return invalid("file", Reason::NotAllowed);
    }
    if meta.len() > MAX_FILE {
        return invalid("file", Reason::TooLong);
    }
    let mut out = Zeroizing::new(vec![]);
    // The file can grow while it is read.
    file.take(MAX_FILE + 1).read_to_end(&mut out).map_err(refused)?;
    if out.len() as u64 > MAX_FILE { invalid("file", Reason::TooLong) } else { Ok(out) }
}

struct NewPage {
    file: String,
    wrapped: Vec<u8>,
    size: u64,
    source: String,
}

/// Adds every page of one file, or none of them.
fn add(shared: &Shared, epoch: u64, name: &str, bytes: &[u8]) -> Result<usize> {
    let (store, before) = {
        let mut vault = shared.vault();
        let scan = require(vault.require_open()?)?;
        let before: i64 = vault.require_open()?.query_row(
            "SELECT count(*) FROM scan_page WHERE scan_id = ?1",
            [&scan],
            |r| r.get(0),
        )?;
        (pictures(&mut vault)?, before as usize)
    };
    let file = vision::File::open(bytes)?;
    if before + file.pages > MAX_PAGES {
        return invalid("pages", Reason::TooLong);
    }
    let whole = hash(bytes);
    let mut made: Vec<NewPage> = vec![];
    let done = (|| {
        for index in 0..file.pages {
            check(shared, epoch)?;
            if PROGRESS.stop.load(Ordering::SeqCst) {
                return Err(AppError::TouchCancelled);
            }
            step(index, file.pages);
            let picture = file.page(index)?;
            let staged = store.stage_from(&picture[..], &alive(shared, epoch))?;
            store.publish(&[&staged])?;
            made.push(NewPage {
                file: staged.file.clone(),
                wrapped: staged.wrapped.clone(),
                size: staged.size,
                source: format!("{whole}:{index}"),
            });
        }
        let mut vault = shared.vault();
        check(shared, epoch)?;
        let db = vault.require_open_mut()?;
        let scan = require(db)?;
        let tx = db.transaction()?;
        let mut position: i64 =
            tx.query_row("SELECT coalesce(max(position), 0) FROM scan_page", [], |r| r.get(0))?;
        for (index, page) in made.iter().enumerate() {
            position += 1;
            let name = if made.len() > 1 { format!("{name}, page {}", index + 1) } else { name.to_owned() };
            tx.execute(
                "INSERT INTO scan_page (id, scan_id, position, name, source_hash, file, wrapped, size)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    uuid::Uuid::new_v4().to_string(),
                    scan,
                    position,
                    name,
                    page.source,
                    page.file,
                    page.wrapped,
                    page.size as i64
                ],
            )?;
        }
        Ok(tx.commit()?)
    })();
    if let Err(error) = done {
        for page in &made {
            let _ = store.discard(&page.file);
        }
        return Err(error);
    }
    Ok(made.len())
}

struct Picture {
    id: String,
    file: String,
    wrapped: Vec<u8>,
    size: u64,
    turn: i32,
    auto: bool,
}

fn picture(db: &Connection, condition: &str, params: impl rusqlite::Params) -> Result<Option<Picture>> {
    let sql = format!(
        "SELECT id, file, wrapped, size, turn, auto FROM scan_page WHERE {condition} ORDER BY position LIMIT 1"
    );
    Ok(db
        .query_row(&sql, params, |r| {
            Ok(Picture {
                id: r.get(0)?,
                file: r.get(1)?,
                wrapped: r.get(2)?,
                size: r.get::<_, i64>(3)? as u64,
                turn: r.get(4)?,
                auto: r.get(5)?,
            })
        })
        .optional()?)
}

/// Reads every waiting page, then finds the records. Stopping keeps what was read.
fn read(shared: &Shared, epoch: u64) -> Result<()> {
    let _turn = Turn::take()?;
    let _work = LongWork::begin();
    let count = |condition: &str| -> Result<usize> {
        let sql = format!("SELECT count(*) FROM scan_page WHERE {condition}");
        Ok(shared.vault().require_open()?.query_row(&sql, [], |r| r.get::<_, i64>(0))? as usize)
    };
    let total = count("state = 'waiting'")?;
    // A fill scan matches people by their Medicare ID without keeping it, through the vault's match tag.
    let sealer = {
        let vault = shared.vault();
        match mode(vault.require_open()?)? {
            Some(Mode::Fill) => Some(vault.sealer()?),
            _ => None,
        }
    };
    for done in 0..total {
        step(done, total);
        check(shared, epoch)?;
        if PROGRESS.stop.load(Ordering::SeqCst) {
            break;
        }
        let (next, store) = {
            let mut vault = shared.vault();
            (picture(vault.require_open()?, "state = 'waiting'", [])?, pictures(&mut vault)?)
        };
        let Some(page) = next else { break };
        let image = match store.read(&page.file, &page.wrapped, page.size, &alive(shared, epoch)) {
            Ok(image) => Zeroizing::new(image),
            // A picture can be missing after a restore. The other pages are still read.
            Err(AppError::Damaged) => {
                let vault = &mut shared.vault();
                check(shared, epoch)?;
                vault.require_open()?.execute(
                    "UPDATE scan_page SET state = 'unread', words = '[]' WHERE id = ?1",
                    [&page.id],
                )?;
                continue;
            }
            Err(error) => return Err(error),
        };
        let seen = vision::read(&image, page.turn, page.auto).and_then(|text| {
            check(shared, epoch)?;
            let merged = look(text.picture.as_deref().map_or(&image[..], |p| &p[..]), &text)?;
            Ok((text, merged))
        });
        check(shared, epoch)?;
        let (text, merged) = match seen {
            Ok(seen) => seen,
            // The page waits, and is read from the start the next time.
            Err(_) if PROGRESS.stop.load(Ordering::SeqCst) => break,
            Err(error) => return Err(error),
        };
        drop(image);
        check(shared, epoch)?;
        let staged = match &text.picture {
            Some(straight) => {
                let staged = store.stage_from(&straight[..], &alive(shared, epoch))?;
                store.publish(&[&staged])?;
                Some(staged)
            }
            None => None,
        };
        let saved: Result<()> = (|| {
            let mut vault = shared.vault();
            check(shared, epoch)?;
            // The text and the picture it belongs to change together.
            let tx = vault.require_open_mut()?.transaction()?;
            save_text(&tx, &page, merged, (text.width, text.height), sealer.as_ref())?;
            if let Some(staged) = &staged {
                tx.execute(
                    "UPDATE scan_page SET file = ?2, wrapped = ?3, size = ?4 WHERE id = ?1",
                    params![page.id, staged.file, staged.wrapped, staged.size as i64],
                )?;
            }
            Ok(tx.commit()?)
        })();
        match (&saved, &staged) {
            (Ok(()), Some(_)) => store.discard(&page.file)?,
            (Err(_), Some(staged)) => store.discard(&staged.file)?,
            _ => {}
        }
        saved?;
        step(done + 1, total);
    }
    let mut vault = shared.vault();
    check(shared, epoch)?;
    records::rebuild(vault.require_open_mut()?)
}

/// Puts the readings of a page together. Lines that are still unread are looked at once more, alone.
fn look(image: &[u8], text: &vision::Text) -> Result<pieces::Merged> {
    let height = f64::from(text.height) / f64::from(text.width.max(1));
    let inked = ink::lines(&text.gray);
    let merged = pieces::merge(&text.readings, inked.clone(), height);
    let missed = pieces::missed(&merged);
    if missed.is_empty() {
        return Ok(merged);
    }
    let mut readings = text.readings.clone();
    readings.extend(vision::again(image, &missed)?);
    Ok(pieces::merge(&readings, inked, height))
}

/// Keeps the text of a page, without any value that looks like a protected number. With a sealer, a Medicare ID
/// among those values leaves only its match tag and where it was printed.
fn save_text(
    db: &Connection,
    page: &Picture,
    merged: pieces::Merged,
    size: (u32, u32),
    sealer: Option<&crate::vault::seal::Sealer>,
) -> Result<()> {
    let mut words = merged.words;
    let found = secret::find(&layout::lines(&words));
    let mut tags = sealer.map(|s| fill::tags(&words, &found, s));
    secret::hide(&mut words, &found);
    // A misread number in a column or after a label that names one, before the first time it is stored.
    let mut alone =
        layout::Page { id: page.id.clone(), words, lines: merged.lines, ..layout::Page::default() };
    let named: Vec<usize> =
        layout::find(std::slice::from_ref(&alone)).secret.into_iter().map(|(_, i)| i).collect();
    if let (Some(tags), Some(sealer)) = (&mut tags, sealer) {
        tags.extend(fill::tags(&alone.words, &named, sealer));
    }
    secret::hide(&mut alone.words, &named);
    let tags = tags.map(|t| json(&t)).transpose()?;
    let words = alone.words;
    let all: String = words.iter().map(|w| layout::plain(&w.t)).collect();
    let state = if all.is_empty() { "unread" } else { "read" };
    let text_hash = (!all.is_empty()).then(|| hash(all.as_bytes()));
    db.execute(
        "UPDATE scan_page SET state = ?2, words = ?3, text_hash = ?4, width = ?5, height = ?6, turn = 0, manual = NULL,
            lines = ?7, columns = NULL, fits = 0, tags = ?8 WHERE id = ?1",
        params![page.id, state, json(&words)?, text_hash, size.0, size.1, json(&alone.lines)?, tags],
    )?;
    db.execute("DELETE FROM scan_line WHERE page_id = ?1", [&page.id])?;
    Ok(())
}

/// Turns a page clockwise and reads it again later.
fn turn(db: &Connection, page: &str) -> Result<()> {
    let changed = db.execute(
        "UPDATE scan_page SET turn = (turn + 90) % 360, auto = 0, state = 'waiting', words = NULL, text_hash = NULL,
            manual = NULL, lines = NULL, columns = NULL, fits = 0, tags = NULL WHERE id = ?1",
        [page],
    )?;
    db.execute("DELETE FROM scan_line WHERE page_id = ?1", [page])?;
    if changed == 0 { Err(AppError::NotFound) } else { Ok(()) }
}

/// Moves a page to a place, counted from 0.
fn move_page(db: &mut Connection, page: &str, to: usize) -> Result<()> {
    let mut ids: Vec<String> = db
        .prepare("SELECT id FROM scan_page ORDER BY position")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let from = ids.iter().position(|id| id == page).ok_or(AppError::NotFound)?;
    let id = ids.remove(from);
    ids.insert(to.min(ids.len()), id);
    let tx = db.transaction()?;
    for (position, id) in ids.iter().enumerate() {
        tx.execute("UPDATE scan_page SET position = ?2 WHERE id = ?1", params![id, position as i64 + 1])?;
    }
    tx.commit()?;
    Ok(())
}

/// Returns the picture that has to go.
fn remove_page(db: &Connection, page: &str) -> Result<String> {
    db.query_row("DELETE FROM scan_page WHERE id = ?1 RETURNING file", [page], |r| r.get(0))
        .optional()?
        .ok_or(AppError::NotFound)
}

fn set_manual(db: &mut Connection, pages: &[String], manual: Option<&Manual>) -> Result<()> {
    if let Some(manual) = manual {
        let real = |d: &f64| d.is_finite() && (0.0..=1.0).contains(d);
        if manual.dividers.len() > 40 || !manual.dividers.iter().all(real) {
            return invalid("dividers", Reason::Format);
        }
        if manual.starts.is_empty() {
            return invalid("starts", Reason::Required);
        }
    }
    let body = manual.map(json).transpose()?;
    for page in pages {
        db.execute("UPDATE scan_page SET manual = ?2 WHERE id = ?1 AND state = 'read'", params![page, body])?;
    }
    records::rebuild(db)
}

/// Removes the scan and everything that was read. What was already added stays.
fn forget(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM scan_record; DELETE FROM scan_group; DELETE FROM scan_line; DELETE FROM scan_page; DELETE FROM scan;",
    )?;
    Ok(())
}
