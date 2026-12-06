//! The opt-in download of the public CMS plan files from www.cms.gov. It is off until the user turns it on.
//!
//! Rust decides what to ask for and checks every path. `swift/shared/CmsDownload.swift` makes the request and
//! nothing else. Its only input is a checked path, so no customer value can reach it. The zips go to a
//! temporary folder that is removed once the import ends, and then the same importer as for picked
//! files reads them.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ffi::{CString, c_char},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use chrono::{Datelike, NaiveDate};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{
    Id,
    figures::Kind,
    files::{self, Input, Origin, Parsed, Request},
};
use crate::{
    app::{App, LongWork, Shared, blocking, read, write},
    error::{AppError, Result},
    records::{settings, today},
    vault::attempts::now,
};

/// The page that links each year's Landscape zip.
pub const LANDSCAPE_PAGE: &str = "/medicare/coverage/prescription-drug-coverage";
/// Followed by the year, the page that links that year's PBP benefits zip.
pub const PBP_PAGE: &str = "/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/benefits-data/pbp-benefits-";
const ZIPS: &str = "/files/zip/";
/// How the pages write a full link to the same host.
const SAME_HOST: &str = "https://www.cms.gov/";
const LIMIT: u64 = 100 * 1024 * 1024;
const WEEK: u64 = 7 * 86_400;

const ON: &str = "cms_download";
const CHECKED: &str = "cms_download_checked";
const SUCCEEDED: &str = "cms_download_ok";
const FAILURE: &str = "cms_download_failure";
const REVIEW: &str = "cms_download_review";
/// The states each year's downloaded data covers on this device, when it covers fewer than all.
const SCOPE: &str = "cms_download_scope";
/// States the user asked for on top of the ones where customers live.
const MORE: &str = "cms_download_more";

/// A path that may be requested from www.cms.gov: one of the two release pages, or a zip under
/// `/files/zip/`. It never has a query string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked(String);

impl Checked {
    pub fn new(path: &str) -> Option<Self> {
        let year = |y: &str| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit());
        let allowed = path == LANDSCAPE_PAGE
            || path.strip_prefix(PBP_PAGE).is_some_and(year)
            || path.strip_prefix(ZIPS).is_some_and(zip_name);
        allowed.then(|| Self(path.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The zip's file name, which the importer shows and stores.
    fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }
}

/// One file name made of letters, digits, dashes, underscores and dots, ending in `.zip`.
fn zip_name(name: &str) -> bool {
    name.len() <= 120
        && name.len() > ".zip".len()
        && name.to_ascii_lowercase().ends_with(".zip")
        && !name.contains("..")
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub fn pbp_page(year: i64) -> String {
    format!("{PBP_PAGE}{year}")
}

/// Why a check stopped. Stored as text, so the settings page can say what happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// No connection, or it dropped.
    Offline,
    Timeout,
    /// A response sent Nura to another host or to plain HTTP.
    Redirect,
    /// A file is larger than 100 MB.
    TooLarge,
    /// The Swift side refused the path. Rust checks first, so this means a bug.
    Refused,
    /// A page or file answered with an error status.
    Status,
    /// The release page is gone or no longer links a Landscape zip.
    Moved,
    /// The downloaded files could not be imported.
    Unreadable,
    /// An iPhone or iPad keeps only the states where customers live, and no customer has a county or ZIP.
    NoStates,
}

impl Failure {
    fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Timeout => "timeout",
            Self::Redirect => "redirect",
            Self::TooLarge => "too_large",
            Self::Refused => "refused",
            Self::Status => "status",
            Self::Moved => "moved",
            Self::Unreadable => "unreadable",
            Self::NoStates => "no_states",
        }
    }
}

pub struct Reply {
    pub status: i32,
    pub size: Option<u64>,
    pub modified: Option<String>,
    pub body: Vec<u8>,
}

/// The network, so tests can stand in for it.
pub trait Web {
    fn request(&self, path: &Checked, head: bool) -> std::result::Result<Reply, Failure>;
}

// SAFETY: these match swift/shared/CmsDownload.swift. The body is allocated there and freed with `ns_cms_free`.
unsafe extern "C" {
    fn ns_cms_free(bytes: *mut u8);
    fn ns_cms_request(
        path: *const c_char,
        head: bool,
        status: *mut i32,
        size: *mut i64,
        modified: *mut c_char,
        modified_cap: isize,
        len: *mut isize,
    ) -> *mut u8;
}

/// www.cms.gov through `swift/shared/CmsDownload.swift`.
pub struct Cms;

impl Web for Cms {
    fn request(&self, path: &Checked, head: bool) -> std::result::Result<Reply, Failure> {
        let text = CString::new(path.as_str()).map_err(|_| Failure::Refused)?;
        let (mut status, mut size, mut len) = (0i32, -1i64, 0isize);
        let mut modified = [0 as c_char; 128];
        let bytes = unsafe {
            ns_cms_request(
                text.as_ptr(),
                head,
                &mut status,
                &mut size,
                modified.as_mut_ptr(),
                modified.len() as isize,
                &mut len,
            )
        };
        let body = if bytes.is_null() {
            vec![]
        } else {
            let out = unsafe { std::slice::from_raw_parts(bytes, len as usize) }.to_vec();
            unsafe { ns_cms_free(bytes) };
            out
        };
        let failure = match status {
            -2 => Some(Failure::Redirect),
            -3 => Some(Failure::TooLarge),
            -4 => Some(Failure::Timeout),
            -5 => Some(Failure::Refused),
            s if s < 0 => Some(Failure::Offline),
            _ => None,
        };
        if let Some(failure) = failure {
            return Err(failure);
        }
        let modified =
            unsafe { std::ffi::CStr::from_ptr(modified.as_ptr()) }.to_string_lossy().trim().to_owned();
        Ok(Reply {
            status,
            size: u64::try_from(size).ok(),
            modified: (!modified.is_empty()).then_some(modified),
            body,
        })
    }
}

/// Same-host paths that a page links to. Links to other hosts, and links with a query string or a
/// fragment, are left out.
pub fn links(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = vec![];
    let mut from = 0;
    while let Some(at) = lower[from..].find("href=") {
        let start = from + at + "href=".len();
        from = start;
        let rest = &html[start..];
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else { continue };
        let Some(end) = rest[1..].find(quote) else { break };
        let value = rest[1..1 + end].trim();
        let path = if value.get(..SAME_HOST.len()).is_some_and(|p| p.eq_ignore_ascii_case(SAME_HOST)) {
            &value[SAME_HOST.len() - 1..]
        } else if value.starts_with('/') && !value.starts_with("//") {
            value
        } else {
            continue;
        };
        if !path.contains(['?', '#', '&', '%', '\\']) {
            out.push(path.to_owned());
        }
    }
    out
}

/// The newest Landscape zip for a year, with its release label.
pub fn landscape_link(html: &str, year: i64) -> Option<(Checked, String)> {
    let mark = format!("cy{year}-landscape-");
    links(html)
        .into_iter()
        .filter_map(|path| {
            let checked = Checked::new(&path)?;
            let name = checked.file_name().to_ascii_lowercase();
            let label = name.strip_prefix(&mark)?.strip_suffix(".zip")?.to_owned();
            (!label.is_empty() && label.bytes().all(|b| b.is_ascii_digit())).then_some((checked, label))
        })
        .max_by(|a, b| (a.1.len(), &a.1).cmp(&(b.1.len(), &b.1)))
}

/// The PBP benefits zip for a year.
pub fn pbp_link(html: &str, year: i64) -> Option<Checked> {
    let want = format!("pbp-benefits-{year}.zip");
    links(html)
        .into_iter()
        .filter_map(|p| Checked::new(&p))
        .find(|c| c.file_name().eq_ignore_ascii_case(&want))
}

/// The years to look for: this one, and from September 1 the next.
pub fn years(today: NaiveDate) -> Vec<i64> {
    let year = i64::from(today.year());
    if today.month() >= 9 { vec![year, year + 1] } else { vec![year] }
}

/// What a HEAD request said about a zip.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub name: String,
    pub size: Option<u64>,
    pub last_modified: Option<String>,
}

/// The name, size and date of each stored file, as the importer kept them.
fn stored(db: &Connection, year: i64) -> Result<Option<Vec<Head>>> {
    let files: Option<String> = db
        .query_row("SELECT files FROM cms_dataset WHERE plan_year = ?1", [year], |r| r.get(0))
        .optional()?;
    Ok(files.map(|f| serde_json::from_str(&f).unwrap_or_default()))
}

/// True when every file on the server is one already stored, with the same size and date. When the
/// server gives no size, the date alone has to match.
fn same(stored: &[Head], found: &[Head]) -> bool {
    found.iter().all(|f| {
        stored.iter().any(|s| {
            let dated = f.last_modified.is_some() && s.last_modified == f.last_modified;
            s.name.eq_ignore_ascii_case(&f.name)
                && match f.size {
                    Some(_) => s.size == f.size && (s.last_modified.is_none() || dated),
                    None => dated,
                }
        })
    })
}

/// What a new release leaves out that the stored dataset has.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Losses {
    pub plans: u64,
    pub counties: u64,
    pub figures: u64,
    /// The stored dataset has PBP benefits and the new one doesn't.
    pub pbp: bool,
}

impl Losses {
    fn none(&self) -> bool {
        *self == Self::default()
    }
}

pub fn losses(db: &Connection, parsed: &Parsed) -> Result<Losses> {
    let year = parsed.preview.year;
    let mut out = Losses::default();
    let ids = |sql: &str| -> Result<Vec<(Id, String)>> {
        let mut statement = db.prepare(sql)?;
        let found = statement
            .query_map([year], |r| Ok(((r.get(0)?, r.get(1)?, r.get(2)?), r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(found)
    };
    for (id, _) in ids("SELECT contract, plan, segment, '' FROM cms_plan WHERE plan_year = ?1")? {
        if !parsed.plans.contains_key(&id) {
            out.plans += 1;
        }
    }
    for (id, county) in ids("SELECT contract, plan, segment, county_fips FROM cms_area WHERE plan_year = ?1")?
    {
        if parsed.plans.contains_key(&id) && !parsed.areas.contains(&(id, county)) {
            out.counties += 1;
        }
    }
    let known =
        "SELECT contract, plan, segment, figure FROM cms_figure WHERE plan_year = ?1 AND kind != 'unknown'";
    for (id, figure) in ids(known)? {
        let Some(plan) = parsed.plans.get(&id) else { continue };
        let kept = plan.figures.iter().any(|(key, f)| *key == figure && f.value.kind != Kind::Unknown);
        if !kept {
            out.figures += 1;
        }
    }
    let had_pbp: Option<bool> =
        db.query_row("SELECT pbp FROM cms_dataset WHERE plan_year = ?1", [year], |r| r.get(0)).optional()?;
    out.pbp = had_pbp == Some(true) && !parsed.preview.pbp;
    Ok(out)
}

/// A new release that would leave out data, kept for the user to look at.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Review {
    pub year: i64,
    pub release: String,
    pub files: Vec<Head>,
    pub losses: Losses,
    /// The importer's preview of the new release.
    pub preview: serde_json::Value,
    /// The user chose to keep the current data. The same files are not downloaded again.
    #[serde(default)]
    pub dismissed: bool,
}

/// Every kept review, one per year, even ones the user dismissed.
fn reviews(db: &Connection) -> Result<Vec<Review>> {
    Ok(settings::get(db, REVIEW)?.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default())
}

/// The kept review for one year, even one the user dismissed.
fn waiting(db: &Connection, year: i64) -> Result<Option<Review>> {
    Ok(reviews(db)?.into_iter().find(|r| r.year == year))
}

fn save_reviews(db: &Connection, all: &[Review]) -> Result<()> {
    if all.is_empty() {
        return settings::clear(db, REVIEW);
    }
    settings::set(db, REVIEW, &serde_json::to_string(all).map_err(|_| AppError::Storage)?)
}

/// Keeps a review in place of any earlier one for the same year.
pub(crate) fn keep(db: &Connection, review: &Review) -> Result<()> {
    let mut all = reviews(db)?;
    all.retain(|r| r.year != review.year);
    all.push(review.clone());
    all.sort_by_key(|r| r.year);
    save_reviews(db, &all)
}

fn forget(db: &Connection, year: i64) -> Result<()> {
    let mut all = reviews(db)?;
    all.retain(|r| r.year != year);
    save_reviews(db, &all)
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub year: i64,
    pub release: Option<String>,
    pub plans: usize,
}

#[derive(Serialize, Debug, Clone)]
pub struct Status {
    pub on: bool,
    /// When the last check started, in seconds since 1970.
    pub checked_at: Option<u64>,
    /// When the last check finished without a failure.
    pub succeeded_at: Option<u64>,
    pub failure: Option<String>,
    /// Releases waiting for the user, one per year. Empty while the download is off.
    pub reviews: Vec<Review>,
    /// On iPhone and iPad, the two-digit state codes this device keeps plan data for. None on the Mac,
    /// which keeps every state.
    pub states: Option<Vec<String>>,
    /// The states the user added on this device, on top of the ones where customers live.
    pub more: Vec<String>,
}

/// The states where customers live: from the county, or from every county the ZIP can be in.
pub fn customer_states(db: &Connection) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    let mut statement = db.prepare("SELECT county_fips, zip FROM customer WHERE deleted_at IS NULL")?;
    let rows =
        statement.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))?;
    for row in rows {
        let (county, zip) = row?;
        match (county, zip) {
            (Some(county), _) if county.len() == 5 => {
                out.insert(county[..2].to_owned());
            }
            (_, Some(zip)) => {
                let five: String = zip.chars().filter(char::is_ascii_digit).take(5).collect();
                out.extend(crate::records::counties::candidates(&five).iter().map(|c| c[..2].to_owned()));
            }
            _ => {}
        }
    }
    Ok(out)
}

fn more(db: &Connection) -> Result<BTreeSet<String>> {
    Ok(settings::get(db, MORE)?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

/// The states this device keeps plan data for, or None for every state (the Mac).
fn wanted(db: &Connection) -> Result<Option<BTreeSet<String>>> {
    if !cfg!(target_os = "ios") {
        return Ok(None);
    }
    let mut all = customer_states(db)?;
    all.extend(more(db)?);
    Ok(Some(all))
}

/// Sets the states the user added. Each is a two-digit state code that has counties.
pub fn set_more(db: &Connection, states: &[String]) -> Result<Status> {
    let mut kept = BTreeSet::new();
    for state in states {
        if !crate::records::counties::state_known(state) {
            return crate::error::invalid("states", crate::error::Reason::NotAllowed);
        }
        kept.insert(state.clone());
    }
    settings::set(db, MORE, &serde_json::to_string(&kept).map_err(|_| AppError::Storage)?)?;
    status(db)
}

fn scopes(db: &Connection) -> Result<BTreeMap<i64, BTreeSet<String>>> {
    Ok(settings::get(db, SCOPE)?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

/// The states a year's stored data covers. None for every state, or for no data.
fn scope(db: &Connection, year: i64) -> Result<Option<BTreeSet<String>>> {
    Ok(scopes(db)?.remove(&year))
}

/// Records what a year's data now covers. None means every state, as after a file import.
pub fn set_scope(db: &Connection, year: i64, states: Option<&BTreeSet<String>>) -> Result<()> {
    let mut all = scopes(db)?;
    match states {
        Some(states) => all.insert(year, states.clone()),
        None => all.remove(&year),
    };
    if all.is_empty() {
        return settings::clear(db, SCOPE);
    }
    settings::set(db, SCOPE, &serde_json::to_string(&all).map_err(|_| AppError::Storage)?)
}

/// What a check is doing, for the progress line. One check runs at a time.
static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub year: i64,
    /// `checking`, `landscape`, `pbp`, `reading` or `saving`.
    pub step: &'static str,
}

fn progress(year: i64, step: &'static str) {
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Progress { year, step });
}

pub fn status(db: &Connection) -> Result<Status> {
    let number = |name| Ok::<_, AppError>(settings::get(db, name)?.and_then(|v| v.parse().ok()));
    let on = settings::get(db, ON)?.as_deref() == Some("1");
    Ok(Status {
        on,
        checked_at: number(CHECKED)?,
        succeeded_at: number(SUCCEEDED)?,
        failure: settings::get(db, FAILURE)?,
        reviews: if on { reviews(db)?.into_iter().filter(|r| !r.dismissed).collect() } else { vec![] },
        states: wanted(db)?.map(|s| s.into_iter().collect()),
        more: more(db)?.into_iter().collect(),
    })
}

/// The download's own state for the assistant: when it last ran, how it ended and every kept review,
/// dismissed ones included. It reads no customer data, so it leaves out the states a device keeps.
#[derive(Debug, Clone)]
pub struct Checks {
    pub on: bool,
    pub checked_at: Option<u64>,
    pub succeeded_at: Option<u64>,
    /// None when the last check didn't fail, or the stored text is not a known failure.
    pub failure: Option<Failure>,
    pub reviews: Vec<Review>,
}

pub fn checks(db: &Connection) -> Result<Checks> {
    let number = |name| Ok::<_, AppError>(settings::get(db, name)?.and_then(|v| v.parse().ok()));
    let on = settings::get(db, ON)?.as_deref() == Some("1");
    let failure = settings::get(db, FAILURE)?.and_then(|f| serde_json::from_value(f.into()).ok());
    Ok(Checks {
        on,
        checked_at: number(CHECKED)?,
        succeeded_at: number(SUCCEEDED)?,
        failure,
        reviews: if on { reviews(db)? } else { vec![] },
    })
}

/// Turning it off stops any check before its next request. Stored data stays.
pub fn turn(db: &Connection, on: bool) -> Result<Status> {
    settings::set(db, ON, if on { "1" } else { "0" })?;
    status(db)
}

/// Keeps the current data for a year. A later release is reviewed again.
pub fn dismiss(db: &Connection, year: i64) -> Result<Status> {
    if let Some(review) = waiting(db, year)? {
        keep(db, &Review { dismissed: true, ..review })?;
    }
    status(db)
}

#[derive(Serialize, Debug, Clone)]
pub struct Outcome {
    /// False when the download is off, the weekly check isn't due, or a check is already running.
    pub ran: bool,
    pub busy: bool,
    pub imported: Vec<Imported>,
    /// Years whose files on cms.gov match the stored ones.
    pub unchanged: Vec<i64>,
    /// Years with no Landscape zip on cms.gov yet.
    pub unpublished: Vec<i64>,
    pub status: Status,
}

/// The open vault, reached only between requests so a check never holds it while it waits.
pub trait Access {
    fn with<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T>;
}

impl Access for RefCell<Connection> {
    fn with<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        work(&mut self.borrow_mut())
    }
}

struct Open<'a> {
    shared: &'a Shared,
    epoch: u64,
}

impl Access for Open<'_> {
    fn with<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut vault = self.shared.vault();
        if self.shared.epoch.load(Ordering::SeqCst) != self.epoch {
            return Err(AppError::Locked);
        }
        work(vault.require_open_mut()?)
    }
}

/// A folder for one year's zips. It is removed when dropped, whether the import worked or not.
struct Folder(PathBuf);

impl Folder {
    fn new(root: &Path) -> Result<Self> {
        let path = root.join(format!("nura-cms-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

/// Removes folders that an earlier check left behind when the app quit or crashed during a download.
/// Only one check runs at a time, so none of them is in use.
fn sweep(temp: &Path) {
    let Ok(entries) = fs::read_dir(temp) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|n| n.starts_with("nura-cms-"));
        if ours && entry.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

enum Stop {
    Failed(Failure),
    /// The user turned the download off.
    Off,
    App(AppError),
}

impl From<AppError> for Stop {
    fn from(e: AppError) -> Self {
        Self::App(e)
    }
}

impl From<Failure> for Stop {
    fn from(f: Failure) -> Self {
        Self::Failed(f)
    }
}

struct Run<'a, A: Access, W: Web> {
    vault: &'a A,
    web: &'a W,
    temp: &'a Path,
    landscape_page: Option<String>,
    outcome: Outcome,
    /// The states this device keeps, or None for every state.
    states: Option<BTreeSet<String>>,
}

impl<A: Access, W: Web> Run<'_, A, W> {
    /// Every request goes through here, so turning the download off stops the next one.
    fn ask(&self, path: &Checked, head: bool) -> std::result::Result<Reply, Stop> {
        if !self.vault.with(|db| Ok(status(db)?.on))? {
            return Err(Stop::Off);
        }
        Ok(self.web.request(path, head)?)
    }

    fn page(&self, path: &str) -> std::result::Result<Option<String>, Stop> {
        let path = Checked::new(path).ok_or(Failure::Refused)?;
        let reply = self.ask(&path, false)?;
        match reply.status {
            200 => Ok(Some(String::from_utf8_lossy(&reply.body).into_owned())),
            404 | 410 => Ok(None),
            _ => Err(Failure::Status.into()),
        }
    }

    fn head(&self, path: &Checked) -> std::result::Result<Head, Stop> {
        let reply = self.ask(path, true)?;
        if reply.status != 200 {
            return Err(Failure::Status.into());
        }
        if reply.size.is_some_and(|s| s > LIMIT) {
            return Err(Failure::TooLarge.into());
        }
        Ok(Head { name: path.file_name().to_owned(), size: reply.size, last_modified: reply.modified })
    }

    fn save(&self, folder: &Folder, path: &Checked, head: &Head) -> std::result::Result<Input, Stop> {
        let reply = self.ask(path, false)?;
        if reply.status != 200 {
            return Err(Failure::Status.into());
        }
        let file = folder.0.join(path.file_name());
        fs::write(&file, &reply.body).map_err(AppError::from)?;
        Ok(Input { path: file, last_modified: reply.modified.or_else(|| head.last_modified.clone()) })
    }

    /// Checks one year, and downloads and imports it when the files changed. `force` imports even a
    /// release that leaves data out, after the user looked at it.
    fn year(&mut self, year: i64, force: bool) -> std::result::Result<(), Stop> {
        progress(year, "checking");
        if self.landscape_page.is_none() {
            self.landscape_page = Some(self.page(LANDSCAPE_PAGE)?.ok_or(Failure::Moved)?);
        }
        let html = self.landscape_page.as_deref().unwrap_or_default();
        let Some((land, release)) = landscape_link(html, year) else {
            self.outcome.unpublished.push(year);
            return Ok(());
        };
        let pbp = self.page(&pbp_page(year))?.and_then(|p| pbp_link(&p, year));
        let mut heads = vec![self.head(&land)?];
        if let Some(pbp) = &pbp {
            heads.push(self.head(pbp)?);
        }
        let (kept, review, covered) =
            self.vault.with(|db| Ok((stored(db, year)?, waiting(db, year)?, scope(db, year)?)))?;
        // The states to keep. Data that covers every state stays that way, and a device never drops a
        // state it has, so a customer who moves away doesn't make a release look like a loss.
        let states = match (&self.states, &kept, &covered) {
            (None, ..) | (Some(_), Some(_), None) => None,
            (Some(wanted), _, Some(had)) => Some(wanted.union(had).cloned().collect::<BTreeSet<_>>()),
            (Some(wanted), None, None) => Some(wanted.clone()),
        };
        let has_states = match (&states, &covered) {
            (None, _) => true,
            (Some(want), Some(had)) => want.is_subset(had),
            (Some(_), None) => kept.is_none(),
        };
        let reviewed = review.is_some_and(|r| same(&r.files, &heads));
        // The user accepted the files they reviewed. Files that changed since then are reviewed again.
        let force = force && reviewed;
        if !force && has_states && (kept.as_deref().is_some_and(|k| same(k, &heads)) || reviewed) {
            self.outcome.unchanged.push(year);
            return Ok(());
        }
        let folder = Folder::new(self.temp)?;
        progress(year, "landscape");
        let landscape = self.save(&folder, &land, &heads[0])?;
        progress(year, "pbp");
        let pbp = match &pbp {
            Some(path) => Some(self.save(&folder, path, &heads[1])?),
            None => None,
        };
        progress(year, "reading");
        let parsed =
            files::read(&Request { year, landscape, pbp, origin: Origin::Download, states: states.clone() });
        drop(folder);
        if !parsed.preview.ready {
            return Err(Failure::Unreadable.into());
        }
        progress(year, "saving");
        let done = self.vault.with(|db| {
            let lost = losses(db, &parsed)?;
            if !force && !lost.none() {
                let preview = files::preview(db, &parsed)?;
                let review = Review {
                    year,
                    release: release.clone(),
                    files: heads.clone(),
                    losses: lost,
                    preview: serde_json::to_value(&preview).map_err(|_| AppError::Storage)?,
                    dismissed: false,
                };
                keep(db, &review)?;
                return Ok(None);
            }
            let stored = files::store(db, &parsed)?;
            set_scope(db, year, states.as_ref())?;
            forget(db, year)?;
            Ok(Some(Imported { year, release: stored.release, plans: stored.plans }))
        })?;
        self.outcome.imported.extend(done);
        Ok(())
    }
}

/// Runs a check. A scheduled one (`manual` false) runs at most once in seven days. `only` checks one
/// year and imports it even if it leaves data out, for a release the user reviewed.
pub fn check<A: Access, W: Web>(
    vault: &A,
    web: &W,
    temp: &Path,
    now: u64,
    today: NaiveDate,
    manual: bool,
    only: Option<i64>,
) -> Result<Outcome> {
    let states = vault.with(|db| wanted(db))?;
    check_states(vault, web, temp, now, today, manual, only, states)
}

/// `check` for a device that keeps only some states, such as an iPhone (owner decision 8).
#[allow(clippy::too_many_arguments)]
pub fn check_states<A: Access, W: Web>(
    vault: &A,
    web: &W,
    temp: &Path,
    now: u64,
    today: NaiveDate,
    manual: bool,
    only: Option<i64>,
    states: Option<BTreeSet<String>>,
) -> Result<Outcome> {
    let start = vault.with(|db| status(db))?;
    let idle = |status| Outcome {
        ran: false,
        busy: false,
        imported: vec![],
        unchanged: vec![],
        unpublished: vec![],
        status,
    };
    let due = start.checked_at.is_none_or(|at| at > now || now - at >= WEEK);
    if !start.on || (!manual && !due) {
        return Ok(idle(start));
    }
    sweep(temp);
    vault.with(|db| settings::set(db, CHECKED, &now.to_string()))?;
    if states.as_ref().is_some_and(BTreeSet::is_empty) {
        vault.with(|db| settings::set(db, FAILURE, Failure::NoStates.as_str()))?;
        let mut outcome = idle(vault.with(|db| status(db))?);
        outcome.ran = true;
        return Ok(outcome);
    }
    let mut run = Run { vault, web, temp, landscape_page: None, outcome: idle(start), states };
    run.outcome.ran = true;
    let years = only.map_or_else(|| years(today), |y| vec![y]);
    let result = years.into_iter().try_for_each(|year| run.year(year, only.is_some()));
    match result {
        Ok(()) => vault.with(|db| {
            settings::set(db, SUCCEEDED, &now.to_string())?;
            settings::clear(db, FAILURE)
        })?,
        Err(Stop::Failed(why)) => vault.with(|db| settings::set(db, FAILURE, why.as_str()))?,
        Err(Stop::Off) => {}
        Err(Stop::App(e)) => return Err(e),
    }
    let mut outcome = run.outcome;
    outcome.status = vault.with(|db| status(db))?;
    Ok(outcome)
}

/// One check at a time, whichever window or timer asked.
static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running;

impl Running {
    fn take() -> Option<Self> {
        (!RUNNING.swap(true, Ordering::SeqCst)).then_some(Self)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = None;
        RUNNING.store(false, Ordering::SeqCst);
    }
}

fn run_check(s: &Shared, epoch: u64, manual: bool, only: Option<i64>) -> Result<Outcome> {
    let open = Open { shared: s, epoch };
    let Some(_one) = Running::take() else {
        let status = open.with(|db| status(db))?;
        return Ok(Outcome {
            ran: false,
            busy: true,
            imported: vec![],
            unchanged: vec![],
            unpublished: vec![],
            status,
        });
    };
    let _long = manual.then(LongWork::begin);
    let outcome = check(&open, &Cms, &std::env::temp_dir(), now(), today(), manual, only)?;
    if !outcome.imported.is_empty() {
        open.with(|db| {
            crate::reminders::sync(db, false);
            Ok(())
        })?;
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn cms_download_status(shared: App<'_>) -> Result<Status> {
    read(&shared, status).await
}

#[tauri::command]
pub async fn cms_download_turn(shared: App<'_>, on: bool) -> Result<Status> {
    write(&shared, move |db| turn(db, on)).await
}

#[tauri::command]
pub async fn cms_download_dismiss(shared: App<'_>, year: i64) -> Result<Status> {
    write(&shared, move |db| dismiss(db, year)).await
}

/// The scheduled check at launch (`manual` false), or "Check now".
#[tauri::command]
pub async fn cms_download_check(shared: App<'_>, manual: bool) -> Result<Outcome> {
    blocking(&shared, move |s, epoch| run_check(s, epoch, manual, None)).await
}

/// What the running check is doing, or nothing.
#[tauri::command]
pub async fn cms_download_progress() -> Result<Option<Progress>> {
    Ok(PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// Sets the states an iPhone or iPad keeps on top of the ones where customers live.
#[tauri::command]
pub async fn cms_download_states(shared: App<'_>, more: Vec<String>) -> Result<Status> {
    write(&shared, move |db| set_more(db, &more)).await
}

/// Imports the release the user reviewed, even though it leaves data out.
#[tauri::command]
pub async fn cms_download_accept(shared: App<'_>, year: i64) -> Result<Outcome> {
    blocking(&shared, move |s, epoch| {
        // `status` lists no review while the download is off, so this also refuses then.
        let waiting = s.vault().require_open().and_then(status)?.reviews;
        if !waiting.iter().any(|r| r.year == year) {
            return Err(AppError::NotFound);
        }
        run_check(s, epoch, true, Some(year))
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::{
        records::{
            cms::{
                archive::tests::zip_of,
                landscape::tests::{HEADER, line},
            },
            count,
        },
        vault::db::memory,
    };

    const MODIFIED: &str = "Tue, 10 Nov 2026 14:00:00 GMT";

    /// The Landscape page as CMS writes it, cut down, with invented links around the real kind.
    fn landscape_page(release: &str) -> String {
        format!(
            r#"<nav><a href="/">Home</a><a href="/about-cms">About</a></nav>
<ul>
  <li><a href="https://www.cms.gov/files/zip/cy{year}-landscape-{release}.zip" class="link">CY 2027 Landscape ({release})</a></li>
  <li><a href="/files/zip/cy2027-landscape-202610.zip">Earlier release</a></li>
  <li><a href='/files/zip/cy2025-landscape-202411.zip'>CY 2025 Landscape</a></li>
  <li><a href="https://example.org/files/zip/cy2027-landscape-209999.zip">Mirror</a></li>
  <li><a href="https://www.cms.gov.example.org/files/zip/cy2027-landscape-209998.zip">Look-alike</a></li>
  <li><a href="//example.org/files/zip/cy2027-landscape-209997.zip">No scheme</a></li>
  <li><a href="/files/zip/cy2027-landscape-209996.zip?download=1">With a query</a></li>
  <li><a href="/files/zip/cy2027-landscape-209995.zip#top">With a fragment</a></li>
  <li><a href="http://www.cms.gov/files/zip/cy2027-landscape-209994.zip">Plain HTTP</a></li>
  <li><a href="/files/document/cy2027-landscape-209993.zip">Another folder</a></li>
  <li><a href="/files/zip/../zip/cy2027-landscape-209992.zip">Dots</a></li>
</ul>"#,
            year = 2027
        )
    }

    fn pbp_page_html(year: i64) -> String {
        format!(
            r#"<p>Benefits data for {year}.</p>
<a href="/files/zip/pbp-benefits-{year}.zip">PBP Benefits - {year}</a>
<a href="/files/zip/pbp-benefits-{year}-quarter-1.zip">Quarter 1</a>
<a href="https://example.org/files/zip/pbp-benefits-{year}.zip">Mirror</a>
<a href="/files/zip/pbp-benefits-{year}.zip?v=2">Query</a>"#
        )
    }

    /// A Landscape zip with the given invented plans in Warren County, Ohio.
    fn landscape_zip(release: &str, plans: &[(&str, &str)]) -> Vec<u8> {
        landscape_zip_for(2027, release, plans)
    }

    fn landscape_zip_for(year: i64, release: &str, plans: &[(&str, &str)]) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let mut text = HEADER.to_owned();
        for (id, name) in plans {
            text += &line(
                &year.to_string(),
                "MA",
                "OH",
                "Warren",
                (id, "001", "0"),
                name,
                "HMO",
                "Not Applicable",
                "No",
                ("Not Applicable", "Not Applicable", "$10.00 ", "Not Applicable", "$5,900.00 "),
                "4.0",
            );
        }
        let path = dir.path().join("x.zip");
        let name = format!("CY{year}_Landscape_{release}/CY{year}_Landscape_{release}.csv");
        zip_of(&path, &[(name.as_str(), text.as_bytes())]);
        fs::read(path).unwrap()
    }

    /// cms.gov as a map from path to reply. It records every request.
    #[derive(Default)]
    struct Fake {
        replies: HashMap<String, std::result::Result<(i32, Vec<u8>), Failure>>,
        asked: RefCell<Vec<(String, bool)>>,
        /// HEAD replies leave out the size, as a server may.
        no_size: bool,
    }

    impl Fake {
        fn with(mut self, path: &str, status: i32, body: impl Into<Vec<u8>>) -> Self {
            self.replies.insert(path.into(), Ok((status, body.into())));
            self
        }

        fn site(release: &str, plans: &[(&str, &str)]) -> Self {
            Self::default()
                .with(LANDSCAPE_PAGE, 200, landscape_page(release))
                .with(&pbp_page(2027), 404, "")
                .with(&pbp_page(2026), 404, "")
                .with(
                    &format!("/files/zip/cy2027-landscape-{release}.zip"),
                    200,
                    landscape_zip(release, plans),
                )
        }

        fn gets(&self) -> Vec<String> {
            self.asked.borrow().iter().filter(|(_, head)| !head).map(|(p, _)| p.clone()).collect()
        }
    }

    impl Web for Fake {
        fn request(&self, path: &Checked, head: bool) -> std::result::Result<Reply, Failure> {
            self.asked.borrow_mut().push((path.as_str().to_owned(), head));
            let (status, body) = self.replies.get(path.as_str()).cloned().unwrap_or(Ok((404, vec![])))?;
            let size = (!self.no_size).then_some(body.len() as u64);
            Ok(Reply {
                status,
                size,
                modified: Some(MODIFIED.into()),
                body: if head { vec![] } else { body },
            })
        }
    }

    fn on(db: Connection) -> RefCell<Connection> {
        turn(&db, true).unwrap();
        RefCell::new(db)
    }

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    const NOV: &str = "2026-11-20";

    fn run(db: &RefCell<Connection>, web: &Fake, temp: &Path, at: u64, manual: bool) -> Outcome {
        check(db, web, temp, at, day(NOV), manual, None).unwrap()
    }

    fn plans(db: &RefCell<Connection>) -> u64 {
        count(&db.borrow(), "SELECT count(*) FROM cms_plan WHERE plan_year = 2027", []).unwrap()
    }

    fn empty(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().next().is_none()
    }

    #[test]
    fn only_the_two_pages_and_zips_under_files_zip_may_be_requested() {
        for good in [
            LANDSCAPE_PAGE.to_owned(),
            pbp_page(2027),
            "/files/zip/cy2027-landscape-202611.zip".into(),
            "/files/zip/pbp-benefits-2027.zip".into(),
            "/files/zip/CY2027_Landscape.zip".into(),
        ] {
            assert!(Checked::new(&good).is_some(), "{good}");
        }
        for bad in [
            "https://example.org/files/zip/a.zip",
            "https://www.cms.gov/files/zip/a.zip",
            "//example.org/files/zip/a.zip",
            "/files/zip/a.zip?x=1",
            "/files/zip/a.zip#x",
            "/files/zip/a.zip?",
            "/medicare/coverage/prescription-drug-coverage?zip=45036",
            "/files/zip/",
            "/files/zip/.zip",
            "/files/zip/a.txt",
            "/files/zip/a/b.zip",
            "/files/zip/../secret.zip",
            "/files/zip/a..zip",
            "/files/zip/%2e%2e.zip",
            "/files/zip/a b.zip",
            "/files/zip/a\\b.zip",
            "/files/document/a.zip",
            "/files/zipper.zip",
            "/medicare/coverage",
            &pbp_page(27),
            &format!("{}/x", pbp_page(2027)),
            "",
        ] {
            assert!(Checked::new(bad).is_none(), "{bad}");
        }
    }

    unsafe extern "C" {
        fn ns_cms_allowed(text: *const c_char) -> bool;
    }

    #[test]
    fn swift_follows_a_redirect_only_to_the_same_host_over_https() {
        let allowed = |url: &str| unsafe { ns_cms_allowed(CString::new(url).unwrap().as_ptr()) };
        assert!(allowed("https://www.cms.gov/files/zip/a.zip"));
        assert!(allowed("HTTPS://WWW.CMS.GOV/files/zip/a.zip"));
        assert!(allowed(&format!("https://www.cms.gov{LANDSCAPE_PAGE}")));
        assert!(allowed(&format!("https://www.cms.gov{}", pbp_page(2027))));
        for bad in [
            "https://www.cms.gov/files/zip/a.zip?x=1",
            "https://www.cms.gov/files/zip/a.zip?",
            "https://www.cms.gov/files/zip/a.zip#top",
            "https://www.cms.gov/other/page",
            "https://www.cms.gov/45036",
            "https://www.cms.gov/files/zip/a/b.zip",
            "https://www.cms.gov/files/zip/%2e%2e.zip",
            "https://www.cms.gov/files/zip/../a.zip",
            "https://www.cms.gov/files/zip/a.txt",
            "https://www.cms.gov/medicare/coverage/prescription-drug-coverage/x",
            "http://www.cms.gov/files/zip/a.zip",
            "https://example.org/files/zip/a.zip",
            "https://cms.gov/files/zip/a.zip",
            "https://www.cms.gov.example.org/files/zip/a.zip",
            "https://www.cms.gov:8443/files/zip/a.zip",
            "https://someone@www.cms.gov/files/zip/a.zip",
            "ftp://www.cms.gov/a.zip",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    #[test]
    fn release_links_come_only_from_the_same_host_with_no_query() {
        let page = landscape_page("202611");
        let (path, release) = landscape_link(&page, 2027).unwrap();
        assert_eq!((path.as_str(), release.as_str()), ("/files/zip/cy2027-landscape-202611.zip", "202611"));
        assert_eq!(landscape_link(&page, 2025).unwrap().1, "202411");
        assert!(landscape_link(&page, 2026).is_none());
        for found in links(&page) {
            assert!(!found.contains('?') && !found.contains('#') && found.starts_with('/'), "{found}");
            let allowed = Checked::new(&found).is_some();
            assert!(!allowed || !found.contains("209"), "a link that isn't allowed passed: {found}");
        }
        let pbp = pbp_page_html(2027);
        assert_eq!(pbp_link(&pbp, 2027).unwrap().as_str(), "/files/zip/pbp-benefits-2027.zip");
        assert!(pbp_link(&pbp, 2026).is_none());
        assert!(pbp_link("<a href=\"https://example.org/files/zip/pbp-benefits-2027.zip\">", 2027).is_none());
        assert!(links("<a href=\"/files/zip/a.zip").is_empty(), "an unclosed link is ignored");
        assert_eq!(links("<A HREF='/Files/zip/x.zip'>"), ["/Files/zip/x.zip"]);
    }

    #[test]
    fn next_years_files_are_looked_for_from_september_first() {
        assert_eq!(years(day("2026-08-31")), [2026]);
        assert_eq!(years(day("2026-09-01")), [2026, 2027]);
        assert_eq!(years(day("2026-12-31")), [2026, 2027]);
        assert_eq!(years(day("2027-01-01")), [2027]);
    }

    #[test]
    fn a_new_vault_has_the_download_off_and_makes_no_request() {
        let db = RefCell::new(memory());
        let web = Fake::site("202611", &[("H0001", "Example Gold")]);
        let temp = tempfile::tempdir().unwrap();
        assert!(!status(&db.borrow()).unwrap().on);
        for manual in [false, true] {
            let out = run(&db, &web, temp.path(), 1_000_000, manual);
            assert!(!out.ran && !out.status.on);
        }
        assert!(web.asked.borrow().is_empty());
        assert_eq!(status(&db.borrow()).unwrap().checked_at, None);
    }

    #[test]
    fn a_new_release_is_imported_and_its_folder_removed() {
        let db = on(memory());
        let web = Fake::site("202611", &[("H0001", "Example Gold"), ("H0002", "Example Silver")]);
        let temp = tempfile::tempdir().unwrap();
        let out = run(&db, &web, temp.path(), 1_000_000, false);
        assert!(out.ran, "{out:?}");
        assert_eq!(
            out.imported,
            [Imported { year: 2027, release: Some("202611".into()), plans: 2 }],
            "{out:?}"
        );
        assert_eq!(out.unpublished, [2026], "the page links no 2026 zip in this fragment");
        assert_eq!((out.status.succeeded_at, out.status.failure.as_deref()), (Some(1_000_000), None));
        assert_eq!(plans(&db), 2);
        assert!(empty(temp.path()), "the zips are gone");
        let set = crate::records::matching::dataset(&db.borrow(), 2027, day(NOV)).unwrap().unwrap();
        assert_eq!((set.origin.as_str(), set.release.as_deref()), ("download", Some("202611")));
        assert_eq!(set.files[0]["name"], "cy2027-landscape-202611.zip");
        assert_eq!(set.files[0]["last_modified"], MODIFIED);
        // Every request was for an allowed path with no query string.
        for (path, _) in web.asked.borrow().iter() {
            assert!(Checked::new(path).is_some() && !path.contains('?'), "{path}");
        }
    }

    #[test]
    fn a_scheduled_check_runs_at_most_once_a_week_and_check_now_any_time() {
        let db = on(memory());
        let web = Fake::site("202611", &[("H0001", "Example Gold")]);
        let temp = tempfile::tempdir().unwrap();
        let start = 1_000_000;
        assert!(run(&db, &web, temp.path(), start, false).ran);
        let asked = web.asked.borrow().len();
        assert!(!run(&db, &web, temp.path(), start + WEEK - 1, false).ran);
        assert_eq!(web.asked.borrow().len(), asked, "no request before a week");
        assert!(run(&db, &web, temp.path(), start + 60, true).ran, "Check now");
        assert!(run(&db, &web, temp.path(), start + 60 + WEEK, false).ran);
    }

    #[test]
    fn unchanged_files_are_not_downloaded_and_the_check_date_moves() {
        let db = on(memory());
        let web = Fake::site("202611", &[("H0001", "Example Gold")]);
        let temp = tempfile::tempdir().unwrap();
        run(&db, &web, temp.path(), 1_000_000, true);
        web.asked.borrow_mut().clear();
        let out = run(&db, &web, temp.path(), 2_000_000, true);
        assert!(out.imported.is_empty());
        assert_eq!(out.unchanged, [2027]);
        assert!(!web.gets().iter().any(|p| p.ends_with(".zip")), "{:?}", web.gets());
        assert_eq!((out.status.checked_at, out.status.succeeded_at), (Some(2_000_000), Some(2_000_000)));
    }

    #[test]
    fn a_release_that_loses_a_plan_waits_for_review_and_keeps_the_stored_data() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let first = Fake::site("202610", &[("H0001", "Example Gold"), ("H0002", "Example Silver")]);
        run(&db, &first, temp.path(), 1_000_000, true);
        assert_eq!(plans(&db), 2);
        let next = Fake::site("202611", &[("H0001", "Example Gold")]);
        let out = run(&db, &next, temp.path(), 2_000_000, false);
        assert!(out.imported.is_empty());
        let review = out.status.reviews[0].clone();
        assert_eq!((review.year, review.release.as_str(), review.losses.plans), (2027, "202611", 1));
        assert_eq!(review.preview["plans"], 1);
        assert_eq!(plans(&db), 2, "the stored dataset stays");
        assert_eq!(
            crate::records::matching::dataset(&db.borrow(), 2027, day(NOV))
                .unwrap()
                .unwrap()
                .release
                .as_deref(),
            Some("202610")
        );
        assert!(empty(temp.path()));

        // The same files are not downloaded again while they wait.
        next.asked.borrow_mut().clear();
        let again = run(&db, &next, temp.path(), 3_000_000, true);
        assert_eq!(again.unchanged, [2027]);
        assert!(!next.gets().iter().any(|p| p.ends_with(".zip")));

        // After the user looks, they can import it anyway.
        let taken = check(&db, &next, temp.path(), 3_000_100, day(NOV), true, Some(2027)).unwrap();
        assert_eq!(taken.imported.len(), 1);
        assert!(taken.status.reviews.is_empty());
        assert_eq!(plans(&db), 1);
        assert!(empty(temp.path()));
    }

    #[test]
    fn a_dismissed_release_stays_dismissed_and_changed_files_are_reviewed_again() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        run(
            &db,
            &Fake::site("202610", &[("H0001", "Example Gold"), ("H0002", "Example Silver")]),
            temp.path(),
            1,
            true,
        );
        let next = Fake::site("202611", &[("H0001", "Example Gold")]);
        assert!(run(&db, &next, temp.path(), 2, true).status.reviews.len() == 1);
        assert!(dismiss(&db.borrow(), 2027).unwrap().reviews.is_empty());
        next.asked.borrow_mut().clear();
        let later = run(&db, &next, temp.path(), 3, true);
        assert!(later.status.reviews.is_empty() && later.unchanged == [2027]);
        assert!(
            !next.gets().iter().any(|p| p.ends_with(".zip")),
            "a dismissed release isn't downloaded again"
        );

        // Accepting files that changed since the review asks again instead of importing them.
        let newer = Fake::site("202612", &[("H0003", "Example Bronze")]);
        let taken = check(&db, &newer, temp.path(), 4, day(NOV), true, Some(2027)).unwrap();
        assert!(taken.imported.is_empty());
        assert_eq!(taken.status.reviews[0].release, "202612");
        assert_eq!(plans(&db), 2);
    }

    #[test]
    fn a_dataset_with_pbp_counts_a_landscape_only_release_as_a_loss() {
        let db = on(memory());
        db.borrow()
            .execute_batch(
                "INSERT INTO cms_dataset (plan_year, source, imported_at, pbp) VALUES (2027, 'old', 1, 1)",
            )
            .unwrap();
        let web = Fake::site("202611", &[("H0001", "Example Gold")]);
        let temp = tempfile::tempdir().unwrap();
        let out = run(&db, &web, temp.path(), 1_000_000, true);
        let review = out.status.reviews[0].clone();
        assert!(review.losses.pbp && review.losses.plans == 0);
        assert_eq!(plans(&db), 0);
    }

    #[test]
    fn a_failed_check_keeps_the_data_and_says_when_the_last_one_worked() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        run(&db, &Fake::site("202611", &[("H0001", "Example Gold")]), temp.path(), 1_000_000, true);
        let cases = [
            (Fake::default(), "moved"),
            (Fake::default().with(LANDSCAPE_PAGE, 500, ""), "status"),
            (
                Fake {
                    replies: [(LANDSCAPE_PAGE.to_owned(), Err(Failure::Offline))].into(),
                    ..Fake::default()
                },
                "offline",
            ),
            (
                {
                    let mut f = Fake::site("202612", &[]);
                    f.replies.insert("/files/zip/cy2027-landscape-202612.zip".into(), Err(Failure::Redirect));
                    f
                },
                "redirect",
            ),
            (
                Fake::site("202612", &[]).with("/files/zip/cy2027-landscape-202612.zip", 200, "not a zip"),
                "unreadable",
            ),
        ];
        for (web, why) in cases {
            let out = run(&db, &web, temp.path(), 2_000_000, true);
            assert!(out.ran && out.imported.is_empty());
            assert_eq!(out.status.failure.as_deref(), Some(why));
            assert_eq!(out.status.succeeded_at, Some(1_000_000));
            assert_eq!(out.status.checked_at, Some(2_000_000));
            assert_eq!(plans(&db), 1);
            assert!(empty(temp.path()), "{why}");
        }
        let fixed =
            run(&db, &Fake::site("202611", &[("H0001", "Example Gold")]), temp.path(), 3_000_000, true);
        assert_eq!((fixed.status.failure, fixed.status.succeeded_at), (None, Some(3_000_000)));
    }

    #[test]
    fn turning_it_off_stops_requests_and_keeps_the_data() {
        let db = on(memory());
        let web = Fake::site("202611", &[("H0001", "Example Gold")]);
        let temp = tempfile::tempdir().unwrap();
        run(&db, &web, temp.path(), 1_000_000, true);
        web.asked.borrow_mut().clear();
        turn(&db.borrow(), false).unwrap();
        assert!(!run(&db, &web, temp.path(), 9_000_000, true).ran);
        assert!(web.asked.borrow().is_empty());
        assert_eq!(plans(&db), 1);
    }

    #[test]
    fn next_years_release_is_looked_for_only_from_september_first() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let web = Fake::site("202611", &[("H0001", "Example Gold")]);
        let summer = check(&db, &web, temp.path(), 1_000_000, day("2026-08-01"), true, None).unwrap();
        assert!(summer.imported.is_empty());
        assert_eq!(summer.unpublished, [2026]);
        assert!(!web.asked.borrow().iter().any(|(p, _)| p.contains("2027")), "{:?}", web.asked.borrow());
        let fall = check(&db, &web, temp.path(), 2_000_000, day("2026-09-01"), true, None).unwrap();
        assert_eq!(fall.imported.len(), 1);
        assert_eq!(fall.imported[0].year, 2027);
    }

    /// cms.gov with a 2026 and a 2027 Landscape release.
    fn two_years(r26: &str, p26: &[(&str, &str)], r27: &str, p27: &[(&str, &str)]) -> Fake {
        let page = format!(
            r#"<a href="/files/zip/cy2026-landscape-{r26}.zip">2026</a>
<a href="/files/zip/cy2027-landscape-{r27}.zip">2027</a>"#
        );
        Fake::default()
            .with(LANDSCAPE_PAGE, 200, page)
            .with(&format!("/files/zip/cy2026-landscape-{r26}.zip"), 200, landscape_zip_for(2026, r26, p26))
            .with(&format!("/files/zip/cy2027-landscape-{r27}.zip"), 200, landscape_zip_for(2027, r27, p27))
    }

    #[test]
    fn each_year_keeps_its_own_review_and_a_dismissal_stays() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let both = [("H0001", "Example Gold"), ("H0002", "Example Silver")];
        let one = [("H0001", "Example Gold")];
        let fall = day("2026-10-01");
        check(&db, &two_years("202510", &both, "202610", &both), temp.path(), 1, fall, true, None).unwrap();
        let next = two_years("202511", &one, "202611", &one);
        let out = check(&db, &next, temp.path(), 2, fall, true, None).unwrap();
        let years: Vec<i64> = out.status.reviews.iter().map(|r| r.year).collect();
        assert_eq!(years, [2026, 2027], "both years wait, neither overwrites the other");

        let left = dismiss(&db.borrow(), 2027).unwrap();
        assert_eq!(left.reviews.iter().map(|r| r.year).collect::<Vec<_>>(), [2026]);
        next.asked.borrow_mut().clear();
        let later = check(&db, &next, temp.path(), 3, fall, true, None).unwrap();
        assert_eq!(later.unchanged, [2026, 2027]);
        assert_eq!(later.status.reviews.iter().map(|r| r.year).collect::<Vec<_>>(), [2026]);
        assert!(!next.gets().iter().any(|p| p.ends_with(".zip")), "nothing is downloaded again");

        // Accepting 2026 leaves the dismissed 2027 review alone.
        let taken = check(&db, &next, temp.path(), 4, fall, true, Some(2026)).unwrap();
        assert_eq!(taken.imported.len(), 1);
        assert!(taken.status.reviews.is_empty());
        assert!(waiting(&db.borrow(), 2027).unwrap().is_some_and(|r| r.dismissed));
    }

    #[test]
    fn a_server_that_sends_no_size_is_compared_by_date() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let first = Fake {
            no_size: true,
            ..Fake::site("202610", &[("H0001", "Example Gold"), ("H0002", "Example Silver")])
        };
        assert_eq!(run(&db, &first, temp.path(), 1, true).imported.len(), 1);
        first.asked.borrow_mut().clear();
        let again = run(&db, &first, temp.path(), 2, true);
        assert_eq!(again.unchanged, [2027]);
        assert!(!first.gets().iter().any(|p| p.ends_with(".zip")), "unchanged files aren't downloaded");

        // A reviewed release with no size can still be accepted.
        let next = Fake { no_size: true, ..Fake::site("202611", &[("H0001", "Example Gold")]) };
        assert_eq!(run(&db, &next, temp.path(), 3, true).status.reviews.len(), 1);
        let taken = check(&db, &next, temp.path(), 4, day(NOV), true, Some(2027)).unwrap();
        assert_eq!(taken.imported.len(), 1);
        assert_eq!(plans(&db), 1);
    }

    #[test]
    fn a_review_is_hidden_while_the_download_is_off() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        run(
            &db,
            &Fake::site("202610", &[("H0001", "Example Gold"), ("H0002", "Example Silver")]),
            temp.path(),
            1,
            true,
        );
        run(&db, &Fake::site("202611", &[("H0001", "Example Gold")]), temp.path(), 2, true);
        assert!(turn(&db.borrow(), false).unwrap().reviews.is_empty());
        assert_eq!(turn(&db.borrow(), true).unwrap().reviews.len(), 1);
    }

    #[test]
    fn folders_left_by_an_earlier_check_are_removed() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("nura-cms-left-behind");
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("a.zip"), b"zip").unwrap();
        let other = temp.path().join("someone-else");
        fs::create_dir_all(&other).unwrap();
        run(&db, &Fake::site("202611", &[("H0001", "Example Gold")]), temp.path(), 1, true);
        assert!(!left.exists());
        assert!(other.exists(), "only Nura's folders are removed");
    }

    /// A Landscape zip with one plan in Warren County, Ohio, and one in Allegheny County, Pennsylvania.
    fn two_states(release: &str) -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let mut text = HEADER.to_owned();
        for (id, state, county, name) in
            [("H0001", "OH", "Warren", "Ohio Gold"), ("H0002", "PA", "Allegheny", "Penn Silver")]
        {
            text += &line(
                "2027",
                "MA",
                state,
                county,
                (id, "001", "0"),
                name,
                "HMO",
                "Not Applicable",
                "No",
                ("Not Applicable", "Not Applicable", "$10.00 ", "Not Applicable", "$5,900.00 "),
                "4.0",
            );
        }
        let path = dir.path().join("x.zip");
        let name = format!("CY2027_Landscape_{release}/CY2027_Landscape_{release}.csv");
        zip_of(&path, &[(name.as_str(), text.as_bytes())]);
        Fake::default()
            .with(LANDSCAPE_PAGE, 200, landscape_page(release))
            .with(&pbp_page(2027), 404, "")
            .with(&pbp_page(2026), 404, "")
            .with(&format!("/files/zip/cy2027-landscape-{release}.zip"), 200, fs::read(path).unwrap())
    }

    fn names(db: &RefCell<Connection>) -> Vec<String> {
        let db = db.borrow();
        let mut statement =
            db.prepare("SELECT name FROM cms_plan WHERE plan_year = 2027 ORDER BY name").unwrap();
        statement.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    }

    fn states(list: &[&str]) -> Option<BTreeSet<String>> {
        Some(list.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn customers_states_come_from_their_county_or_every_county_their_zip_can_be_in() {
        let mut db = memory();
        let save = |db: &mut Connection, patch| {
            crate::records::customers::save(db, None, patch, None, None).unwrap()
        };
        save(&mut db, crate::row! { "name" => "Ann", "county_fips" => "39165" });
        save(&mut db, crate::row! { "name" => "Bea", "zip" => "15213" });
        save(&mut db, crate::row! { "name" => "Cal" });
        assert_eq!(customer_states(&db).unwrap(), states(&["39", "42"]).unwrap());
        // The Mac keeps every state, so it sends no list.
        assert_eq!(status(&db).unwrap().states, None);
        assert!(set_more(&db, &["99".into()]).is_err(), "not a state");
        assert_eq!(set_more(&db, &["06".into()]).unwrap().more, ["06"]);
    }

    #[test]
    fn an_iphone_keeps_only_its_customers_states_and_adds_a_state_when_one_is_wanted() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let web = two_states("202611");
        let at = |n, wanted| check_states(&db, &web, temp.path(), n, day(NOV), true, None, wanted).unwrap();

        let first = at(1, states(&["39"]));
        assert_eq!(first.imported.len(), 1);
        assert_eq!(names(&db), ["Ohio Gold"], "only the plan sold in Ohio");
        assert_eq!(scope(&db.borrow(), 2027).unwrap(), states(&["39"]));
        let areas = count(&db.borrow(), "SELECT count(*) FROM cms_area WHERE county_fips NOT LIKE '39%'", []);
        assert_eq!(areas.unwrap(), 0);

        // Same files, same states: nothing is downloaded again.
        let gets = web.gets().len();
        assert_eq!(at(2, states(&["39"])).unchanged, [2027]);
        assert_eq!(web.gets().len() - gets, 2, "only the two pages");

        // A customer in Pennsylvania: the same release is read again for both states.
        let both = at(3, states(&["39", "42"]));
        assert_eq!(both.imported.len(), 1);
        assert_eq!(names(&db), ["Ohio Gold", "Penn Silver"]);

        // Fewer states later never drops data the iPhone has, and is no loss to review.
        let fewer = at(4, states(&["42"]));
        assert_eq!(fewer.unchanged, [2027]);
        assert!(fewer.status.reviews.is_empty());
        assert_eq!(names(&db), ["Ohio Gold", "Penn Silver"]);

        // No customer with a place: nothing to download, and the page says why.
        let none = at(5, states(&[]));
        assert_eq!(none.status.failure.as_deref(), Some("no_states"));
        assert_eq!(names(&db), ["Ohio Gold", "Penn Silver"], "data stays");
    }

    #[test]
    fn data_for_every_state_stays_whole_on_an_iphone() {
        let db = on(memory());
        let temp = tempfile::tempdir().unwrap();
        let web = two_states("202611");
        // A Landscape zip imported from a file, or a download made before, covers every state.
        check_states(&db, &web, temp.path(), 1, day(NOV), true, None, None).unwrap();
        assert_eq!(names(&db).len(), 2);
        let later = check_states(&db, &web, temp.path(), 2, day(NOV), true, None, states(&["39"])).unwrap();
        assert_eq!(later.unchanged, [2027]);
        let newer = two_states("202612");
        let next = check_states(&db, &newer, temp.path(), 3, day(NOV), true, None, states(&["39"])).unwrap();
        assert_eq!(next.imported.len(), 1);
        assert_eq!(names(&db).len(), 2, "a new release keeps every state too");
        assert_eq!(scope(&db.borrow(), 2027).unwrap(), None);
    }
}
