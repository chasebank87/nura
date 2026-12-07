//! The CMS Newsroom feed (spec §8.1). Two quirks: `<link>` holds URL-encoded HTML, so the item's address
//! comes from the `href` inside `<title>`, and `<pubDate>` reads like `Mon, 11/23/2026 - 16:33`, not RFC 822.

use chrono::{DateTime, NaiveDate, NaiveDateTime};

use super::xml::{self, Text};

/// One press release or fact sheet, before tagging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub url: String,
    pub title: String,
    pub published: NaiveDate,
    pub summary: String,
    /// `press_release` or `fact_sheet`, from the address.
    pub kind: &'static str,
}

const SITE: &str = "https://www.cms.gov";

fn field<'t>(texts: &'t [Text], name: &str) -> Option<&'t str> {
    texts.iter().find(|t| t.path.rsplit('/').next() == Some(name)).map(|t| t.text.as_str())
}

/// The value of the first `href` in some HTML, unquoted.
fn href(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let at = lower.find("href=")? + "href=".len();
    let rest = &html[at..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    Some(value[..value.find(quote)?].trim().to_owned())
}

/// A full address on www.cms.gov, from an absolute or site-relative link. Anything else is refused.
fn cms_address(link: &str) -> Option<String> {
    let url = if link.starts_with('/') && !link.starts_with("//") {
        format!("{SITE}{link}")
    } else {
        link.to_owned()
    };
    let path = url.strip_prefix(SITE)?;
    let ok = path.starts_with('/')
        && path.len() <= 300
        && !path.contains("..")
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.%".contains(&b));
    ok.then_some(url)
}

/// `Mon, 11/23/2026 - 16:33`, or an RFC 822 date if CMS fixes the feed.
fn date(text: &str) -> Option<NaiveDate> {
    let text = text.trim();
    let after_day = text.split_once(", ").map_or(text, |(_, rest)| rest);
    NaiveDateTime::parse_from_str(after_day, "%m/%d/%Y - %H:%M")
        .map(|t| t.date())
        .or_else(|_| NaiveDate::parse_from_str(after_day.split(' ').next().unwrap_or_default(), "%m/%d/%Y"))
        .ok()
        .or_else(|| DateTime::parse_from_rfc2822(text).ok().map(|t| t.date_naive()))
}

/// The feed's items. `None` when it isn't well-formed XML. An item without an address on www.cms.gov, a
/// title or a date is left out.
pub fn parse(feed: &str) -> Option<Vec<Item>> {
    let mut out = vec![];
    for texts in xml::items(feed, "item")? {
        let Some(raw_title) = field(&texts, "title") else { continue };
        let link = href(raw_title).or_else(|| field(&texts, "link").and_then(href));
        let Some(url) = link.as_deref().and_then(cms_address) else { continue };
        let title = xml::plain(raw_title);
        let Some(published) = field(&texts, "pubDate").and_then(date) else { continue };
        if title.is_empty() {
            continue;
        }
        let kind = if url.contains("/fact-sheets/") { "fact_sheet" } else { "press_release" };
        let summary = field(&texts, "description").map(xml::plain).unwrap_or_default();
        out.push(Item { url, title, published, summary, kind });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_the_newsroom_form_and_in_rfc_822_read() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day);
        assert_eq!(date("Mon, 11/23/2026 - 16:33"), d(2026, 11, 23));
        assert_eq!(date("Tue, 12/01/2026 - 09:05"), d(2026, 12, 1));
        assert_eq!(date("Mon, 23 Nov 2026 16:33:00 -0500"), d(2026, 11, 23));
        assert_eq!(date("yesterday"), None);
    }

    #[test]
    fn only_addresses_on_www_cms_gov_are_kept() {
        assert_eq!(href(r#"<a href="/newsroom/x" hreflang="en">X</a>"#).as_deref(), Some("/newsroom/x"));
        assert_eq!(cms_address("/newsroom/x").as_deref(), Some("https://www.cms.gov/newsroom/x"));
        assert_eq!(cms_address("https://evil.example/x"), None);
        assert_eq!(cms_address("https://www.cms.gov.evil.example/x"), None);
        assert_eq!(cms_address("//evil.example/x"), None);
        assert_eq!(cms_address("https://www.cms.gov/a?b=c"), None);
    }
}
