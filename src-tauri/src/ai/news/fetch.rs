//! What the market news may ask for, and the bridge to `swift/shared/PublicFetch.swift`, which asks.
//!
//! Every request is a GET of a fixed (host, path) pair: a feed, a CMS landing page, a release page under the
//! CMS enrollment-data hub, or a zip under `/files/zip/`. Rust checks the path first, and Swift checks it
//! again. A request carries the path and this device's cached ETag and Last-Modified, and nothing else, so
//! it is the same for every Nura user (spec §8.2).

use std::ffi::{CStr, CString, c_char};

use serde::Serialize;

/// The CMS Newsroom feed. The page itself answers with RSS.
pub const NEWSROOM: &str = "/newsroom/rss-feeds";
/// The Federal Register API: CMS documents of the three types that mention Medicare Advantage, newest first.
/// It has no date in it, so every user asks for the same thing.
pub const FEDERAL_REGISTER: &str = "/api/v1/documents.json?conditions%5Bagencies%5D%5B%5D=centers-for-medicare-medicaid-services&conditions%5Btype%5D%5B%5D=RULE&conditions%5Btype%5D%5B%5D=PRORULE&conditions%5Btype%5D%5B%5D=NOTICE&conditions%5Bterm%5D=%22Medicare+Advantage%22&order=newest&per_page=100";
/// The CMS hub for enrollment data. Release pages sit under it.
pub const HUB: &str =
    "/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data";
/// The index of the Monthly MA Enrollment by State/County/Contract releases.
pub const ENROLLMENT: &str = "/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/monthly-ma-enrollment-state/county/contract";
/// The index of the MA State/County Penetration releases.
pub const PENETRATION: &str = "/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/ma-state-county-penetration";
/// The page that links the Star Ratings data tables.
pub const STARS: &str = "/medicare/health-drug-plans/part-c-d-performance-data";
const ZIPS: &str = "/files/zip/";

/// The two hosts in `privacy.rs`'s `NETWORK` row for `PublicFetch.swift`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Host {
    CmsGov,
    FederalRegister,
}

impl Host {
    pub fn name(self) -> &'static str {
        match self {
            Host::CmsGov => "www.cms.gov",
            Host::FederalRegister => "www.federalregister.gov",
        }
    }
}

/// A (host, path) pair the allowlist holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Checked {
    host: Host,
    path: String,
}

/// Lower-case letters, digits and dashes, so a page path can't carry anything but a release name.
fn plain(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 120
        && segment.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `name-YYYY-MM` for a month's release page, such as `ma-enrollment-scc-2026-11`.
fn monthly(segment: &str, name: &str) -> bool {
    segment.strip_prefix(name).and_then(|rest| rest.strip_prefix('-')).is_some_and(|date| {
        let b = date.as_bytes();
        b.len() == 7 && b[4] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit())
    })
}

/// A release page under the hub: a month of either file, or a page about the plan crosswalk.
fn release_page(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(HUB).and_then(|r| r.strip_prefix('/')) else { return false };
    let segments: Vec<&str> = rest.split('/').collect();
    let Some(last) = segments.last() else { return false };
    segments.len() <= 4
        && segments.iter().all(|s| plain(s))
        && (monthly(last, "ma-enrollment-scc")
            || monthly(last, "ma-state-county-penetration")
            || last.contains("crosswalk"))
}

/// One zip under `/files/zip/`: letters, digits, dashes, underscores and dots, ending in `.zip`.
fn zip_name(name: &str) -> bool {
    name.len() <= 120
        && name.len() > ".zip".len()
        && name.to_ascii_lowercase().ends_with(".zip")
        && !name.contains("..")
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

impl Checked {
    pub fn new(host: Host, path: &str) -> Option<Self> {
        let allowed = match host {
            Host::FederalRegister => path == FEDERAL_REGISTER,
            Host::CmsGov => {
                [NEWSROOM, HUB, ENROLLMENT, PENETRATION, STARS].contains(&path)
                    || release_page(path)
                    || path.strip_prefix(ZIPS).is_some_and(zip_name)
            }
        };
        allowed.then(|| Checked { host, path: path.to_owned() })
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// A zip may be up to 20 MB; a feed or a page up to 2 MB.
    pub fn is_file(&self) -> bool {
        self.path.starts_with(ZIPS)
    }

    /// The key its validators are kept under in the cache.
    pub fn address(&self) -> String {
        format!("{}{}", self.host.name(), self.path)
    }
}

/// One GET: the checked address and the validators from this device's cache.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Get {
    pub at: Checked,
    pub etag: Option<String>,
    pub modified: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// 200, or 304 when the cached copy is still current.
    pub status: i32,
    pub etag: Option<String>,
    pub modified: Option<String>,
    pub body: Vec<u8>,
}

/// Why a check failed. Stored by feed, so Settings can say since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Offline,
    Timeout,
    /// A response sent Nura to an address off the allowlist.
    Redirect,
    /// Over 20 MB for a file or 2 MB for a feed or page.
    TooLarge,
    /// Swift refused the address. Rust checks first, so this means a bug.
    Refused,
    /// An error status.
    Status,
    /// A page no longer links what it used to.
    Moved,
    /// The body couldn't be read.
    Unreadable,
}

/// The network, so tests can stand in for it.
pub trait Fetch {
    fn get(&self, request: &Get) -> Result<Reply, Failure>;
}

// SAFETY: these match swift/shared/PublicFetch.swift. The body is allocated there and freed with
// `ns_public_free`.
unsafe extern "C" {
    fn ns_public_free(bytes: *mut u8);
    #[allow(clippy::too_many_arguments)]
    fn ns_public_get(
        host: *const c_char,
        path: *const c_char,
        etag: *const c_char,
        modified: *const c_char,
        status: *mut i32,
        etag_out: *mut c_char,
        etag_cap: isize,
        modified_out: *mut c_char,
        modified_cap: isize,
        len: *mut isize,
    ) -> *mut u8;
}

/// The two public hosts through `swift/shared/PublicFetch.swift`.
pub struct Swift;

fn text_of(buffer: &[c_char]) -> Option<String> {
    let text = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().trim().to_owned();
    (!text.is_empty()).then_some(text)
}

impl Fetch for Swift {
    fn get(&self, request: &Get) -> Result<Reply, Failure> {
        let c = |t: &str| CString::new(t).map_err(|_| Failure::Refused);
        let host = c(request.at.host.name())?;
        let path = c(&request.at.path)?;
        let etag = c(request.etag.as_deref().unwrap_or_default())?;
        let modified = c(request.modified.as_deref().unwrap_or_default())?;
        let (mut status, mut len) = (0i32, 0isize);
        let mut etag_out = [0 as c_char; 256];
        let mut modified_out = [0 as c_char; 128];
        let bytes = unsafe {
            ns_public_get(
                host.as_ptr(),
                path.as_ptr(),
                etag.as_ptr(),
                modified.as_ptr(),
                &mut status,
                etag_out.as_mut_ptr(),
                etag_out.len() as isize,
                modified_out.as_mut_ptr(),
                modified_out.len() as isize,
                &mut len,
            )
        };
        let body = if bytes.is_null() {
            vec![]
        } else {
            let out = unsafe { std::slice::from_raw_parts(bytes, len as usize) }.to_vec();
            unsafe { ns_public_free(bytes) };
            out
        };
        match status {
            -2 => Err(Failure::Redirect),
            -3 => Err(Failure::TooLarge),
            -4 => Err(Failure::Timeout),
            -5 => Err(Failure::Refused),
            s if s < 0 => Err(Failure::Offline),
            _ => Ok(Reply { status, etag: text_of(&etag_out), modified: text_of(&modified_out), body }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_addresses_are_allowed() {
        let ok = |host, path: &str| Checked::new(host, path).is_some();
        assert!(ok(Host::CmsGov, NEWSROOM));
        assert!(ok(Host::CmsGov, STARS));
        assert!(ok(Host::CmsGov, &format!("{HUB}/ma-enrollment-scc-2026-11")));
        assert!(ok(
            Host::CmsGov,
            &format!("{HUB}/monthly-ma-enrollment-state/county/contract/ma-enrollment-scc-2026-11")
        ));
        assert!(ok(Host::CmsGov, &format!("{HUB}/ma-state-county-penetration-2026-11")));
        assert!(ok(Host::CmsGov, &format!("{HUB}/plan-crosswalks")));
        assert!(ok(Host::CmsGov, "/files/zip/scc-enrollment-ma-2026-11-zip.zip"));
        assert!(ok(Host::FederalRegister, FEDERAL_REGISTER));
        for path in [
            "/",
            "/newsroom",
            "/files/zip/../x.zip",
            "/files/zip/a.zip?x=1",
            "/files/pdf/a.pdf",
            &format!("{HUB}/ma-enrollment-scc-2026-1"),
            &format!("{HUB}/ma-enrollment-scc-2026-11?q=ann"),
            &format!("{HUB}/Ma-Enrollment-scc-2026-11"),
            &format!("{HUB}/other-page"),
            &format!("{HUB}/a/b/c/d/plan-crosswalk"),
            FEDERAL_REGISTER,
        ] {
            assert!(!ok(Host::CmsGov, path), "{path}");
        }
        assert!(!ok(Host::FederalRegister, NEWSROOM));
        assert!(!ok(Host::FederalRegister, "/api/v1/documents.json?conditions%5Bterm%5D=Ann+Smith"));
        let zip = Checked::new(Host::CmsGov, "/files/zip/a.zip").unwrap();
        assert!(zip.is_file() && !Checked::new(Host::CmsGov, NEWSROOM).unwrap().is_file());
        assert_eq!(zip.address(), "www.cms.gov/files/zip/a.zip");
    }
}
