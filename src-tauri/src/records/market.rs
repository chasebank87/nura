//! The public cache: Medicare news and CMS market files that Nura fetched from public hosts (spec §5.4,
//! §8.2). It is a separate SQLite file in the app folder, beside the vault folder, so a vault backup never
//! carries it and every device builds its own. It holds public data only: titles, links, dates, the feed's own
//! summary, tags from the gazetteer and CMS's published counts. No article bodies, and nothing from the book.
//!
//! The fetch state lives here too, so a request's conditional headers depend on this device's cache, never on
//! the vault that is open.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::error::Result;

/// The cache's file name in the app folder. The vault is in `vault/` next to it.
pub const FILE: &str = "market.db";

/// How long news items stay, in days.
const NEWS_DAYS: i64 = 400;
/// How many months of enrollment and penetration files stay: a year and the month before it.
const MONTHS: i64 = 13;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS feed (
    feed TEXT PRIMARY KEY,
    release TEXT,
    checked INTEGER,
    succeeded INTEGER,
    failures INTEGER NOT NULL DEFAULT 0,
    failing_since INTEGER
);
CREATE TABLE IF NOT EXISTS fetched (
    address TEXT PRIMARY KEY,
    etag TEXT,
    modified TEXT
);
CREATE TABLE IF NOT EXISTS news_item (
    url TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    published TEXT NOT NULL,
    summary TEXT NOT NULL,
    effective TEXT,
    comments_close TEXT,
    states TEXT NOT NULL,
    counties TEXT NOT NULL,
    carriers TEXT NOT NULL,
    contracts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS news_summary (
    url TEXT PRIMARY KEY,
    outcome TEXT NOT NULL,
    summary TEXT,
    topics TEXT NOT NULL DEFAULT '',
    states TEXT NOT NULL DEFAULT '',
    counties TEXT NOT NULL DEFAULT '',
    carriers TEXT NOT NULL DEFAULT '',
    at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS cms_market_enrollment (
    month TEXT NOT NULL,
    state TEXT NOT NULL,
    county_fips TEXT NOT NULL,
    contract TEXT NOT NULL,
    organization TEXT NOT NULL,
    parent TEXT NOT NULL,
    plan_type TEXT NOT NULL,
    enrolled INTEGER,
    PRIMARY KEY (month, county_fips, contract)
);
CREATE TABLE IF NOT EXISTS cms_market_penetration (
    month TEXT NOT NULL,
    state TEXT NOT NULL,
    county_fips TEXT NOT NULL,
    county_name TEXT NOT NULL,
    eligibles INTEGER,
    enrolled INTEGER,
    penetration REAL,
    PRIMARY KEY (month, county_fips)
);
CREATE TABLE IF NOT EXISTS star_measure (
    year INTEGER NOT NULL,
    contract TEXT NOT NULL,
    measure TEXT NOT NULL,
    name TEXT NOT NULL,
    stars INTEGER,
    note TEXT,
    PRIMARY KEY (year, contract, measure)
);
CREATE TABLE IF NOT EXISTS star_low_performing (
    year INTEGER NOT NULL,
    contract TEXT NOT NULL,
    PRIMARY KEY (year, contract)
);
CREATE TABLE IF NOT EXISTS star_year (
    year INTEGER PRIMARY KEY,
    low_listed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS plan_crosswalk (
    year INTEGER NOT NULL,
    previous_contract TEXT NOT NULL,
    previous_plan TEXT NOT NULL,
    previous_segment TEXT NOT NULL,
    current_contract TEXT,
    current_plan TEXT,
    current_segment TEXT,
    status TEXT NOT NULL,
    PRIMARY KEY (year, previous_contract, previous_plan, previous_segment)
);
";

/// A news item as the cache keeps it. `source` is `cms_newsroom` or `federal_register`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewsItem {
    pub source: String,
    /// `press_release` for the newsroom, or the Federal Register type: `RULE`, `PRORULE` or `NOTICE`.
    pub kind: String,
    pub url: String,
    pub title: String,
    pub published: NaiveDate,
    /// The feed's own summary or abstract, as published.
    pub summary: String,
    pub effective: Option<NaiveDate>,
    pub comments_close: Option<NaiveDate>,
    pub tags: Tags,
}

/// What the gazetteer found in an item's title and summary, matched on the device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tags {
    /// USPS codes.
    pub states: Vec<String>,
    /// County FIPS codes.
    pub counties: Vec<String>,
    /// Carrier names from the gazetteer's list.
    pub carriers: Vec<String>,
    /// CMS contract ids, such as `H1234`.
    pub contracts: Vec<String>,
}

/// What the news quarantine made of an item: its own topics and places, and a summary of public news only.
/// It holds public data, like the item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub topics: Vec<String>,
    pub states: Vec<String>,
    pub counties: Vec<String>,
    pub carriers: Vec<String>,
    pub summary: String,
}

/// One row of the Monthly MA Enrollment by State/County/Contract file.
#[derive(Debug, Clone, PartialEq)]
pub struct Enrollment {
    pub state: String,
    pub county_fips: String,
    pub contract: String,
    pub organization: String,
    pub parent: String,
    pub plan_type: String,
    /// CMS leaves counts of 10 or fewer blank, and so does Nura.
    pub enrolled: Option<i64>,
}

/// One row of the MA State/County Penetration file.
#[derive(Debug, Clone, PartialEq)]
pub struct Penetration {
    pub state: String,
    pub county_fips: String,
    pub county_name: String,
    pub eligibles: Option<i64>,
    pub enrolled: Option<i64>,
    /// Percent, such as 48.3.
    pub penetration: Option<f64>,
}

/// One measure of one contract in the Star Ratings data tables.
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub contract: String,
    /// CMS's measure id, such as `C01` or `D03`.
    pub measure: String,
    pub name: String,
    /// Whole stars, 1 to 5.
    pub stars: Option<i64>,
    /// Why there are no stars: `too_new`, `not_enough_data` or `not_rated`.
    pub note: Option<String>,
}

/// One plan's line in the plan crosswalk from one year to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Crosswalk {
    /// Contract, plan and segment in the year before.
    pub previous: [String; 3],
    /// The plan it became, when it continues.
    pub current: Option<[String; 3]>,
    /// `renewal`, `consolidated`, `service_area_change`, `terminated` or `other`.
    pub status: String,
}

/// A feed's fetch state on this device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedState {
    pub feed: String,
    /// What the cache holds from it: a file's path, or the month or year of the data.
    pub release: Option<String>,
    pub checked: Option<i64>,
    pub succeeded: Option<i64>,
    /// Failed checks in a row.
    pub failures: i64,
    /// The first failure of the current run of failures.
    pub failing_since: Option<i64>,
}

/// The open cache file.
pub struct Cache(Connection);

fn list(values: &[String]) -> String {
    values.join(",")
}

fn unlist(text: String) -> Vec<String> {
    text.split(',').filter(|v| !v.is_empty()).map(str::to_owned).collect()
}

fn day(text: Option<String>) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&text?, "%Y-%m-%d").ok()
}

impl Cache {
    /// The cache file in an app folder.
    pub fn path(root: &Path) -> PathBuf {
        root.join(FILE)
    }

    /// Opens the cache, making it if it isn't there.
    pub fn open(root: &Path) -> Result<Self> {
        let db = Connection::open(Self::path(root))?;
        Self::ready(db)
    }

    /// Opens the cache to read, or `None` when nothing was ever fetched on this device.
    pub fn existing(root: &Path) -> Result<Option<Self>> {
        let path = Self::path(root);
        if !path.is_file() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Ok(Some(Self::ready(Connection::open_with_flags(path, flags)?)?))
    }

    /// An empty cache in memory, for tests.
    #[cfg(test)]
    pub fn memory() -> Result<Self> {
        Self::ready(Connection::open_in_memory()?)
    }

    fn ready(db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode = WAL;")?;
        db.execute_batch(SCHEMA)?;
        Ok(Cache(db))
    }

    /// The connection, for the egress-class check of its schema.
    #[cfg(test)]
    pub fn connection(&self) -> &Connection {
        &self.0
    }

    // ---- Fetch state ----

    pub fn feed(&self, feed: &str) -> Result<FeedState> {
        let found = self
            .0
            .query_row(
                "SELECT release, checked, succeeded, failures, failing_since FROM feed WHERE feed = ?1",
                [feed],
                |r| {
                    Ok(FeedState {
                        feed: feed.to_owned(),
                        release: r.get(0)?,
                        checked: r.get(1)?,
                        succeeded: r.get(2)?,
                        failures: r.get(3)?,
                        failing_since: r.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(found.unwrap_or_else(|| FeedState { feed: feed.to_owned(), ..FeedState::default() }))
    }

    /// Records a check that worked. `release` replaces the stored one when given.
    pub fn succeeded(&self, feed: &str, now: i64, release: Option<&str>) -> Result<()> {
        self.0.execute(
            "INSERT INTO feed (feed, release, checked, succeeded, failures) VALUES (?1, ?2, ?3, ?3, 0)
             ON CONFLICT (feed) DO UPDATE SET release = coalesce(excluded.release, release),
             checked = excluded.checked, succeeded = excluded.succeeded, failures = 0, failing_since = NULL",
            params![feed, release, now],
        )?;
        Ok(())
    }

    /// Records a check that failed. The run of failures keeps its first time.
    pub fn failed(&self, feed: &str, now: i64) -> Result<()> {
        self.0.execute(
            "INSERT INTO feed (feed, checked, failures, failing_since) VALUES (?1, ?2, 1, ?2)
             ON CONFLICT (feed) DO UPDATE SET checked = excluded.checked, failures = failures + 1,
             failing_since = coalesce(failing_since, excluded.failing_since)",
            params![feed, now],
        )?;
        Ok(())
    }

    /// The ETag and Last-Modified of the last body read from an address.
    pub fn validators(&self, address: &str) -> Result<(Option<String>, Option<String>)> {
        let found = self
            .0
            .query_row("SELECT etag, modified FROM fetched WHERE address = ?1", [address], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        Ok(found.unwrap_or((None, None)))
    }

    pub fn set_validators(&self, address: &str, etag: Option<&str>, modified: Option<&str>) -> Result<()> {
        self.0.execute(
            "INSERT INTO fetched VALUES (?1, ?2, ?3)
             ON CONFLICT (address) DO UPDATE SET etag = excluded.etag, modified = excluded.modified",
            params![address, etag, modified],
        )?;
        Ok(())
    }

    // ---- News ----

    /// Adds new items and updates known ones by URL. Items older than about 13 months go.
    pub fn put_news(&self, items: &[NewsItem], today: NaiveDate) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        for item in items {
            tx.execute(
                "INSERT INTO news_item VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT (url) DO UPDATE SET source = excluded.source, kind = excluded.kind,
                 title = excluded.title, published = excluded.published, summary = excluded.summary,
                 effective = excluded.effective, comments_close = excluded.comments_close,
                 states = excluded.states, counties = excluded.counties, carriers = excluded.carriers,
                 contracts = excluded.contracts",
                params![
                    item.url,
                    item.source,
                    item.kind,
                    item.title,
                    item.published.to_string(),
                    item.summary,
                    item.effective.map(|d| d.to_string()),
                    item.comments_close.map(|d| d.to_string()),
                    list(&item.tags.states),
                    list(&item.tags.counties),
                    list(&item.tags.carriers),
                    list(&item.tags.contracts),
                ],
            )?;
        }
        let oldest = today - chrono::Days::new(NEWS_DAYS as u64);
        tx.execute("DELETE FROM news_item WHERE published < ?1", [oldest.to_string()])?;
        tx.execute("DELETE FROM news_summary WHERE url NOT IN (SELECT url FROM news_item)", [])?;
        tx.commit()?;
        Ok(())
    }

    /// Items from one source, or from both, published on or after `since`, newest first.
    pub fn news(&self, source: Option<&str>, since: NaiveDate) -> Result<Vec<NewsItem>> {
        let mut stmt = self.0.prepare(
            "SELECT source, kind, url, title, published, summary, effective, comments_close, states, counties,
             carriers, contracts FROM news_item WHERE (?1 IS NULL OR source = ?1) AND published >= ?2
             ORDER BY published DESC, url",
        )?;
        let rows = stmt.query_map(params![source, since.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                [r.get::<_, String>(8)?, r.get(9)?, r.get(10)?, r.get(11)?],
            ))
        })?;
        let mut out = vec![];
        for row in rows {
            let (source, kind, url, title, published, summary, effective, close, [s, c, ca, co]) = row?;
            let Some(published) = day(Some(published)) else { continue };
            out.push(NewsItem {
                source,
                kind,
                url,
                title,
                published,
                summary,
                effective: day(effective),
                comments_close: day(close),
                tags: Tags {
                    states: unlist(s),
                    counties: unlist(c),
                    carriers: unlist(ca),
                    contracts: unlist(co),
                },
            });
        }
        Ok(out)
    }

    // ---- The news quarantine ----

    /// Items published on or after `since` that the quarantine hasn't seen, newest first.
    pub fn unsummarized(&self, since: NaiveDate) -> Result<Vec<NewsItem>> {
        let seen: std::collections::BTreeSet<String> = {
            let mut stmt = self.0.prepare("SELECT url FROM news_summary")?;
            stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?
        };
        Ok(self.news(None, since)?.into_iter().filter(|i| !seen.contains(&i.url)).collect())
    }

    /// Keeps what the quarantine made of an item, or that its batch was dropped, so it isn't asked again.
    pub fn put_summary(&self, url: &str, summary: Option<&Summary>, at: i64) -> Result<()> {
        let empty = Summary::default();
        let s = summary.unwrap_or(&empty);
        self.0.execute(
            "INSERT INTO news_summary VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (url) DO UPDATE SET outcome = excluded.outcome, summary = excluded.summary,
             topics = excluded.topics, states = excluded.states, counties = excluded.counties,
             carriers = excluded.carriers, at = excluded.at",
            params![
                url,
                if summary.is_some() { "summarized" } else { "dropped" },
                summary.map(|s| s.summary.as_str()),
                list(&s.topics),
                list(&s.states),
                list(&s.counties),
                list(&s.carriers),
                at,
            ],
        )?;
        Ok(())
    }

    /// The quarantine's summary of an item. `None` when there is none, or its batch was dropped.
    pub fn summary(&self, url: &str) -> Result<Option<Summary>> {
        let found = self
            .0
            .query_row(
                "SELECT summary, topics, states, counties, carriers FROM news_summary
                 WHERE url = ?1 AND outcome = 'summarized' AND summary IS NOT NULL",
                [url],
                |r| {
                    Ok(Summary {
                        summary: r.get(0)?,
                        topics: unlist(r.get(1)?),
                        states: unlist(r.get(2)?),
                        counties: unlist(r.get(3)?),
                        carriers: unlist(r.get(4)?),
                    })
                },
            )
            .optional()?;
        Ok(found)
    }

    // ---- Enrollment and penetration ----

    /// Replaces one month of the enrollment file. Only the newest 13 months stay.
    pub fn put_enrollment(&self, month: &str, rows: &[Enrollment]) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM cms_market_enrollment WHERE month = ?1", [month])?;
        {
            let mut add = tx.prepare(
                "INSERT OR REPLACE INTO cms_market_enrollment VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for r in rows {
                add.execute(params![
                    month,
                    r.state,
                    r.county_fips,
                    r.contract,
                    r.organization,
                    r.parent,
                    r.plan_type,
                    r.enrolled
                ])?;
            }
        }
        tx.execute(
            "DELETE FROM cms_market_enrollment WHERE month NOT IN
             (SELECT DISTINCT month FROM cms_market_enrollment ORDER BY month DESC LIMIT ?1)",
            [MONTHS],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces one month of the penetration file. Only the newest 13 months stay.
    pub fn put_penetration(&self, month: &str, rows: &[Penetration]) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM cms_market_penetration WHERE month = ?1", [month])?;
        {
            let mut add = tx.prepare(
                "INSERT OR REPLACE INTO cms_market_penetration VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for r in rows {
                add.execute(params![
                    month,
                    r.state,
                    r.county_fips,
                    r.county_name,
                    r.eligibles,
                    r.enrolled,
                    r.penetration
                ])?;
            }
        }
        tx.execute(
            "DELETE FROM cms_market_penetration WHERE month NOT IN
             (SELECT DISTINCT month FROM cms_market_penetration ORDER BY month DESC LIMIT ?1)",
            [MONTHS],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The months the penetration file is stored for, newest first.
    pub fn penetration_months(&self) -> Result<Vec<String>> {
        let mut stmt =
            self.0.prepare("SELECT DISTINCT month FROM cms_market_penetration ORDER BY month DESC")?;
        let out = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(out)
    }

    /// One month's penetration rows for these counties.
    pub fn penetration(&self, month: &str, counties: &[String]) -> Result<Vec<Penetration>> {
        let mut stmt = self.0.prepare(
            "SELECT state, county_fips, county_name, eligibles, enrolled, penetration FROM cms_market_penetration
             WHERE month = ?1 AND county_fips = ?2",
        )?;
        let mut out = vec![];
        for county in counties {
            let found = stmt
                .query_row(params![month, county], |r| {
                    Ok(Penetration {
                        state: r.get(0)?,
                        county_fips: r.get(1)?,
                        county_name: r.get(2)?,
                        eligibles: r.get(3)?,
                        enrolled: r.get(4)?,
                        penetration: r.get(5)?,
                    })
                })
                .optional()?;
            out.extend(found);
        }
        Ok(out)
    }

    /// One month's enrollment rows for these counties, by county and then contract.
    pub fn enrollment(&self, month: &str, counties: &[String]) -> Result<Vec<Enrollment>> {
        let mut stmt = self.0.prepare(
            "SELECT state, county_fips, contract, organization, parent, plan_type, enrolled
             FROM cms_market_enrollment WHERE month = ?1 AND county_fips = ?2 ORDER BY contract",
        )?;
        let mut out = vec![];
        for county in counties {
            let rows = stmt.query_map(params![month, county], |r| {
                Ok(Enrollment {
                    state: r.get(0)?,
                    county_fips: r.get(1)?,
                    contract: r.get(2)?,
                    organization: r.get(3)?,
                    parent: r.get(4)?,
                    plan_type: r.get(5)?,
                    enrolled: r.get(6)?,
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    // ---- Star Ratings ----

    /// Replaces one year of the Star Ratings data tables: the measure-level stars and the contracts CMS
    /// flags low-performing. `low` is `None` when the zip had no low-performing list, so no contract is
    /// said to be off it.
    pub fn put_stars(&self, year: i64, measures: &[Measure], low: Option<&[String]>) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM star_measure WHERE year = ?1", [year])?;
        tx.execute("DELETE FROM star_low_performing WHERE year = ?1", [year])?;
        tx.execute("INSERT OR REPLACE INTO star_year VALUES (?1, ?2)", params![year, low.is_some()])?;
        {
            let mut add =
                tx.prepare("INSERT OR REPLACE INTO star_measure VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for m in measures {
                add.execute(params![year, m.contract, m.measure, m.name, m.stars, m.note])?;
            }
            let mut flag = tx.prepare("INSERT OR IGNORE INTO star_low_performing VALUES (?1, ?2)")?;
            for contract in low.unwrap_or_default() {
                flag.execute(params![year, contract])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether the tables for a year are stored.
    pub fn has_stars(&self, year: i64) -> Result<bool> {
        Ok(self
            .0
            .query_row("SELECT 1 FROM star_year WHERE year = ?1", [year], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// One contract's measures for a year, by measure id.
    pub fn measures(&self, year: i64, contract: &str) -> Result<Vec<Measure>> {
        let mut stmt = self.0.prepare(
            "SELECT contract, measure, name, stars, note FROM star_measure WHERE year = ?1 AND contract = ?2
             ORDER BY measure",
        )?;
        let out = stmt
            .query_map(params![year, contract], |r| {
                Ok(Measure {
                    contract: r.get(0)?,
                    measure: r.get(1)?,
                    name: r.get(2)?,
                    stars: r.get(3)?,
                    note: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(out)
    }

    /// Whether CMS lists a contract as low-performing in a year. `None` when the year's list isn't stored.
    pub fn low_performing(&self, year: i64, contract: &str) -> Result<Option<bool>> {
        let listed = self
            .0
            .query_row("SELECT low_listed FROM star_year WHERE year = ?1", [year], |r| r.get::<_, bool>(0))
            .optional()?;
        if listed != Some(true) {
            return Ok(None);
        }
        let found = self
            .0
            .query_row(
                "SELECT 1 FROM star_low_performing WHERE year = ?1 AND contract = ?2",
                params![year, contract],
                |_| Ok(()),
            )
            .optional()?;
        Ok(Some(found.is_some()))
    }

    // ---- Plan crosswalk ----

    /// Replaces the crosswalk into one year.
    pub fn put_crosswalk(&self, year: i64, rows: &[Crosswalk]) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM plan_crosswalk WHERE year = ?1", [year])?;
        {
            let mut add =
                tx.prepare("INSERT OR REPLACE INTO plan_crosswalk VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
            for r in rows {
                let [c, p, s] = &r.previous;
                let now = r.current.as_ref();
                add.execute(params![
                    year,
                    c,
                    p,
                    s,
                    now.map(|n| &n[0]),
                    now.map(|n| &n[1]),
                    now.map(|n| &n[2]),
                    r.status
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether the crosswalk into a year is stored.
    pub fn has_crosswalk(&self, year: i64) -> Result<bool> {
        let found = self
            .0
            .query_row("SELECT 1 FROM plan_crosswalk WHERE year = ?1 LIMIT 1", [year], |_| Ok(()))
            .optional()?;
        Ok(found.is_some())
    }

    /// The crosswalk line of a plan of the year before `year`, by contract, plan and segment.
    pub fn crosswalk(&self, year: i64, previous: &[String; 3]) -> Result<Option<Crosswalk>> {
        let found = self
            .0
            .query_row(
                "SELECT current_contract, current_plan, current_segment, status FROM plan_crosswalk
                 WHERE year = ?1 AND previous_contract = ?2 AND previous_plan = ?3 AND previous_segment = ?4",
                params![year, previous[0], previous[1], previous[2]],
                |r| {
                    let current: [Option<String>; 3] = [r.get(0)?, r.get(1)?, r.get(2)?];
                    Ok((current, r.get::<_, String>(3)?))
                },
            )
            .optional()?;
        Ok(found.map(|(current, status)| {
            let current = match current {
                [Some(c), Some(p), Some(s)] => Some([c, p, s]),
                _ => None,
            };
            Crosswalk { previous: previous.clone(), current, status }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_of_failures_keeps_its_first_time_and_a_success_clears_it() {
        let cache = Cache::memory().unwrap();
        assert_eq!(cache.feed("cms_newsroom").unwrap().failures, 0);
        cache.failed("cms_newsroom", 100).unwrap();
        cache.failed("cms_newsroom", 200).unwrap();
        let state = cache.feed("cms_newsroom").unwrap();
        assert_eq!((state.failures, state.failing_since, state.checked), (2, Some(100), Some(200)));
        cache.succeeded("cms_newsroom", 300, None).unwrap();
        let state = cache.feed("cms_newsroom").unwrap();
        assert_eq!((state.failures, state.failing_since, state.succeeded), (0, None, Some(300)));
    }

    #[test]
    fn only_13_months_of_market_files_stay() {
        let cache = Cache::memory().unwrap();
        let row = Penetration {
            state: "OH".into(),
            county_fips: "39165".into(),
            county_name: "Warren".into(),
            eligibles: Some(50_000),
            enrolled: None,
            penetration: None,
        };
        for m in 1..=15 {
            let month = format!("{}-{:02}", 2025 + (m - 1) / 12, (m - 1) % 12 + 1);
            cache.put_penetration(&month, std::slice::from_ref(&row)).unwrap();
        }
        let months = cache.penetration_months().unwrap();
        assert_eq!(months.len(), 13);
        assert_eq!(months[0], "2026-03");
        let found = cache.penetration("2026-03", &["39165".into()]).unwrap();
        assert_eq!(found, [row], "a blank count stays blank");
    }

    #[test]
    fn without_the_low_performing_list_no_contract_is_said_to_be_off_it() {
        let cache = Cache::memory().unwrap();
        assert_eq!(cache.low_performing(2027, "H0001").unwrap(), None);
        cache.put_stars(2027, &[], None).unwrap();
        assert!(cache.has_stars(2027).unwrap());
        assert_eq!(cache.low_performing(2027, "H0001").unwrap(), None);
        cache.put_stars(2027, &[], Some(&["H0003".to_owned()])).unwrap();
        assert_eq!(cache.low_performing(2027, "H0001").unwrap(), Some(false));
        assert_eq!(cache.low_performing(2027, "H0003").unwrap(), Some(true));
    }
}
