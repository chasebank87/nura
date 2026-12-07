//! Market news and CMS market files (spec §8.1, §8.2). Off until the user turns on "Market news" on this
//! device. Then, after each unlock, Rust checks the feeds at most every 6 hours and the CMS files once a new
//! month's or year's release is due, through `swift/shared/PublicFetch.swift`, and keeps what it reads in the
//! public cache (`records::market`), outside the vault.
//!
//! A request holds a fixed address and this device's cached ETag and Last-Modified. Nothing from the vault
//! reaches it, so it is the same for every vault and every user.
//!
//! - `fetch` checks addresses and bridges to Swift.
//! - `rss`, `federal` and `files` read the newsroom feed, the Federal Register's answer and the CMS files.
//! - `gazetteer` tags items with states, counties, carriers and contract ids.
//! - `quarantine` summarizes new items in a call with no tools and no book data, while the assistant is on.
//! - `domains` holds each state's insurance department domain for `web_research` (ticket 19).

pub mod domains;
pub mod federal;
pub mod fetch;
pub mod files;
pub mod gazetteer;
pub mod quarantine;
pub mod rss;
mod xml;

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;

use self::fetch::{
    Checked, ENROLLMENT, FEDERAL_REGISTER, Failure, Fetch, Get, HUB, Host, NEWSROOM, PENETRATION, STARS,
};
use crate::{
    app::{App, Shared, blocking},
    error::{AppError, Reason, Result, invalid},
    records::{
        market::{Cache, FeedState, NewsItem},
        settings,
    },
};

/// The switch on this device. Off unless it is `"1"`. Like every `ai.*` key but the listed ones, it doesn't
/// sync, so each device opts in on its own.
pub const SWITCH: &str = "ai.news";
/// The states the user added under Settings › Market news, as USPS codes joined by commas. Device-only.
pub const STATES: &str = "ai.news_states";
/// Failed checks in a row after which a feed is stale.
pub const STALE_AFTER: i64 = 3;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;

/// The sources Nura reads, in the order a check runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Feed {
    CmsNewsroom,
    FederalRegister,
    Enrollment,
    Penetration,
    Crosswalk,
    StarRatings,
}

impl Feed {
    pub const ALL: [Feed; 6] = [
        Feed::CmsNewsroom,
        Feed::FederalRegister,
        Feed::Enrollment,
        Feed::Penetration,
        Feed::Crosswalk,
        Feed::StarRatings,
    ];

    /// Its key in the cache, and its news items' `source`.
    pub fn key(self) -> &'static str {
        match self {
            Feed::CmsNewsroom => "cms_newsroom",
            Feed::FederalRegister => "federal_register",
            Feed::Enrollment => "enrollment",
            Feed::Penetration => "penetration",
            Feed::Crosswalk => "crosswalk",
            Feed::StarRatings => "star_ratings",
        }
    }

    /// Its name in Settings, as in "CMS newsroom: couldn't check since {date}".
    pub fn label(self) -> &'static str {
        match self {
            Feed::CmsNewsroom => "CMS newsroom",
            Feed::FederalRegister => "Federal Register",
            Feed::Enrollment => "CMS enrollment files",
            Feed::Penetration => "CMS penetration files",
            Feed::Crosswalk => "CMS plan crosswalk",
            Feed::StarRatings => "CMS Star Ratings data",
        }
    }
}

// ---- Settings ----

pub fn on(db: &Connection) -> Result<bool> {
    Ok(settings::get(db, SWITCH)?.as_deref() == Some("1"))
}

pub fn turn(db: &Connection, on: bool) -> Result<()> {
    settings::set(db, SWITCH, if on { "1" } else { "0" })
}

/// The states the user added, in the order they were added.
pub fn states(db: &Connection) -> Result<Vec<String>> {
    Ok(settings::get(db, STATES)?
        .unwrap_or_default()
        .split(',')
        .filter(|s| domains::department(s).is_some())
        .map(str::to_owned)
        .collect())
}

/// Replaces the added states. Each must be a state with an insurance department in Nura's table.
pub fn set_states(db: &Connection, states: &[String]) -> Result<()> {
    let mut kept: Vec<&str> = vec![];
    for state in states {
        if domains::department(state).is_none() {
            return invalid("states", Reason::NotAllowed);
        }
        if !kept.contains(&state.as_str()) {
            kept.push(state);
        }
    }
    settings::set(db, STATES, &kept.join(","))
}

/// The insurance department domains of the added states, which join `web_research`'s allowed domains.
pub fn research_domains(db: &Connection) -> Result<Vec<&'static str>> {
    Ok(states(db)?.iter().filter_map(|s| domains::department(s)).collect())
}

/// The cache the tools and the digest read: none while Market news is off on this device, or before
/// anything was fetched.
pub fn cache_at(db: &Connection, folder: Option<&Path>) -> Result<Option<Cache>> {
    match folder {
        Some(folder) if on(db)? => Cache::existing(folder),
        _ => Ok(None),
    }
}

/// Whether a feed failed three times in a row. The news tools then return `stale`.
pub fn stale(cache: &Cache, feed: Feed) -> Result<bool> {
    Ok(cache.feed(feed.key())?.failures >= STALE_AFTER)
}

// ---- Status ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeedView {
    pub feed: Feed,
    pub label: &'static str,
    pub checked: Option<i64>,
    pub succeeded: Option<i64>,
    pub stale: bool,
    /// For a stale feed: the last time it worked, or the first failure when it never did.
    pub since: Option<i64>,
}

/// What Settings › Market news shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub on: bool,
    /// The hosts the consent dialog lists.
    pub hosts: [&'static str; 2],
    pub states: Vec<String>,
    pub feeds: Vec<FeedView>,
}

pub fn status(db: &Connection, cache: Option<&Cache>) -> Result<Status> {
    let mut feeds = vec![];
    for feed in Feed::ALL {
        let state = match cache {
            Some(cache) => cache.feed(feed.key())?,
            None => FeedState::default(),
        };
        let stale = state.failures >= STALE_AFTER;
        feeds.push(FeedView {
            feed,
            label: feed.label(),
            checked: state.checked,
            succeeded: state.succeeded,
            stale,
            since: stale.then(|| state.succeeded.or(state.failing_since)).flatten(),
        });
    }
    Ok(Status {
        on: on(db)?,
        hosts: [Host::CmsGov.name(), Host::FederalRegister.name()],
        states: states(db)?,
        feeds,
    })
}

// ---- Checking ----

/// The month whose CMS files should be out: this month's from the 15th, last month's before.
fn expected_month(today: NaiveDate) -> String {
    let at = if today.day() >= 15 { today } else { today - chrono::Months::new(1) };
    format!("{:04}-{:02}", at.year(), at.month())
}

/// The year whose Star Ratings and crosswalk should be out: next year's from October, this year's before.
fn expected_year(today: NaiveDate) -> String {
    (today.year() + i32::from(today.month() >= 10)).to_string()
}

/// Whether a feed's check is due. Feeds run at most every 6 hours. A CMS file runs only while the cache
/// lacks the release that should be out, at most daily for a monthly file and weekly for a yearly one, or
/// daily after a failure.
fn due(feed: Feed, state: &FeedState, now: i64, today: NaiveDate) -> bool {
    let waited = |wait: i64| state.checked.is_none_or(|at| at > now || now - at >= wait);
    let behind = |expected: String| state.release.as_ref().is_none_or(|r| *r < expected);
    let retry = if state.failures > 0 { DAY } else { WEEK };
    match feed {
        Feed::CmsNewsroom | Feed::FederalRegister => waited(6 * HOUR),
        Feed::Enrollment | Feed::Penetration => behind(expected_month(today)) && waited(DAY),
        Feed::Crosswalk | Feed::StarRatings => behind(expected_year(today)) && waited(retry),
    }
}

/// Why a feed's run stopped.
enum Stop {
    /// A request or a body failed. The run counts toward the feed going stale.
    Failed,
    /// The user turned Market news off.
    Off,
    App(AppError),
}

impl From<Failure> for Stop {
    fn from(_: Failure) -> Self {
        Stop::Failed
    }
}

impl From<AppError> for Stop {
    fn from(e: AppError) -> Self {
        Stop::App(e)
    }
}

type Step<T> = std::result::Result<T, Stop>;

/// One feed's run: every request goes through `ask`, so turning Market news off stops the next one. The
/// validators of what it read are kept only once the whole feed worked, so a failed download is asked for
/// again in full.
struct Run<'a> {
    on: &'a dyn Fn() -> Result<bool>,
    cache: &'a Cache,
    web: &'a dyn Fetch,
    today: NaiveDate,
    seen: Vec<(String, Option<String>, Option<String>)>,
}

impl Run<'_> {
    /// A GET. `conditional` sends this device's validators, so an unchanged page answers 304.
    fn ask(&mut self, at: Checked, conditional: bool) -> Step<Option<Vec<u8>>> {
        if !(self.on)()? {
            return Err(Stop::Off);
        }
        let (etag, modified) = if conditional { self.cache.validators(&at.address())? } else { (None, None) };
        let address = at.address();
        let reply = self.web.get(&Get { at, etag, modified })?;
        match reply.status {
            304 if conditional => Ok(None),
            200 => {
                self.seen.push((address, reply.etag, reply.modified));
                Ok(Some(reply.body))
            }
            _ => Err(Failure::Status.into()),
        }
    }

    fn page(&mut self, at: Checked, conditional: bool) -> Step<Option<String>> {
        Ok(self.ask(at, conditional)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    fn cms(path: &str) -> Step<Checked> {
        Checked::new(Host::CmsGov, path).ok_or(Stop::Failed)
    }

    /// Runs one feed. `Some` is the release the cache now holds; `None` means nothing changed.
    fn feed(&mut self, feed: Feed, stored: Option<&str>) -> Step<Option<String>> {
        match feed {
            Feed::CmsNewsroom => self.newsroom(),
            Feed::FederalRegister => self.federal(),
            Feed::Enrollment => self.monthly(feed, ENROLLMENT, "ma-enrollment-scc", stored),
            Feed::Penetration => self.monthly(feed, PENETRATION, "ma-state-county-penetration", stored),
            Feed::Crosswalk => self.crosswalk(stored),
            Feed::StarRatings => self.stars(stored),
        }
    }

    fn put_news(&self, items: Vec<NewsItem>) -> Step<()> {
        Ok(self.cache.put_news(&items, self.today)?)
    }

    fn newsroom(&mut self) -> Step<Option<String>> {
        let Some(text) = self.page(Self::cms(NEWSROOM)?, true)? else { return Ok(None) };
        let items = rss::parse(&text).ok_or(Failure::Unreadable)?;
        let items = items
            .into_iter()
            .map(|i| NewsItem {
                source: Feed::CmsNewsroom.key().to_owned(),
                kind: i.kind.to_owned(),
                tags: gazetteer::tag(&i.title, &i.summary),
                url: i.url,
                title: i.title,
                published: i.published,
                summary: i.summary,
                effective: None,
                comments_close: None,
            })
            .collect();
        self.put_news(items)?;
        Ok(None)
    }

    fn federal(&mut self) -> Step<Option<String>> {
        let at = Checked::new(Host::FederalRegister, FEDERAL_REGISTER).ok_or(Failure::Refused)?;
        let Some(text) = self.page(at, true)? else { return Ok(None) };
        let documents = federal::parse(&text).ok_or(Failure::Unreadable)?;
        let items = documents
            .into_iter()
            .map(|d| NewsItem {
                source: Feed::FederalRegister.key().to_owned(),
                kind: d.kind.to_owned(),
                tags: gazetteer::tag(&d.title, &d.summary),
                url: d.url,
                title: d.title,
                published: d.published,
                summary: d.summary,
                effective: d.effective,
                comments_close: d.comments_close,
            })
            .collect();
        self.put_news(items)?;
        Ok(None)
    }

    /// The zip at an address, and the CSVs in it whose names pass `test`.
    fn csvs(&mut self, zip: Checked, test: impl Fn(&str) -> bool) -> Step<Vec<(String, String)>> {
        let body = self.ask(zip, false)?.ok_or(Failure::Status)?;
        let found = files::csvs(&body, test).ok_or(Failure::Unreadable)?;
        if found.is_empty() {
            return Err(Failure::Unreadable.into());
        }
        Ok(found)
    }

    /// A monthly file: its index links each month's release page, and the newest page links the zip.
    fn monthly(&mut self, feed: Feed, index: &str, name: &str, stored: Option<&str>) -> Step<Option<String>> {
        let Some(html) = self.page(Self::cms(index)?, true)? else { return Ok(None) };
        let mark = if feed == Feed::Enrollment { "enrollment" } else { "penetration" };
        let is_zip = |n: &str| n.contains(mark) && files::month_in(n).is_some();
        let pages = files::pages(&html, |n| n.starts_with(name));
        let (month, zip) = match files::newest_month(pages) {
            Some((month, page)) => {
                if stored.is_some_and(|s| s >= month.as_str()) {
                    return Ok(None);
                }
                let page = self.page(page, false)?.ok_or(Failure::Status)?;
                let zip =
                    files::zips(&page, |n| n.contains(mark)).into_iter().next().ok_or(Failure::Moved)?;
                (month, zip)
            }
            None => files::newest_month(files::zips(&html, is_zip)).ok_or(Failure::Moved)?,
        };
        if stored.is_some_and(|s| s >= month.as_str()) {
            return Ok(None);
        }
        let csvs = self.csvs(zip, |_| true)?;
        match feed {
            Feed::Enrollment => {
                let rows = csvs.iter().find_map(|(_, t)| files::enrollment(t)).ok_or(Failure::Unreadable)?;
                self.cache.put_enrollment(&month, &rows)?;
            }
            _ => {
                let rows = csvs.iter().find_map(|(_, t)| files::penetration(t)).ok_or(Failure::Unreadable)?;
                self.cache.put_penetration(&month, &rows)?;
            }
        }
        Ok(Some(month))
    }

    /// The plan crosswalk: a zip the hub links, or one on a crosswalk page under it.
    fn crosswalk(&mut self, stored: Option<&str>) -> Step<Option<String>> {
        let Some(html) = self.page(Self::cms(HUB)?, true)? else { return Ok(None) };
        let is_zip = |n: &str| n.contains("crosswalk");
        let mut found = files::newest_year(files::zips(&html, is_zip));
        if found.is_none()
            && let Some(page) = files::pages(&html, is_zip).into_iter().next()
        {
            let page = self.page(page, false)?.ok_or(Failure::Status)?;
            found = files::newest_year(files::zips(&page, is_zip));
        }
        let (year, zip) = found.ok_or(Failure::Moved)?;
        if stored.is_some_and(|s| s >= year.to_string().as_str()) {
            return Ok(None);
        }
        let csvs = self.csvs(zip, |_| true)?;
        let rows = csvs.iter().find_map(|(_, t)| files::crosswalk(t)).ok_or(Failure::Unreadable)?;
        self.cache.put_crosswalk(year, &rows)?;
        Ok(Some(year.to_string()))
    }

    /// The Star Ratings data tables: the measure stars and CMS's low-performing list.
    fn stars(&mut self, stored: Option<&str>) -> Step<Option<String>> {
        let Some(html) = self.page(Self::cms(STARS)?, true)? else { return Ok(None) };
        let is_zip = |n: &str| n.contains("star-ratings-data-table") || n.contains("star_ratings_data_table");
        let (year, zip) = files::newest_year(files::zips(&html, is_zip)).ok_or(Failure::Moved)?;
        if stored.is_some_and(|s| s >= year.to_string().as_str()) {
            return Ok(None);
        }
        let csvs = self.csvs(zip, |_| true)?;
        let named = |words: &[&str]| {
            csvs.iter().find(|(n, _)| {
                let n = n.to_ascii_lowercase().replace(['_', '-'], " ");
                words.iter().any(|w| n.contains(w))
            })
        };
        let measures =
            named(&["measure stars"]).and_then(|(_, t)| files::measures(t)).ok_or(Failure::Unreadable)?;
        let low = named(&["low performing", "lpi"]).and_then(|(_, t)| files::low_performing(t));
        self.cache.put_stars(year, &measures, low.as_deref())?;
        Ok(Some(year.to_string()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// False when Market news is off, or another check is running.
    pub ran: bool,
    pub busy: bool,
    pub checked: Vec<Feed>,
    pub failed: Vec<Feed>,
    /// Whether the news quarantine summarized new items this time, while the assistant is on.
    pub summarized: bool,
}

/// Checks each due feed. `on` reads the switch before every request, so turning Market news off stops the
/// next one, and nothing at all is asked while it is off.
pub fn check(
    on: &dyn Fn() -> Result<bool>,
    cache: &Cache,
    web: &dyn Fetch,
    now: i64,
    today: NaiveDate,
) -> Result<Outcome> {
    let mut outcome = Outcome::default();
    if !on()? {
        return Ok(outcome);
    }
    outcome.ran = true;
    for feed in Feed::ALL {
        let state = cache.feed(feed.key())?;
        if !due(feed, &state, now, today) {
            continue;
        }
        let mut run = Run { on, cache, web, today, seen: vec![] };
        match run.feed(feed, state.release.as_deref()) {
            Ok(release) => {
                for (address, etag, modified) in &run.seen {
                    cache.set_validators(address, etag.as_deref(), modified.as_deref())?;
                }
                cache.succeeded(feed.key(), now, release.as_deref())?;
                outcome.checked.push(feed);
            }
            Err(Stop::Failed) => {
                cache.failed(feed.key(), now)?;
                outcome.failed.push(feed);
            }
            Err(Stop::Off) => break,
            Err(Stop::App(e)) => return Err(e),
        }
    }
    Ok(outcome)
}

// ---- Commands ----

/// One check at a time, whichever window asked.
static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running;

impl Running {
    fn take() -> Option<Self> {
        (!RUNNING.swap(true, Ordering::SeqCst)).then_some(Self)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

fn run_check(s: &Shared, epoch: u64) -> Result<Outcome> {
    let switch = || -> Result<bool> {
        let vault = s.vault();
        if s.epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Locked);
        }
        on(vault.require_open()?)
    };
    if !switch()? {
        return Ok(Outcome::default());
    }
    let Some(_one) = Running::take() else { return Ok(Outcome { busy: true, ..Outcome::default() }) };
    let folder = s.vault().root().to_path_buf();
    let cache = Cache::open(&folder)?;
    let now = crate::vault::attempts::now() as i64;
    let mut outcome = check(&switch, &cache, &fetch::Swift, now, crate::records::today())?;
    if switch()? {
        let alive = || s.epoch.load(Ordering::SeqCst) == epoch;
        let wait = |d: std::time::Duration| {
            if d > std::time::Duration::from_secs(30) {
                return false;
            }
            std::thread::sleep(d);
            true
        };
        let env = crate::ai::structured::Env {
            db: s,
            transport: &crate::ai::transport::OpenRouter,
            catalog: &crate::ai::transport::CATALOG,
            today: crate::records::today(),
            now,
            alive: &alive,
            wait: &wait,
        };
        // A failed summary run never fails the feed check: its items keep the publisher's summary.
        outcome.summarized = quarantine::run(&env, &cache).is_ok_and(|ran| ran.summarized > 0);
    }
    Ok(outcome)
}

fn read_status(s: &Shared) -> Result<Status> {
    let vault = s.vault();
    let cache = Cache::existing(vault.root())?;
    status(vault.require_open()?, cache.as_ref())
}

#[tauri::command]
pub async fn market_news_status(shared: App<'_>) -> Result<Status> {
    blocking(&shared, |s, _| read_status(s)).await
}

/// Turns Market news on or off for this device. The page asks for consent before it turns it on. Off
/// keeps the cache, and the tools stop reading it.
#[tauri::command]
pub async fn market_news_turn(shared: App<'_>, on: bool) -> Result<Status> {
    blocking(&shared, move |s, _| {
        turn(s.vault().require_open()?, on)?;
        read_status(s)
    })
    .await
}

#[tauri::command]
pub async fn market_news_states(shared: App<'_>, states: Vec<String>) -> Result<Status> {
    blocking(&shared, move |s, _| {
        set_states(s.vault().require_open()?, &states)?;
        read_status(s)
    })
    .await
}

/// The check after unlock, and after the user turns Market news on. It asks nothing while it is off.
#[tauri::command]
pub async fn market_news_check(shared: App<'_>) -> Result<Outcome> {
    blocking(&shared, run_check).await
}

#[cfg(test)]
pub(crate) mod tests;
