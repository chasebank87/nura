//! Figures and sources the model wrote by reference, and the check on numbers it wrote bare (spec §4.10).
//!
//! - `⟦f_n⟧` becomes the value, unit and period from the stored result the figure came from.
//! - `⟦src_n⟧` becomes a chip whose label Rust builds from the source's host and tier, never from text.
//! - A number the model wrote bare is labelled "Nura didn't get this figure from your data.", or, when it
//!   appears only in untrusted news text, "From a news item, not checked" with that item's chip.
//!
//! Answers use a Markdown subset: paragraphs, lists, bold and tables. Anything else, HTML and links
//! included, stays as plain text. Record tokens such as `⟦p_x.phone⟧` stay tokens here; the page renders
//! each with `ai_render_token`, outside `src/ai/`, so no value reaches this module or a request.

use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::{
    handles::{HandleMap, Target},
    wire::{Handle, Prefix, Tier},
};
use crate::{error::Result, records::assistant};

/// The label on a number the model wrote bare.
pub const UNCHECKED: &str = "Nura didn't get this figure from your data.";
/// The label on a number found only in news text.
pub const FROM_NEWS: &str = "From a news item, not checked";
/// What a token shows when it can't be filled in. The model learns nothing either way.
pub const CANT_SHOW: &str = "Nura can't show that";

/// A figure as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// The value, formatted for its unit: "57", "$4,800", "72.7%", or "fewer than 11".
    pub text: String,
    pub unit: String,
    /// When it holds, such as "November 2026".
    pub period: String,
}

/// A source chip. Its link opens only on a tap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chip {
    pub id: String,
    pub label: String,
    pub url: Option<String>,
}

/// One run of an answer's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Inline {
    Text {
        text: String,
        bold: bool,
    },
    /// A record token, as written inside the brackets, for `ai_render_token`.
    Token {
        token: String,
        bold: bool,
    },
    Figure {
        figure: Shown,
        bold: bool,
    },
    Source {
        chip: Chip,
    },
    /// A bare number, with its label.
    Unchecked {
        text: String,
        label: &'static str,
        bold: bool,
    },
    /// A number found only in a news item.
    FromNews {
        text: String,
        label: &'static str,
        source: Option<Chip>,
        bold: bool,
    },
}

/// One block of an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Paragraph { spans: Vec<Inline> },
    List { ordered: bool, items: Vec<Vec<Inline>> },
    Table { rows: Vec<Vec<Vec<Inline>>> },
}

/// The stored tool results of one conversation, by call id.
#[derive(Debug, Default)]
pub struct Results {
    by_call: Vec<(String, Value)>,
}

impl Results {
    pub fn of(db: &Connection, conversation: &str) -> Result<Self> {
        let mut by_call = vec![];
        for m in assistant::messages(db, conversation)?.into_iter().filter(|m| m.role == "tool") {
            for part in m.parts["parts"].as_array().into_iter().flatten() {
                if let (Some(id), Some(result)) = (part["id"].as_str(), part.get("result")) {
                    by_call.push((id.to_owned(), result.clone()));
                }
            }
        }
        Ok(Results { by_call })
    }

    pub fn of_call(&self, call: &str) -> Option<&Value> {
        self.by_call.iter().find(|(id, _)| id == call).map(|(_, r)| r)
    }

    /// Whether any stored result holds untrusted public text, which goes back to the model in every later
    /// request of the conversation.
    pub fn holds_untrusted(&self) -> bool {
        self.by_call.iter().any(|(_, result)| {
            let mut texts = vec![];
            untrusted(result, &mut texts);
            !texts.is_empty()
        })
    }

    /// Each news result's untrusted texts, with the chip of its first news source.
    fn news(&self) -> Vec<(Vec<String>, Option<String>)> {
        let mut out = vec![];
        for (_, result) in &self.by_call {
            let sources = result["sources"].as_array().cloned().unwrap_or_default();
            let news: Vec<&Value> = sources.iter().filter(|s| s["kind"] == "news").collect();
            if news.is_empty() {
                continue;
            }
            let mut texts = vec![];
            untrusted(result, &mut texts);
            out.push((texts, news[0]["id"].as_str().map(str::to_owned)));
        }
        out
    }
}

/// The value a figure went out with in a call's result: a number, `{"lt": 11}` or `withheld`. `None` when
/// the result is gone or never named the figure.
pub fn sent_value(results: &Results, call: &str, handle: &str) -> Option<Value> {
    let found = with_id(results.of_call(call)?, handle)?;
    found.get("value").or_else(|| found.get("count")).cloned()
}

/// The chart handles in a result, in order.
pub fn charts(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("ch_") => out.push(text.clone()),
        Value::Object(map) => map.values().for_each(|v| charts(v, out)),
        Value::Array(all) => all.iter().for_each(|v| charts(v, out)),
        _ => {}
    }
}

/// The set handles in a result, in order, each once.
pub fn sets(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if Handle::shape(text) == Some(Prefix::Set) => {
            if !out.contains(text) {
                out.push(text.clone());
            }
        }
        Value::Object(map) => map.values().for_each(|v| sets(v, out)),
        Value::Array(all) => all.iter().for_each(|v| sets(v, out)),
        _ => {}
    }
}

fn untrusted(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) if map.get("untrusted") == Some(&Value::Bool(true)) => {
            out.extend(map.get("text").and_then(Value::as_str).map(str::to_owned));
        }
        Value::Object(map) => map.values().for_each(|v| untrusted(v, out)),
        Value::Array(all) => all.iter().for_each(|v| untrusted(v, out)),
        _ => {}
    }
}

/// The object in a result whose `id` is this handle.
fn with_id<'v>(value: &'v Value, handle: &str) -> Option<&'v Value> {
    match value {
        Value::Object(map) if map.get("id").and_then(Value::as_str) == Some(handle) => Some(value),
        Value::Object(map) => map.values().find_map(|v| with_id(v, handle)),
        Value::Array(all) => all.iter().find_map(|v| with_id(v, handle)),
        _ => None,
    }
}

/// Digits with thousands commas.
fn grouped(whole: u64) -> String {
    let digits = whole.to_string();
    let mut out = String::new();
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A number with thousands commas and at most `decimals` places, without trailing zeros.
fn number(n: f64, decimals: u32) -> String {
    let sign = if n < 0.0 { "-" } else { "" };
    let scale = 10u64.pow(decimals);
    let scaled = (n.abs() * scale as f64).round() as u64;
    let (whole, fraction) = (scaled / scale, scaled % scale);
    if fraction == 0 {
        return format!("{sign}{}", grouped(whole));
    }
    let places = format!("{fraction:0width$}", width = decimals as usize);
    format!("{sign}{}.{}", grouped(whole), places.trim_end_matches('0'))
}

fn money(n: f64) -> String {
    let sign = if n < 0.0 { "-" } else { "" };
    let cents = (n.abs() * 100.0).round() as u64;
    match cents % 100 {
        0 => format!("{sign}${}", grouped(cents / 100)),
        c => format!("{sign}${}.{c:02}", grouped(cents / 100)),
    }
}

/// A stored value as the page shows it, for its unit.
pub fn format_value(value: &Value, unit: &str) -> String {
    if value.get("lt").is_some() {
        return "fewer than 11".to_owned();
    }
    let Some(n) = value.as_f64() else { return CANT_SHOW.to_owned() };
    match unit {
        "dollars" => money(n),
        "percent" | "rate" => format!("{}%", number(n, 1)),
        "stars" => number(n, 1),
        _ => number(n, 2),
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A figure's period as words: "November 2026", "plan year 2027", or the stored text.
fn period_text(period: &str) -> String {
    let month = |text: &str| -> Option<String> {
        let (year, month) = text.split_once('-')?;
        let m: usize = month.parse().ok()?;
        Some(format!("{} {year}", MONTHS.get(m.checked_sub(1)?)?))
    };
    match serde_json::from_str::<Value>(period) {
        Ok(Value::Object(map)) => {
            if let Some(m) = map.get("month").and_then(Value::as_str).and_then(month) {
                return m;
            }
            if let Some(y) = map.get("plan_year").and_then(Value::as_u64) {
                return format!("plan year {y}");
            }
            period.to_owned()
        }
        _ => month(period).unwrap_or_else(|| period.to_owned()),
    }
}

/// A figure from the stored result it came from. `None` for a handle that isn't a figure of this
/// conversation, or whose result is gone.
pub fn figure(db: &Connection, conversation: &str, handle: &str, results: &Results) -> Result<Option<Shown>> {
    let handle = handle.strip_suffix(".live").unwrap_or(handle);
    let Ok(entry) = HandleMap::new(conversation).resolve(db, handle, Prefix::Figure) else { return Ok(None) };
    let Target::Figure(spec) = entry.target else { return Ok(None) };
    let Some(found) = results.of_call(&spec.result).and_then(|r| with_id(r, handle)) else { return Ok(None) };
    let Some(value) = found.get("value") else { return Ok(None) };
    Ok(Some(Shown {
        text: format_value(value, &spec.unit),
        unit: spec.unit.clone(),
        period: period_text(&spec.period),
    }))
}

/// The host of a source key: a CMS file key names www.cms.gov; a URL key names its own host, accepted
/// only when the fixed host table (`research::tier`) lists it, as a domain or ending with "." and one.
fn host_of(key: &str) -> Option<(String, Option<String>)> {
    if key.starts_with("cms_landscape:") || key.starts_with("cms_pbp:") {
        return Some(("www.cms.gov".to_owned(), None));
    }
    let rest = key.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let ok = !host.contains(['@', ':']) && super::research::tier(&host).is_some();
    ok.then(|| (host, Some(key.to_owned())))
}

/// How far a source is trusted, from its host.
fn tier_label(host: &str) -> &'static str {
    match super::research::tier(host) {
        Some(Tier::Gov) => "Government",
        Some(Tier::Carrier) => "Carrier",
        Some(Tier::TradePress) => "Trade press",
        Some(Tier::PressRelease) => "Press release",
        None => "Source",
    }
}

/// A source chip, built from the source registry key and the host table.
pub fn source(db: &Connection, conversation: &str, handle: &str) -> Result<Option<Chip>> {
    let Ok(entry) = HandleMap::new(conversation).resolve(db, handle, Prefix::Source) else { return Ok(None) };
    let Target::Source(key) = entry.target else { return Ok(None) };
    let Some((host, url)) = host_of(&key) else { return Ok(None) };
    Ok(Some(Chip { id: handle.to_owned(), label: format!("{host} · {}", tier_label(&host)), url }))
}

/// Where each bare number is in `text`, as byte ranges: digits with an optional `$`, thousands commas,
/// decimals and `%`. A number inside a word or a code, such as H0001-002, isn't one. A four-digit year
/// from 1900 to 2099 is left alone, and so is the day of a fixed rule date, as in "October 15 to December 7":
/// the enrollment periods' dates are rules, not figures from the book (see `rule_date`).
pub fn bare_numbers(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let joined = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    let mut out = vec![];
    let mut at = 0;
    while at < bytes.len() {
        let dollar = bytes[at] == b'$' && bytes.get(at + 1).is_some_and(u8::is_ascii_digit);
        if !(bytes[at].is_ascii_digit() || dollar) || (at > 0 && joined(bytes[at - 1])) {
            at += 1;
            continue;
        }
        let start = at;
        if dollar {
            at += 1;
        }
        while at < bytes.len()
            && (bytes[at].is_ascii_digit()
                || ((bytes[at] == b',' || bytes[at] == b'.')
                    && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)))
        {
            at += 1;
        }
        let percent = bytes.get(at) == Some(&b'%');
        if percent {
            at += 1;
        }
        if bytes.get(at).is_some_and(|b| joined(*b)) {
            while at < bytes.len() && joined(bytes[at]) {
                at += 1;
            }
            continue;
        }
        let found = &text[start..at];
        let year = found.len() == 4
            && matches!(&found[..2], "19" | "20")
            && found.bytes().all(|b| b.is_ascii_digit());
        if !year && !rule_date(text, start, at) {
            out.push((start, at));
        }
    }
    out
}

/// The enrollment and marketing rule dates a model may state, as month and day.
const RULE_DATES: [&str; 5] = ["October 1", "October 15", "December 7", "January 1", "March 31"];

/// Words that may follow a rule date, as in "October 15 to December 7", "January 1 of the next year" or
/// "December 7 that start January 1".
const AFTER_DATE: [&str; 13] = [
    "to ",
    "and ",
    "or ",
    "through ",
    "until ",
    "of the ",
    "of next ",
    "of each ",
    "of that ",
    "that ",
    "which ",
    "starting ",
    "effective ",
];

/// Whether the number at `start..end` is the day of one of the fixed rule dates, such as the 15 in
/// "October 15 to December 7". Any other day after a month's name stays a bare number, so a count such as
/// "In December 12 clients renewed" is still labelled.
fn rule_date(text: &str, start: usize, end: usize) -> bool {
    let named = RULE_DATES.iter().any(|date| {
        let (month, day) = date.split_once(' ').unwrap_or_default();
        &text[start..end] == day && text[..start].ends_with(&format!("{month} "))
    });
    let rest = &text[end..];
    let after = match rest.strip_prefix(' ') {
        Some(word) if word.starts_with(|c: char| c.is_alphanumeric()) => {
            let year = word.len() >= 4 && word.as_bytes()[..4].iter().all(u8::is_ascii_digit);
            year || AFTER_DATE.iter().any(|w| word.starts_with(w))
        }
        _ => true,
    };
    named && after
}

/// The digits of a number, for comparing one in an answer with one in news text.
fn digits(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect()
}

struct Writer<'a> {
    db: &'a Connection,
    conversation: &'a str,
    results: &'a Results,
    news: Vec<(Vec<String>, Option<String>)>,
    check: bool,
}

impl Writer<'_> {
    /// Splits plain text into runs, labelling its bare numbers.
    fn text(&self, text: &str, bold: bool, out: &mut Vec<Inline>) -> Result<()> {
        let mut from = 0;
        let found = if self.check { bare_numbers(text) } else { vec![] };
        for (start, end) in found {
            if start > from {
                out.push(Inline::Text { text: text[from..start].to_owned(), bold });
            }
            let number = text[start..end].to_owned();
            let want = digits(&number);
            let news = self.news.iter().find(|(texts, _)| {
                texts.iter().any(|t| bare_numbers(t).iter().any(|(s, e)| digits(&t[*s..*e]) == want))
            });
            match news {
                Some((_, source)) => {
                    let source = match source {
                        Some(id) => self::source(self.db, self.conversation, id)?,
                        None => None,
                    };
                    out.push(Inline::FromNews { text: number, label: FROM_NEWS, source, bold });
                }
                None => out.push(Inline::Unchecked { text: number, label: UNCHECKED, bold }),
            }
            from = end;
        }
        if from < text.len() {
            out.push(Inline::Text { text: text[from..].to_owned(), bold });
        }
        Ok(())
    }

    fn token(&self, inner: &str, bold: bool, out: &mut Vec<Inline>) -> Result<()> {
        let head = inner.split('.').next().unwrap_or_default();
        let placeholder = || Inline::Text { text: CANT_SHOW.to_owned(), bold };
        match head.split_once('_').map(|(p, _)| p) {
            Some("f") => out.push(match figure(self.db, self.conversation, inner, self.results)? {
                Some(figure) => Inline::Figure { figure, bold },
                None => placeholder(),
            }),
            Some("src") => out.push(match source(self.db, self.conversation, inner)? {
                Some(chip) => Inline::Source { chip },
                None => placeholder(),
            }),
            _ => out.push(Inline::Token { token: inner.to_owned(), bold }),
        }
        Ok(())
    }

    /// One line's runs: bold, tokens and text.
    fn line(&self, line: &str) -> Result<Vec<Inline>> {
        let mut out = vec![];
        let mut bold = false;
        let mut rest = line;
        loop {
            let star = rest.find("**");
            let open = rest.find('⟦');
            match (star, open) {
                (Some(s), o) if o.is_none_or(|o| s < o) => {
                    self.text(&rest[..s], bold, &mut out)?;
                    bold = !bold;
                    rest = &rest[s + 2..];
                }
                (_, Some(o)) => {
                    let after = &rest[o + '⟦'.len_utf8()..];
                    match after.find('⟧') {
                        Some(close) => {
                            self.text(&rest[..o], bold, &mut out)?;
                            self.token(&after[..close], bold, &mut out)?;
                            rest = &after[close + '⟧'.len_utf8()..];
                        }
                        None => {
                            self.text(rest, bold, &mut out)?;
                            break;
                        }
                    }
                }
                _ => {
                    self.text(rest, bold, &mut out)?;
                    break;
                }
            }
        }
        out.retain(|i| !matches!(i, Inline::Text { text, .. } if text.is_empty()));
        Ok(out)
    }
}

/// A list item's text and whether its list is ordered.
fn list_item(line: &str) -> Option<(bool, &str)> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some((false, rest));
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line.get(digits..)?;
    (digits > 0 && digits <= 3)
        .then(|| rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")))
        .flatten()
        .map(|r| (true, r))
}

fn table_cells(line: &str) -> Vec<&str> {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    inner.split('|').map(str::trim).collect()
}

fn separator(line: &str) -> bool {
    line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// An answer's text as blocks. `check` labels bare numbers; the user's own messages aren't checked.
pub fn blocks(
    db: &Connection,
    conversation: &str,
    results: &Results,
    text: &str,
    check: bool,
) -> Result<Vec<Block>> {
    let writer = Writer { db, conversation, results, news: results.news(), check };
    let mut out = vec![];
    let mut paragraph: Vec<&str> = vec![];
    let mut list: Option<(bool, Vec<Vec<Inline>>)> = None;
    let mut table: Vec<Vec<Vec<Inline>>> = vec![];
    let flush = |out: &mut Vec<Block>,
                 paragraph: &mut Vec<&str>,
                 list: &mut Option<(bool, Vec<Vec<Inline>>)>,
                 table: &mut Vec<Vec<Vec<Inline>>>|
     -> Result<()> {
        if !paragraph.is_empty() {
            out.push(Block::Paragraph { spans: writer.line(&paragraph.join(" "))? });
            paragraph.clear();
        }
        if let Some((ordered, items)) = list.take() {
            out.push(Block::List { ordered, items });
        }
        if !table.is_empty() {
            out.push(Block::Table { rows: std::mem::take(table) });
        }
        Ok(())
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            flush(&mut out, &mut paragraph, &mut list, &mut table)?;
        } else if line.starts_with('|') {
            if !paragraph.is_empty() || list.is_some() {
                flush(&mut out, &mut paragraph, &mut list, &mut table)?;
            }
            if !separator(line) {
                let row =
                    table_cells(line).into_iter().map(|c| writer.line(c)).collect::<Result<Vec<_>>>()?;
                table.push(row);
            }
        } else if let Some((ordered, item)) = list_item(line) {
            if !paragraph.is_empty() || !table.is_empty() || list.as_ref().is_some_and(|(o, _)| *o != ordered)
            {
                flush(&mut out, &mut paragraph, &mut list, &mut table)?;
            }
            let spans = writer.line(item)?;
            list.get_or_insert_with(|| (ordered, vec![])).1.push(spans);
        } else {
            if list.is_some() || !table.is_empty() {
                flush(&mut out, &mut paragraph, &mut list, &mut table)?;
            }
            // A heading is not in the subset; its text stays as a paragraph.
            paragraph.push(line.trim_start_matches('#').trim_start());
        }
    }
    flush(&mut out, &mut paragraph, &mut list, &mut table)?;
    Ok(out)
}

#[cfg(test)]
mod tests;
