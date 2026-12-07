//! When backups run, which old ones go, and what the app knows about them.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{Kind, Made, Progress, Work, header_of, made_by, make};
use crate::{
    app::{LongWork, Shared},
    error::{AppError, Result},
    records::settings,
    vault::{Vault, attempts::now, crypto::Key},
};

pub const KEEP_DAILY: usize = 7;
pub const KEEP_WEEKLY: usize = 4;
const WARN_DAYS: u64 = 7;
/// How many backups the app remembers. The files themselves are not limited by this.
const REMEMBER: usize = 60;

pub static PROGRESS: Progress = Progress::new();

/// Only one backup, check or restore runs at a time.
pub struct Turn;

impl Turn {
    pub fn take() -> Result<Self> {
        if PROGRESS.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::Busy);
        }
        PROGRESS.done.store(0, Ordering::Relaxed);
        PROGRESS.total.store(0, Ordering::Relaxed);
        PROGRESS.pass.store(0, Ordering::Relaxed);
        Ok(Self)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        PROGRESS.running.store(false, Ordering::SeqCst);
    }
}

pub fn local(at: u64) -> DateTime<Local> {
    Local.timestamp_opt(at as i64, 0).single().unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Schedule {
    #[default]
    Off,
    Daily,
    Weekly,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Entry {
    pub id: String,
    pub at: u64,
    pub kind: Kind,
    pub path: PathBuf,
    pub size: u64,
    pub customers: u64,
    pub policies: u64,
    pub documents: u64,
    pub records: u64,
    pub missing_documents: u64,
    /// Documents whose content was already damaged in the vault.
    #[serde(default)]
    pub damaged_documents: u64,
    pub checked_at: u64,
    pub damaged: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Failure {
    pub at: u64,
    pub error: String,
    pub needed: Option<u64>,
}

fn load<T: for<'a> Deserialize<'a> + Default>(db: &Connection, name: &str) -> Result<T> {
    Ok(settings::get(db, name)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

fn store(db: &Connection, name: &str, value: &impl Serialize) -> Result<()> {
    settings::set(db, name, &serde_json::to_string(value).map_err(|_| AppError::Storage)?)
}

pub fn entries(db: &Connection) -> Result<Vec<Entry>> {
    load(db, "backup.log")
}

fn remember(db: &Connection, entry: Entry, pruned: &[PathBuf]) -> Result<()> {
    let mut log = entries(db)?;
    log.retain(|e| !pruned.contains(&e.path) && e.path != entry.path);
    log.insert(0, entry);
    log.truncate(REMEMBER);
    store(db, "backup.log", &log)?;
    settings::clear(db, "backup.failure")
}

pub fn schedule(db: &Connection) -> Result<Schedule> {
    load(db, "backup.schedule")
}

pub fn set_schedule(db: &Connection, schedule: Schedule) -> Result<()> {
    store(db, "backup.schedule", &schedule)
}

pub fn folder(db: &Connection) -> Result<Option<PathBuf>> {
    Ok(settings::get(db, "backup.folder")?.map(PathBuf::from))
}

pub fn set_folder(db: &Connection, folder: &Path) -> Result<()> {
    settings::set(db, "backup.folder", folder.to_str().ok_or(AppError::Storage)?)
}

/// The kind of scheduled backup that should run now. Dates are local.
/// The first one of each calendar week counts as that week's backup.
fn due(schedule: Schedule, log: &[Entry], today: NaiveDate) -> Option<Kind> {
    let dates = |kinds: &[Kind]| -> Vec<NaiveDate> {
        log.iter().filter(|e| kinds.contains(&e.kind)).map(|e| local(e.at).date_naive()).collect()
    };
    let weekly = dates(&[Kind::Weekly]);
    match schedule {
        Schedule::Off => None,
        Schedule::Weekly => {
            let last = weekly.iter().max();
            // A date in the future means the clock moved back.
            last.is_none_or(|last| (today - *last).num_days() >= 7 || *last > today).then_some(Kind::Weekly)
        }
        Schedule::Daily => {
            if dates(&[Kind::Daily, Kind::Weekly]).contains(&today) {
                return None;
            }
            let this_week = weekly.iter().any(|d| d.iso_week() == today.iso_week());
            Some(if this_week { Kind::Daily } else { Kind::Weekly })
        }
    }
}

/// Removes older scheduled backups of this vault. Manual backups and other vaults stay.
/// `kept` is the one that was just verified.
fn prune(folder: &Path, vault_id: &str, key: &Key, kept: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(u64, Kind, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "nurabackup"))
        .filter_map(|p| header_of(&p).ok().map(|h| (h.created_at, h.kind, p)))
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut removed = vec![];
    for (kind, keep) in [(Kind::Daily, KEEP_DAILY), (Kind::Weekly, KEEP_WEEKLY)] {
        let mine = found.iter().filter(|f| f.1 == kind && made_by(&f.2, vault_id, key));
        for (_, _, path) in mine.skip(keep) {
            if path != kept && fs::remove_file(path).is_ok() {
                removed.push(path.clone());
            }
        }
    }
    removed
}

fn entry(made: &Made, kind: Kind, at: u64) -> Entry {
    let count = |table: &str| made.manifest.counts.get(table).copied().unwrap_or(0);
    // Bookkeeping tables are not records.
    let hidden = [
        "change",
        "draft",
        "setting",
        "cms_plan",
        "cms_area",
        "cms_dataset",
        "scan",
        "scan_page",
        "scan_group",
        "scan_record",
        "scan_layout",
        "scan_seen",
    ];
    Entry {
        id: uuid::Uuid::new_v4().to_string(),
        at,
        kind,
        path: made.path.clone(),
        size: made.size,
        customers: count("customer"),
        policies: count("policy"),
        documents: count("document_version"),
        records: made
            .manifest
            .counts
            .iter()
            .filter(|(table, _)| !hidden.contains(&table.as_str()))
            .map(|(_, n)| n)
            .sum(),
        missing_documents: made.manifest.missing.len() as u64,
        damaged_documents: made.manifest.damaged.len() as u64,
        checked_at: at,
        damaged: false,
    }
}

/// Makes one backup. A lock at any time stops it. The vault stays usable while the file is written.
pub fn run(shared: &Shared, epoch: u64, kind: Kind, progress: &Progress) -> Result<()> {
    let at = now();
    let result = (|| {
        let (source, folder) = {
            let vault = shared.vault();
            let folder = folder(vault.require_open()?)?.ok_or(AppError::FolderMissing)?;
            if !folder.is_dir() {
                return Err(AppError::FolderMissing);
            }
            (vault.backup_source(kind, at)?, folder)
        };
        let work = Work { stop: &|| shared.epoch.load(Ordering::SeqCst) != epoch, progress };
        let made = make(&source, &folder, &work)?;
        // An older backup may hold the last good copy of a document.
        let whole = made.manifest.missing.is_empty() && made.manifest.damaged.is_empty();
        let pruned = match kind {
            Kind::Manual => vec![],
            _ if !whole => vec![],
            _ => prune(&folder, &source.header.keys.vault_id, &source.key, &made.path),
        };
        remember(shared.vault().require_open()?, entry(&made, kind, at), &pruned)
    })();
    if let Err(error) = result
        && error != AppError::Locked
    {
        note_failure(&shared.vault(), error, at);
    }
    result
}

fn note_failure(vault: &Vault, error: AppError, at: u64) {
    let Ok(db) = vault.require_open() else { return };
    let code = serde_json::to_value(error).ok();
    let text = code.as_ref().and_then(|v| v["code"].as_str()).unwrap_or("storage").to_owned();
    let needed = code.as_ref().and_then(|v| v["needed"].as_u64());
    let _ = store(db, "backup.failure", &Some(Failure { at, error: text, needed }));
}

/// Checks a remembered backup again and records the result.
pub fn recheck(shared: &Shared, epoch: u64, id: &str, progress: &Progress) -> Result<bool> {
    let (path, root, key) = {
        let vault = shared.vault();
        let open = vault.open.as_ref().ok_or(AppError::Locked)?;
        let found = entries(&open.db)?.into_iter().find(|e| e.id == id).ok_or(AppError::NotFound)?;
        (found.path, vault.root.clone(), open.key.clone())
    };
    if !path.exists() {
        return Err(AppError::FolderMissing);
    }
    let work = Work { stop: &|| shared.epoch.load(Ordering::SeqCst) != epoch, progress };
    let (damaged, documents) = match super::verify(&root, &path, &key, &work) {
        Ok(manifest) => (false, Some(manifest.damaged.len() as u64)),
        Err(AppError::Damaged) => (true, None),
        Err(error) => return Err(error),
    };
    let vault = shared.vault();
    let db = vault.require_open()?;
    let mut log = entries(db)?;
    for e in log.iter_mut().filter(|e| e.id == id) {
        e.damaged = damaged;
        e.damaged_documents = documents.unwrap_or(e.damaged_documents);
        e.checked_at = now();
    }
    store(db, "backup.log", &log)?;
    Ok(!damaged)
}

#[derive(Serialize, Debug)]
pub struct Listed {
    #[serde(flatten)]
    pub entry: Entry,
    pub name: String,
    pub available: bool,
}

#[derive(Serialize, PartialEq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    None,
    Never,
    Old,
    Failed,
    /// The newest backup holds a document that was already damaged in the vault.
    DamagedDocuments,
}

#[derive(Serialize, Debug)]
pub struct Status {
    pub schedule: Schedule,
    pub folder: Option<String>,
    pub folder_available: bool,
    pub last_verified: Option<u64>,
    pub failure: Option<Failure>,
    pub warning: Warning,
    pub running: bool,
    pub backups: Vec<Listed>,
}

pub fn status(db: &Connection, now: u64) -> Result<Status> {
    let log = entries(db)?;
    let folder = folder(db)?;
    let failure: Option<Failure> = load(db, "backup.failure")?;
    let last_verified = log.iter().filter(|e| !e.damaged).map(|e| e.at).max();
    // Built-in types come with every vault, so they are not the user's records.
    let has_records = crate::records::count(
        db,
        "SELECT (SELECT count(*) FROM customer) + (SELECT count(*) FROM plan) + (SELECT count(*) FROM policy)
         + (SELECT count(*) FROM event) + (SELECT count(*) FROM activity) + (SELECT count(*) FROM task)
         + (SELECT count(*) FROM document)",
        [],
    )? > 0;
    let warning = match last_verified {
        _ if failure.is_some() => Warning::Failed,
        None if has_records => Warning::Never,
        // A date in the future proves nothing about today.
        Some(at) if at > now || now - at > WARN_DAYS * 86_400 => Warning::Old,
        Some(_) if log.iter().find(|e| !e.damaged).is_some_and(|e| e.damaged_documents > 0) => {
            Warning::DamagedDocuments
        }
        _ => Warning::None,
    };
    Ok(Status {
        schedule: schedule(db)?,
        folder_available: folder.as_ref().is_some_and(|f| f.is_dir()),
        folder: folder.map(|f| f.to_string_lossy().into_owned()),
        last_verified,
        failure,
        warning,
        running: PROGRESS.running.load(Ordering::SeqCst),
        backups: log
            .into_iter()
            .map(|entry| Listed {
                name: entry.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                available: entry.path.exists(),
                entry,
            })
            .collect(),
    })
}

/// When the last automatic try happened, and in which unlocked session.
static TRIED: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
static CLEANED: Mutex<Option<Instant>> = Mutex::new(None);
const RETRY: Duration = Duration::from_secs(3600);

/// A failed run waits an hour. A new unlock tries again at once.
fn may_try(last: Option<(u64, Instant)>, epoch: u64) -> bool {
    last.is_none_or(|(session, at)| session != epoch || at.elapsed() >= RETRY)
}

/// Runs often while the app is open. Does nothing while the vault is locked.
pub fn tick(shared: &Arc<Shared>) {
    let epoch = shared.epoch.load(Ordering::SeqCst);
    let kind = {
        let mut vault = shared.vault();
        let Ok(db) = vault.require_open() else { return };
        let kind = match (schedule(db), entries(db)) {
            (Ok(schedule), Ok(log)) => due(schedule, &log, Local::now().date_naive()),
            _ => None,
        };
        let mut cleaned = CLEANED.lock().unwrap_or_else(|e| e.into_inner());
        if cleaned.is_none_or(|at| at.elapsed() >= RETRY) {
            *cleaned = Some(Instant::now());
            vault.clean_up();
        }
        kind
    };
    let Some(kind) = kind else { return };
    {
        let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
        if !may_try(*tried, epoch) {
            return;
        }
        *tried = Some((epoch, Instant::now()));
    }
    let Ok(turn) = Turn::take() else { return };
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let _turn = turn;
        let _ = run(&shared, epoch, kind, &PROGRESS);
    });
}

/// Runs a job the user asked for. Idle lock waits for it behind the progress page.
pub fn by_hand<T>(work: impl FnOnce(&Progress) -> Result<T>) -> Result<T> {
    let _turn = Turn::take()?;
    let _long = LongWork::begin();
    work(&PROGRESS)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use super::{
        super::tests::{GOOD, backed_up, filled},
        *,
    };

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn at(text: &str) -> u64 {
        let noon = day(text).and_hms_opt(12, 0, 0).unwrap();
        Local.from_local_datetime(&noon).unwrap().timestamp() as u64
    }

    fn logged(kind: Kind, date: &str) -> Entry {
        Entry {
            id: date.into(),
            at: at(date),
            kind,
            path: PathBuf::from(format!("/x/{date}")),
            size: 1,
            customers: 0,
            policies: 0,
            documents: 0,
            records: 0,
            missing_documents: 0,
            damaged_documents: 0,
            checked_at: 0,
            damaged: false,
        }
    }

    fn shared(vault: Vault) -> Shared {
        Shared {
            vault: Mutex::new(vault),
            activity: Mutex::new(Instant::now()),
            epoch: AtomicU64::new(0),
            window: AtomicU64::new(0),
        }
    }

    #[test]
    fn schedules_follow_local_days_and_catch_up() {
        let none: &[Entry] = &[];
        assert_eq!(due(Schedule::Off, none, day("2026-12-03")), None);
        assert_eq!(due(Schedule::Daily, none, day("2026-12-03")), Some(Kind::Weekly));
        assert_eq!(due(Schedule::Weekly, none, day("2026-12-03")), Some(Kind::Weekly));
        // 2026-11-30 is a Monday.
        let log = [logged(Kind::Weekly, "2026-11-30"), logged(Kind::Manual, "2026-12-03")];
        assert_eq!(due(Schedule::Daily, &log, day("2026-11-30")), None);
        assert_eq!(due(Schedule::Daily, &log, day("2026-12-01")), Some(Kind::Daily));
        // A manual backup does not replace a scheduled one.
        assert_eq!(due(Schedule::Daily, &log, day("2026-12-03")), Some(Kind::Daily));
        assert_eq!(due(Schedule::Daily, &log, day("2026-12-07")), Some(Kind::Weekly));
        assert_eq!(due(Schedule::Weekly, &log, day("2026-12-06")), None);
        assert_eq!(due(Schedule::Weekly, &log, day("2026-12-07")), Some(Kind::Weekly));
        // Weeks were missed while the app was locked, and one backup catches up.
        assert_eq!(due(Schedule::Weekly, &log, day("2027-02-01")), Some(Kind::Weekly));
        // After the clock moves back, the schedule does not stall.
        assert_eq!(due(Schedule::Weekly, &log, day("2026-01-01")), Some(Kind::Weekly));
        assert!(due(Schedule::Daily, &log, day("2026-01-01")).is_some());
    }

    #[test]
    fn a_failed_try_waits_but_a_new_unlock_does_not() {
        let now = Instant::now();
        assert!(may_try(None, 1));
        assert!(!may_try(Some((1, now)), 1));
        assert!(may_try(Some((1, now)), 2));
        if let Some(earlier) = now.checked_sub(RETRY) {
            assert!(may_try(Some((1, earlier)), 1));
        }
    }

    #[test]
    fn retention_keeps_7_daily_4_weekly_and_never_touches_others() {
        let (dir, vault) = filled();
        let folder = dir.path().join("out");
        let day = 86_400;
        let daily: Vec<_> =
            (0..9).map(|n| backed_up(dir.path(), &vault, Kind::Daily, (100 + n) * day).path).collect();
        let weekly: Vec<_> =
            (0..6).map(|n| backed_up(dir.path(), &vault, Kind::Weekly, (200 + n) * day).path).collect();
        let manual = backed_up(dir.path(), &vault, Kind::Manual, day).path;
        let (other_dir, other_vault) = filled();
        let foreign = backed_up(other_dir.path(), &other_vault, Kind::Daily, 2 * day).path;
        let foreign_here = folder.join("foreign.nurabackup");
        fs::copy(foreign, &foreign_here).unwrap();
        // A file that claims to be ours but was not sealed by our key.
        let forged = folder.join("forged.nurabackup");
        let mut bytes = fs::read(&daily[0]).unwrap();
        let end = bytes.len();
        bytes[end - 3 * super::super::CHUNK / 2] ^= 1;
        let header = 16 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        bytes[header + 5] ^= 1;
        fs::write(&forged, bytes).unwrap();

        let id = vault.load_keys().unwrap().vault_id;
        let key = vault.open.as_ref().unwrap().key.clone();
        let removed = prune(&folder, &id, &key, &weekly[5]);
        assert_eq!(removed.len(), 4);
        let there = |list: &[PathBuf]| list.iter().map(|p| p.exists()).collect::<Vec<_>>();
        assert_eq!(there(&daily), [false, false, true, true, true, true, true, true, true]);
        assert_eq!(there(&weekly), [false, false, true, true, true, true]);
        assert!(manual.exists() && foreign_here.exists() && forged.exists());
    }

    #[test]
    fn run_records_the_result_and_prunes_only_after_success() {
        let (dir, vault) = filled();
        let folder = dir.path().join("drive");
        let db = vault.require_open().unwrap();
        assert_eq!(status(db, 1).unwrap().warning, Warning::Never);
        set_folder(db, &folder).unwrap();
        set_schedule(db, Schedule::Daily).unwrap();
        let shared = shared(vault);
        let progress = Progress::new();
        // The drive is away.
        assert_eq!(run(&shared, 0, Kind::Daily, &progress), Err(AppError::FolderMissing));
        let before = status(shared.vault().require_open().unwrap(), now()).unwrap();
        assert_eq!((before.warning, before.folder_available), (Warning::Failed, false));
        assert_eq!(before.failure.unwrap().error, "folder_missing");
        fs::create_dir(&folder).unwrap();
        run(&shared, 0, Kind::Daily, &progress).unwrap();
        let after = status(shared.vault().require_open().unwrap(), now()).unwrap();
        assert_eq!((after.warning, after.failure), (Warning::None, None));
        assert_eq!((after.backups[0].entry.customers, after.backups[0].entry.documents), (1, 1));
        assert!(after.backups[0].available && after.backups[0].entry.size > 0);
        // It is away again. The last good backup still shows its age.
        fs::rename(&folder, dir.path().join("elsewhere")).unwrap();
        assert!(run(&shared, 0, Kind::Daily, &progress).is_err());
        let away = status(shared.vault().require_open().unwrap(), now()).unwrap();
        assert_eq!((away.last_verified, away.warning), (after.last_verified, Warning::Failed));
        assert!(!away.backups[0].available);
    }

    #[test]
    fn a_damaged_document_is_a_warning_and_keeps_every_older_backup() {
        let (dir, vault) = filled();
        let folder = dir.path().join("out");
        for n in 0..9 {
            backed_up(dir.path(), &vault, Kind::Daily, (100 + n) * 86_400);
        }
        set_folder(vault.require_open().unwrap(), &folder).unwrap();
        let path = vault.dir().join("files").join(super::super::tests::DOC);
        let whole = fs::read(&path).unwrap();
        let mut bytes = whole.clone();
        bytes[5000] ^= 1;
        fs::write(&path, bytes).unwrap();
        let shared = shared(vault);
        let count = || fs::read_dir(&folder).unwrap().count();
        run(&shared, 0, Kind::Daily, &Progress::new()).unwrap();
        assert_eq!(count(), 10);
        let seen = status(shared.vault().require_open().unwrap(), now()).unwrap();
        assert_eq!((seen.warning, seen.backups[0].entry.damaged_documents), (Warning::DamagedDocuments, 1));
        fs::write(&path, whole).unwrap();
        run(&shared, 0, Kind::Daily, &Progress::new()).unwrap();
        assert_eq!(count(), KEEP_DAILY);
        let seen = status(shared.vault().require_open().unwrap(), now()).unwrap();
        assert_eq!(seen.warning, Warning::None);
    }

    #[test]
    fn a_lock_stops_a_run_and_leaves_no_file() {
        let (dir, vault) = filled();
        let folder = dir.path().join("drive");
        fs::create_dir(&folder).unwrap();
        set_folder(vault.require_open().unwrap(), &folder).unwrap();
        let shared = shared(vault);
        shared.epoch.store(5, Ordering::SeqCst);
        assert_eq!(run(&shared, 4, Kind::Daily, &Progress::new()), Err(AppError::Locked));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        // Stopping is not a failure to report.
        assert_eq!(status(shared.vault().require_open().unwrap(), now()).unwrap().failure, None);
    }

    #[test]
    fn rechecking_names_a_damaged_backup() {
        let (dir, vault) = filled();
        let folder = dir.path().join("drive");
        fs::create_dir(&folder).unwrap();
        set_folder(vault.require_open().unwrap(), &folder).unwrap();
        let shared = shared(vault);
        run(&shared, 0, Kind::Manual, &Progress::new()).unwrap();
        let first = entries(shared.vault().require_open().unwrap()).unwrap().remove(0);
        assert_eq!(recheck(&shared, 0, &first.id, &Progress::new()), Ok(true));
        let mut bytes = fs::read(&first.path).unwrap();
        bytes[2000] ^= 1;
        fs::write(&first.path, bytes).unwrap();
        assert_eq!(recheck(&shared, 0, &first.id, &Progress::new()), Ok(false));
        let status = status(shared.vault().require_open().unwrap(), now()).unwrap();
        assert!(status.backups[0].entry.damaged);
        // The only backup is damaged, so none counts as verified.
        assert_eq!((status.last_verified, status.warning), (None, Warning::Never));
        assert_eq!(recheck(&shared, 0, "nope", &Progress::new()), Err(AppError::NotFound));
    }

    #[test]
    fn warning_starts_after_seven_days() {
        let (_dir, vault) = filled();
        let db = vault.require_open().unwrap();
        let mut entry = logged(Kind::Daily, "2026-12-03");
        entry.at = 1000;
        remember(db, entry, &[]).unwrap();
        assert_eq!(status(db, 1000 + 7 * 86_400).unwrap().warning, Warning::None);
        assert_eq!(status(db, 1001 + 7 * 86_400).unwrap().warning, Warning::Old);
        assert_eq!(status(db, 999).unwrap().warning, Warning::Old);
    }

    #[test]
    fn settings_and_log_survive_a_restart() {
        let (dir, vault) = filled();
        set_schedule(vault.require_open().unwrap(), Schedule::Weekly).unwrap();
        drop(vault);
        let mut vault = Vault::new(dir.path().join("app")).unwrap();
        vault.unlock_passphrase(GOOD).unwrap();
        assert_eq!(schedule(vault.require_open().unwrap()).unwrap(), Schedule::Weekly);
    }
}
