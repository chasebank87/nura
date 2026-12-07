//! Web research (spec §8.3, D3). The model can only propose a search: `web_research` takes a fixed topic and
//! a public scope, and nothing runs until the user confirms that scope in a dialog. The search then goes in a
//! request of its own, with a fresh session, that holds the compiled research prompt and the confirmed scope
//! as text. Nothing from the book or the chat is in it.
//!
//! - The request attaches OpenRouter's `openrouter:web_search` server tool with Exa, limited to the allowed
//!   domains: the government and carrier domains here, and the insurance department of each state the user
//!   added under Settings › Market news (`news::domains`). No chat, digest or news request carries it.
//! - Only `url_citation` annotations on an allowed domain come back, each as a `src_` with a tier from the
//!   fixed host table. The research model's own prose is dropped.
//! - The "Web research" switch is off until the user turns it on, on each device. While it is off the tool
//!   returns `unavailable`.

use rusqlite::Connection;
use serde_json::Value;

use super::{news::domains, wire::Tier};
use crate::{
    app::{App, read, write},
    error::Result,
    records::settings,
};

/// The switch on this device. Off unless it is `"1"`. Like every `ai.*` key but the listed ones, it doesn't
/// sync, so each device opts in on its own.
pub const SWITCH: &str = "ai.web_research";

/// The search engine, and the limits each search runs under (spec §8.3).
pub const ENGINE: &str = "exa";
pub const MAX_RESULTS: u32 = 5;
/// Searches one request may run. The reserve counts each one (spec §6.5).
pub const SEARCHES: u32 = 3;
pub const MAX_TOTAL_RESULTS: usize = 15;

/// Government domains a search may cite (D5: government and carrier sources only; never kff.org or trade
/// press).
pub const GOV: &[&str] = &[
    "cms.gov",
    "medicare.gov",
    "federalregister.gov",
    "regulations.gov",
    "hhs.gov",
    "oig.hhs.gov",
    "medpac.gov",
    "macpac.gov",
    "gao.gov",
    "cbo.gov",
    "shiphelp.org",
    "naic.org",
    "sec.gov",
];

/// The major Medicare Advantage carriers' domains (spec §8.3).
pub const CARRIERS: &[&str] = &[
    "uhc.com",
    "unitedhealthgroup.com",
    "humana.com",
    "aetna.com",
    "cvshealth.com",
    "elevancehealth.com",
    "anthem.com",
    "centene.com",
    "wellcare.com",
    "molinahealthcare.com",
    "devoted.com",
    "alignmenthealth.com",
    "scanhealthplan.com",
    "hcsc.com",
    "cigna.com",
];

pub fn on(db: &Connection) -> Result<bool> {
    Ok(settings::get(db, SWITCH)?.as_deref() == Some("1"))
}

pub fn turn(db: &Connection, on: bool) -> Result<()> {
    settings::set(db, SWITCH, if on { "1" } else { "0" })
}

/// The domains a search may cite: the compiled ones, then the insurance department of each state the user
/// added, from the shipped table only.
pub fn allowed(states: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = GOV.iter().chain(CARRIERS).copied().collect();
    for domain in states.iter().filter_map(|s| domains::department(s)) {
        if !out.contains(&domain) {
            out.push(domain);
        }
    }
    out
}

/// Whether `host` is `domain` or ends with "." and it.
fn under(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

/// A source's tier from the fixed host table: government (with every state insurance department) or carrier.
/// `None` for any other host.
pub fn tier(host: &str) -> Option<Tier> {
    if GOV.iter().chain(domains::DEPARTMENTS.iter().map(|(_, d)| d)).any(|d| under(host, d)) {
        Some(Tier::Gov)
    } else if CARRIERS.iter().any(|d| under(host, d)) {
        Some(Tier::Carrier)
    } else {
        None
    }
}

/// The host of an `https` address, lower-cased, when it is one of `allowed` or ends with "." and one. An
/// address with credentials, a port, an escape or a character outside a plain host name has none.
pub fn host_in(url: &str, allowed: &[&str]) -> Option<String> {
    if url.len() > 2048 || !url.chars().all(|c| c.is_ascii_graphic()) {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.to_ascii_lowercase();
    let plain = !host.is_empty()
        && !host.starts_with(['.', '-'])
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    (plain && allowed.iter().any(|d| under(&host, d))).then_some(host)
}

/// One citation the search returned on an allowed domain. Its title and snippet are the page's own text,
/// cleaned and marked untrusted before the model sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cited {
    pub url: String,
    pub host: String,
    pub tier: Tier,
    pub title: String,
    pub snippet: String,
}

/// The `url_citation` annotations of a research reply whose host is allowed, each address once, at most
/// `MAX_TOTAL_RESULTS`. Everything else in the reply, the model's prose included, is dropped.
pub fn citations(reply: &Value, allowed: &[&str]) -> Vec<Cited> {
    let mut out: Vec<Cited> = vec![];
    let annotations = reply["choices"][0]["message"]["annotations"].as_array().into_iter().flatten();
    for annotation in annotations.filter(|a| a["type"] == "url_citation") {
        let cited = &annotation["url_citation"];
        let Some(url) = cited["url"].as_str() else { continue };
        let Some(host) = host_in(url, allowed) else { continue };
        let Some(tier) = tier(&host) else { continue };
        if out.iter().any(|c| c.url == url) {
            continue;
        }
        let text = |key: &str| cited[key].as_str().unwrap_or_default().to_owned();
        out.push(Cited { url: url.to_owned(), host, tier, title: text("title"), snippet: text("content") });
        if out.len() == MAX_TOTAL_RESULTS {
            break;
        }
    }
    out
}

// ---- Settings ----

/// The switch and the domains a search may cite, for Settings.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    pub on: bool,
    pub domains: Vec<&'static str>,
}

pub fn status(db: &Connection) -> Result<Status> {
    Ok(Status { on: on(db)?, domains: allowed(&super::news::states(db)?) })
}

#[tauri::command]
pub async fn web_research_status(shared: App<'_>) -> Result<Status> {
    read(&shared, status).await
}

/// Turns web research on or off for this device. The page asks for consent before it turns it on.
#[tauri::command]
pub async fn web_research_turn(shared: App<'_>, on: bool) -> Result<Status> {
    write(&shared, move |db| {
        turn(db, on)?;
        status(db)
    })
    .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn look_alike_hosts_are_dropped_and_subdomains_are_kept() {
        let allowed = allowed(&[]);
        let host = |url: &str| host_in(url, &allowed);
        assert_eq!(host("https://www.cms.gov/newsroom/x"), Some("www.cms.gov".into()));
        assert_eq!(host("https://CMS.gov"), Some("cms.gov".into()));
        for bad in [
            "https://evil-cms.gov/x",
            "https://cms.gov.example.com/x",
            "https://notcms.gov/",
            "http://www.cms.gov/x",
            "https://user@www.cms.gov/x",
            "https://www.cms.gov:8443/x",
            "https://www.cms.gov\\@evil.com/",
            "https://www.cms.gov%2eevil.com/",
            "https:///www.cms.gov",
            "https://.cms.gov/",
            "https://www.cms.gov /x",
            "https://kff.org/medicare",
            "javascript:alert(1)",
        ] {
            assert_eq!(host(bad), None, "{bad}");
        }
        assert_eq!(tier("www.cms.gov"), Some(Tier::Gov));
        assert_eq!(tier("www.humana.com"), Some(Tier::Carrier));
        assert_eq!(tier("insurance.ohio.gov"), Some(Tier::Gov));
        assert_eq!(tier("evil-cms.gov"), None);
    }

    #[test]
    fn an_added_state_brings_its_department_and_nothing_else() {
        let base = allowed(&[]);
        assert!(!base.contains(&"kff.org"));
        assert!(!base.contains(&"insurance.ohio.gov"));
        let ohio = allowed(&["OH".into(), "OH".into(), "ZZ".into()]);
        assert_eq!(ohio.len(), base.len() + 1);
        assert_eq!(ohio.last(), Some(&"insurance.ohio.gov"));
    }

    #[test]
    fn only_allowed_url_citations_come_back_each_once() {
        let cite = |url: &str, title: &str| json!({ "type": "url_citation", "url_citation": { "url": url, "title": title, "content": "Snippet." } });
        let reply = json!({ "choices": [{ "message": { "content": "Prose.", "annotations": [
            cite("https://www.cms.gov/a", "A"),
            cite("https://evil-cms.gov/b", "B"),
            cite("https://www.cms.gov/a", "A again"),
            { "type": "file", "file": { "url": "https://www.cms.gov/c" } },
            cite("https://www.humana.com/d", "D"),
        ] } }] });
        let found = citations(&reply, &allowed(&[]));
        let urls: Vec<&str> = found.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(urls, ["https://www.cms.gov/a", "https://www.humana.com/d"]);
        assert_eq!((found[0].tier, found[1].tier), (Tier::Gov, Tier::Carrier));
        assert_eq!(found[0].snippet, "Snippet.");
        let many: Vec<Value> = (0..30).map(|n| cite(&format!("https://www.cms.gov/{n}"), "T")).collect();
        let reply = json!({ "choices": [{ "message": { "annotations": many } }] });
        assert_eq!(citations(&reply, &allowed(&[])).len(), MAX_TOTAL_RESULTS);
    }
}
