//! Market news on saved synthetic fixtures and a fake network. No test makes a request.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::{Cursor, Write},
    path::Path,
};

use chrono::NaiveDate;
use zip::write::SimpleFileOptions;

use super::{
    fetch::{
        Checked, ENROLLMENT, FEDERAL_REGISTER, Failure, Fetch, Get, HUB, Host, NEWSROOM, PENETRATION, Reply,
        STARS,
    },
    *,
};
use crate::{
    records::{market::Cache, settings},
    vault::db::memory,
};

pub(crate) const NEWSROOM_XML: &str = include_str!("fixtures/newsroom.xml");
const ENTITY_XML: &str = include_str!("fixtures/newsroom-entity.xml");
pub(crate) const REGISTER_JSON: &str = include_str!("fixtures/federal-register.json");
const ENROLLMENT_CSV: &str = include_str!("fixtures/scc-enrollment.csv");
const PENETRATION_CSV: &str = include_str!("fixtures/penetration.csv");
const CROSSWALK_CSV: &str = include_str!("fixtures/crosswalk.csv");
const MEASURES_CSV: &str = include_str!("fixtures/star-measures.csv");
const LOW_CSV: &str = include_str!("fixtures/star-low-performing.csv");

pub(crate) fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

pub(crate) const NOW: i64 = 1_796_644_800;

pub(crate) fn today() -> NaiveDate {
    day("2026-12-07")
}

/// A zip with these files.
pub(crate) fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, body) in files {
        out.start_file(*name, SimpleFileOptions::default()).unwrap();
        out.write_all(body.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn link(path: &str) -> String {
    format!("<a href=\"{path}\">x</a>")
}

/// A stand-in for www.cms.gov and www.federalregister.gov. A body's ETag is its length, so a request that
/// sends it back gets 304.
pub(crate) struct Site {
    answers: BTreeMap<(Host, String), Vec<u8>>,
    pub gets: RefCell<Vec<Get>>,
    pub down: Cell<bool>,
}

impl Site {
    fn with(mut self, host: Host, path: &str, body: impl Into<Vec<u8>>) -> Self {
        self.answers.insert((host, path.to_owned()), body.into());
        self
    }

    /// The paths asked for, in order.
    pub fn paths(&self) -> Vec<String> {
        self.gets.borrow().iter().map(|g| g.at.path().to_owned()).collect()
    }
}

impl Fetch for Site {
    fn get(&self, request: &Get) -> std::result::Result<Reply, Failure> {
        self.gets.borrow_mut().push(request.clone());
        if self.down.get() {
            return Err(Failure::Offline);
        }
        let Some(body) = self.answers.get(&(request.at.host(), request.at.path().to_owned())) else {
            return Ok(Reply { status: 404, etag: None, modified: None, body: vec![] });
        };
        let etag = Some(format!("\"{}\"", body.len()));
        if request.etag.is_some() && request.etag == etag {
            return Ok(Reply { status: 304, etag: None, modified: None, body: vec![] });
        }
        Ok(Reply {
            status: 200,
            etag,
            modified: Some("Mon, 30 Nov 2026 12:00:00 GMT".into()),
            body: body.clone(),
        })
    }
}

/// Every source, as saved fixtures behind the pages that link them.
pub(crate) fn site() -> Site {
    let scc = |m: &str| format!("{ENROLLMENT}/ma-enrollment-scc-{m}");
    let pen = |m: &str| format!("{HUB}/ma-state-county-penetration-{m}");
    let stars_zip = "/files/zip/2027-star-ratings-data-tables-oct-8-2026.zip";
    Site { answers: BTreeMap::new(), gets: RefCell::new(vec![]), down: Cell::new(false) }
        .with(Host::CmsGov, NEWSROOM, NEWSROOM_XML)
        .with(Host::FederalRegister, FEDERAL_REGISTER, REGISTER_JSON)
        .with(Host::CmsGov, ENROLLMENT, format!("{}{}", link(&scc("2026-10")), link(&scc("2026-11"))))
        .with(
            Host::CmsGov,
            &scc("2026-11"),
            format!(
                "{}{}",
                link("https://www.cms.gov/files/zip/scc-enrollment-ma-alt-2026-11-zip.zip"),
                link("https://www.cms.gov/files/zip/scc-enrollment-ma-2026-11-zip.zip")
            ),
        )
        .with(
            Host::CmsGov,
            "/files/zip/scc-enrollment-ma-2026-11-zip.zip",
            zip(&[("SCC_Enrollment_MA_2026_11.csv", ENROLLMENT_CSV)]),
        )
        .with(Host::CmsGov, PENETRATION, format!("{}{}", link(&pen("2026-11")), link(&pen("2026-10"))))
        .with(Host::CmsGov, &pen("2026-11"), link("/files/zip/ma-state-county-penetration-2026-11.zip"))
        .with(
            Host::CmsGov,
            "/files/zip/ma-state-county-penetration-2026-11.zip",
            zip(&[("State_County_Penetration_MA_2026_11.csv", PENETRATION_CSV)]),
        )
        .with(
            Host::CmsGov,
            HUB,
            format!(
                "{}{}",
                link("/files/zip/plan-crosswalk-2026.zip"),
                link("/files/zip/plan-crosswalk-2027.zip")
            ),
        )
        .with(
            Host::CmsGov,
            "/files/zip/plan-crosswalk-2027.zip",
            zip(&[("PlanCrosswalk2027.csv", CROSSWALK_CSV)]),
        )
        .with(
            Host::CmsGov,
            STARS,
            format!("{}{}", link("/files/zip/2026-star-ratings-data-tables.zip"), link(stars_zip)),
        )
        .with(
            Host::CmsGov,
            stars_zip,
            zip(&[
                ("2027 Star Ratings Data Table - Measure Stars (Oct 8 2026).csv", MEASURES_CSV),
                ("2027 Low Performing Contract List.csv", LOW_CSV),
                ("readme.txt", "Synthetic"),
            ]),
        )
}

/// A cache in `folder` filled from every fixture.
pub(crate) fn filled(folder: &Path) -> Cache {
    let cache = Cache::open(folder).unwrap();
    let out = check(&|| Ok(true), &cache, &site(), NOW, today()).unwrap();
    assert_eq!(out.failed, [], "{out:?}");
    cache
}

/// A vault with Market news on, as a test of the tools or the digest needs it.
pub(crate) fn switch_on(db: &rusqlite::Connection) {
    turn(db, true).unwrap();
}

// ---- Parsers ----

#[test]
fn the_newsroom_feed_takes_the_address_from_the_title_and_reads_its_dates() {
    let items = rss::parse(NEWSROOM_XML).unwrap();
    assert_eq!(items.len(), 2, "the off-site and undated items are left out");
    let first = &items[0];
    assert_eq!(
        first.url,
        "https://www.cms.gov/newsroom/press-releases/cms-finalizes-2028-medicare-advantage-rate-notice"
    );
    assert_eq!(first.title, "CMS Finalizes 2028 Medicare Advantage Rate Notice for Ohio and Kentucky plans");
    assert_eq!(first.published, day("2026-11-23"));
    assert_eq!(first.kind, "press_release");
    assert!(first.summary.starts_with("The notice affects plans under contract H1234"));
    assert_eq!(items[1].kind, "fact_sheet");
    assert_eq!(items[1].summary, "National averages for 2027 .");
    assert_eq!(items[1].published, day("2026-10-08"));
    assert_eq!(rss::parse("<rss><channel><item>"), None);
}

#[test]
fn an_external_entity_parses_without_being_resolved() {
    let items = rss::parse(ENTITY_XML).unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.url, "https://www.cms.gov/newsroom/press-releases/entity-test");
    assert_eq!(item.title, "Entity test &secret;");
    assert_eq!(item.summary, "Before after");
    for text in [&item.title, &item.summary] {
        assert!(!text.contains("root:") && !text.contains("expanded") && !text.contains("attacker"));
    }
}

#[test]
fn the_federal_register_keeps_rules_proposed_rules_and_notices_on_its_own_site() {
    let documents = federal::parse(REGISTER_JSON).unwrap();
    let kinds: Vec<&str> = documents.iter().map(|d| d.kind).collect();
    assert_eq!(kinds, ["PRORULE", "RULE", "NOTICE"]);
    assert_eq!(documents[0].comments_close, Some(day("2027-01-29")));
    assert_eq!(documents[1].effective, Some(day("2027-01-01")));
    assert_eq!(documents[2].summary, "");
    assert!(documents.iter().all(|d| d.url.starts_with("https://www.federalregister.gov/documents/")));
    assert_eq!(federal::parse("not json"), None);
}

#[test]
fn enrollment_keeps_cms_blanks_blank() {
    let rows = files::enrollment(ENROLLMENT_CSV).unwrap();
    let got: Vec<(&str, &str, Option<i64>)> =
        rows.iter().map(|r| (r.county_fips.as_str(), r.contract.as_str(), r.enrolled)).collect();
    assert_eq!(
        got,
        [
            ("39165", "H0001", Some(1240)),
            ("39165", "H0002", None),
            ("39165", "R0003", None),
            ("01001", "H0001", Some(57))
        ]
    );
    assert_eq!((rows[0].state.as_str(), rows[0].organization.as_str()), ("OH", "Example Health"));
    assert_eq!(rows[0].plan_type, "HMO/HMOPOS");
}

#[test]
fn penetration_reads_each_county_and_keeps_blanks() {
    let rows = files::penetration(PENETRATION_CSV).unwrap();
    type Line<'a> = (&'a str, Option<i64>, Option<i64>, Option<f64>);
    let got: Vec<Line> =
        rows.iter().map(|r| (r.county_fips.as_str(), r.eligibles, r.enrolled, r.penetration)).collect();
    assert_eq!(
        got,
        [
            ("39165", Some(48210), Some(24105), Some(50.0)),
            ("39017", Some(70000), Some(31500), Some(45.0)),
            ("39163", Some(3000), None, None),
            ("01001", Some(11000), Some(5500), Some(50.0)),
        ]
    );
}

#[test]
fn the_crosswalk_tells_a_renewal_from_a_termination() {
    let rows = files::crosswalk(CROSSWALK_CSV).unwrap();
    let got: Vec<(String, String, Option<String>)> = rows
        .iter()
        .map(|r| (r.previous.join("-"), r.status.clone(), r.current.as_ref().map(|c| c.join("-"))))
        .collect();
    let s = |t: &str| t.to_owned();
    assert_eq!(
        got,
        [
            (s("H0001-001-000"), s("renewal"), Some(s("H0001-001-000"))),
            (s("H0001-002-000"), s("terminated"), None),
            (s("H0002-003-000"), s("consolidated"), Some(s("H0002-004-000"))),
            (s("H0002-005-000"), s("service_area_change"), Some(s("H0002-005-000"))),
        ]
    );
}

#[test]
fn star_tables_give_measures_and_the_low_performing_list() {
    let measures = files::measures(MEASURES_CSV).unwrap();
    let of = |c: &str| -> Vec<(String, Option<i64>, Option<String>)> {
        measures
            .iter()
            .filter(|m| m.contract == c)
            .map(|m| (m.measure.clone(), m.stars, m.note.clone()))
            .collect()
    };
    let s = |t: &str| t.to_owned();
    assert_eq!(
        of("H0001"),
        [(s("C01"), Some(4), None), (s("C02"), Some(5), None), (s("D01"), Some(3), None)]
    );
    assert_eq!(
        of("H0002"),
        [(s("C01"), None, Some(s("too_new"))), (s("C02"), None, Some(s("not_enough_data")))],
        "a blank cell says nothing"
    );
    assert_eq!(of("H0003")[2], (s("D01"), None, Some(s("not_rated"))));
    assert_eq!(measures[0].name, "Breast Cancer Screening");
    assert_eq!(files::low_performing(LOW_CSV).unwrap(), ["H0003"]);
}

// ---- Checking ----

#[test]
fn a_check_fills_the_cache_from_fixed_addresses_only() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path()).unwrap();
    let web = site();
    let out = check(&|| Ok(true), &cache, &web, NOW, today()).unwrap();
    assert!(out.ran);
    assert_eq!(out.checked, Feed::ALL);
    let paths = web.paths();
    assert_eq!(
        paths,
        [
            NEWSROOM,
            FEDERAL_REGISTER,
            ENROLLMENT,
            &format!("{ENROLLMENT}/ma-enrollment-scc-2026-11"),
            "/files/zip/scc-enrollment-ma-2026-11-zip.zip",
            PENETRATION,
            &format!("{HUB}/ma-state-county-penetration-2026-11"),
            "/files/zip/ma-state-county-penetration-2026-11.zip",
            HUB,
            "/files/zip/plan-crosswalk-2027.zip",
            STARS,
            "/files/zip/2027-star-ratings-data-tables-oct-8-2026.zip",
        ]
    );
    let news = cache.news(None, day("2026-01-01")).unwrap();
    assert_eq!(news.len(), 5);
    let first = news.iter().find(|i| i.url.contains("rate-notice")).unwrap();
    assert_eq!(first.tags.states, ["KY", "OH"]);
    assert_eq!(first.tags.counties, ["39165"]);
    assert_eq!(
        (first.tags.carriers.clone(), first.tags.contracts.clone()),
        (vec!["Humana".to_owned()], vec!["H1234".to_owned()])
    );
    assert_eq!(cache.penetration_months().unwrap(), ["2026-11"]);
    assert_eq!(cache.enrollment("2026-11", &["39165".into()]).unwrap().len(), 3);
    assert!(cache.has_crosswalk(2027).unwrap() && cache.has_stars(2027).unwrap());
    assert_eq!(cache.low_performing(2027, "H0003").unwrap(), Some(true));
    assert_eq!(cache.feed("enrollment").unwrap().release.as_deref(), Some("2026-11"));
    assert_eq!(cache.feed("star_ratings").unwrap().release.as_deref(), Some("2027"));
}

#[test]
fn requests_are_identical_for_two_different_vaults() {
    let canary = "CANARY_7F3A_NEWS";
    let gets = |name: &str| {
        let db = memory();
        switch_on(&db);
        settings::set(&db, "agent.name", name).unwrap();
        set_states(&db, &["OH".into(), "KY".into()]).unwrap();
        let cache = Cache::memory().unwrap();
        let web = site();
        check(&|| on(&db), &cache, &web, NOW, today()).unwrap();
        web.gets.into_inner()
    };
    let (a, b) = (gets(canary), gets("Another Agent"));
    assert!(!a.is_empty());
    assert_eq!(a, b);
    assert!(!format!("{a:?}").contains(canary));
    for get in &a {
        assert!(
            get.at.address().starts_with("www.cms.gov/")
                || get.at.address().starts_with("www.federalregister.gov/")
        );
    }
}

#[test]
fn with_market_news_off_nothing_is_asked() {
    let db = memory();
    let cache = Cache::memory().unwrap();
    let web = site();
    let out = check(&|| on(&db), &cache, &web, NOW, today()).unwrap();
    assert!(!out.ran);
    assert_eq!(web.paths(), Vec::<String>::new());
    // Turning it off during a check stops the next request.
    switch_on(&db);
    let asked = Cell::new(0);
    let out = check(
        &|| {
            asked.set(asked.get() + 1);
            Ok(asked.get() <= 2)
        },
        &cache,
        &web,
        NOW,
        today(),
    )
    .unwrap();
    assert_eq!(web.paths(), [NEWSROOM]);
    assert_eq!(out.checked, [Feed::CmsNewsroom]);
    // The tools and the digest read nothing while it is off, even with a cache on disk.
    let dir = tempfile::tempdir().unwrap();
    filled(dir.path());
    turn(&db, false).unwrap();
    assert!(cache_at(&db, Some(dir.path())).unwrap().is_none());
    switch_on(&db);
    assert!(cache_at(&db, Some(dir.path())).unwrap().is_some());
}

#[test]
fn feeds_wait_6_hours_and_send_their_validators_and_files_wait_for_the_next_release() {
    let cache = Cache::memory().unwrap();
    check(&|| Ok(true), &cache, &site(), NOW, today()).unwrap();
    let web = site();
    check(&|| Ok(true), &cache, &web, NOW + 5 * 3600, today()).unwrap();
    assert_eq!(web.paths(), Vec::<String>::new(), "nothing is due within 6 hours");
    let web = site();
    let out = check(&|| Ok(true), &cache, &web, NOW + 6 * 3600, today()).unwrap();
    assert_eq!(web.paths(), [NEWSROOM, FEDERAL_REGISTER], "the monthly and yearly files are current");
    assert!(web.gets.borrow().iter().all(|g| g.etag.is_some() && g.modified.is_some()));
    assert_eq!(out.checked, [Feed::CmsNewsroom, Feed::FederalRegister]);
    // On December 15 the December files are due; the index answers 304, so nothing more is read.
    let web = site();
    check(&|| Ok(true), &cache, &web, NOW + 8 * 86_400, day("2026-12-15")).unwrap();
    assert_eq!(web.paths(), [NEWSROOM, FEDERAL_REGISTER, ENROLLMENT, PENETRATION]);
}

#[test]
fn three_failures_in_a_row_make_a_feed_stale_since_its_last_success() {
    let db = memory();
    switch_on(&db);
    let cache = Cache::memory().unwrap();
    check(&|| Ok(true), &cache, &site(), NOW, today()).unwrap();
    let web = site();
    web.down.set(true);
    for (i, at) in [7, 14].into_iter().enumerate() {
        check(&|| Ok(true), &cache, &web, NOW + at * 3600, today()).unwrap();
        assert!(!stale(&cache, Feed::CmsNewsroom).unwrap(), "after {} failures", i + 1);
    }
    let out = check(&|| Ok(true), &cache, &web, NOW + 21 * 3600, today()).unwrap();
    assert_eq!(out.failed, [Feed::CmsNewsroom, Feed::FederalRegister]);
    assert!(stale(&cache, Feed::CmsNewsroom).unwrap());
    let shown = status(&db, Some(&cache)).unwrap();
    let newsroom = &shown.feeds[0];
    assert_eq!((newsroom.label, newsroom.stale, newsroom.since), ("CMS newsroom", true, Some(NOW)));
    assert!(!shown.feeds[2].stale, "the enrollment files weren't due");
    assert_eq!(shown.hosts, ["www.cms.gov", "www.federalregister.gov"]);
    // One success clears it.
    web.down.set(false);
    check(&|| Ok(true), &cache, &web, NOW + 28 * 3600, today()).unwrap();
    assert!(!stale(&cache, Feed::CmsNewsroom).unwrap());
}

#[test]
fn added_states_bring_their_insurance_department_domains() {
    let db = memory();
    assert_eq!(states(&db).unwrap(), Vec::<String>::new());
    set_states(&db, &["OH".into(), "KY".into(), "OH".into()]).unwrap();
    assert_eq!(states(&db).unwrap(), ["OH", "KY"]);
    assert_eq!(research_domains(&db).unwrap(), ["insurance.ohio.gov", "insurance.ky.gov"]);
    assert!(set_states(&db, &["ZZ".into()]).is_err());
    assert_eq!(states(&db).unwrap(), ["OH", "KY"], "a refused list changes nothing");
}

#[test]
fn the_cache_file_is_outside_the_vault_and_not_in_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = crate::vault::Vault::new(dir.path().to_owned()).unwrap();
    vault.create("orchard teacup sunday").unwrap();
    filled(vault.root());
    let file = Cache::path(vault.root());
    assert!(file.is_file());
    assert!(!file.starts_with(vault.dir()), "the cache is beside the vault folder, not in it");
    use crate::vault::backup::{
        Kind,
        tests::{backed_up, held},
    };
    let made = backed_up(dir.path(), &vault, Kind::Manual, 1_800_000_000);
    let names = held(&made);
    assert!(names.iter().all(|n| n == "records.db" || n.starts_with("files/")), "{names:?}");
}

#[test]
fn a_redirect_off_the_allowlist_or_another_host_is_refused_here_first() {
    assert!(Checked::new(Host::CmsGov, "/files/zip/x.zip").is_some());
    assert!(Checked::new(Host::FederalRegister, "/files/zip/x.zip").is_none());
}
