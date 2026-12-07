//! The Federal Register API's CMS documents (spec §8.1). The request asks for rules, proposed rules and
//! notices that mention Medicare Advantage; this reads the answer and keeps those three types only.

use chrono::NaiveDate;
use serde::Deserialize;

/// One document, before tagging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub url: String,
    pub title: String,
    /// `RULE`, `PRORULE` or `NOTICE`.
    pub kind: &'static str,
    pub published: NaiveDate,
    pub summary: String,
    pub effective: Option<NaiveDate>,
    pub comments_close: Option<NaiveDate>,
}

#[derive(Deserialize)]
struct Answer {
    results: Vec<Raw>,
}

#[derive(Deserialize)]
struct Raw {
    title: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(rename = "abstract")]
    summary: Option<String>,
    html_url: Option<String>,
    publication_date: Option<String>,
    effective_on: Option<String>,
    comments_close_on: Option<String>,
}

const SITE: &str = "https://www.federalregister.gov/";

fn day(text: Option<&str>) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text?, "%Y-%m-%d").ok()
}

/// The API writes the type in words; the query uses its codes.
fn kind(text: &str) -> Option<&'static str> {
    match text.trim() {
        "Rule" | "RULE" => Some("RULE"),
        "Proposed Rule" | "PRORULE" => Some("PRORULE"),
        "Notice" | "NOTICE" => Some("NOTICE"),
        _ => None,
    }
}

/// The documents in an answer. `None` when it isn't the API's JSON. A document of another type, or without
/// an address on www.federalregister.gov, a title or a date, is left out.
pub fn parse(json: &str) -> Option<Vec<Document>> {
    let answer: Answer = serde_json::from_str(json).ok()?;
    let mut out = vec![];
    for raw in answer.results {
        let Some(kind) = raw.kind.as_deref().and_then(kind) else { continue };
        let Some(url) = raw.html_url.filter(|u| {
            u.starts_with(SITE)
                && u.len() <= 300
                && u.bytes().all(|b| b.is_ascii_graphic())
                && !u.contains("..")
        }) else {
            continue;
        };
        let (Some(title), Some(published)) = (raw.title, day(raw.publication_date.as_deref())) else {
            continue;
        };
        out.push(Document {
            url,
            title: super::xml::plain(&title),
            kind,
            published,
            summary: raw.summary.as_deref().map(super::xml::plain).unwrap_or_default(),
            effective: day(raw.effective_on.as_deref()),
            comments_close: day(raw.comments_close_on.as_deref()),
        });
    }
    Some(out)
}
