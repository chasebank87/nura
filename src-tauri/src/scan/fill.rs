//! Fill in missing info: finds the people of a printed list among the customers, and fills only the fields
//! that are empty in Nura. A value a customer has is never changed unless the user taps that one difference.

use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    Mode, from_json, json,
    layout::{self, Cell, Spot, Word, plain},
    only,
    records::{self, Near, Record},
};
use crate::{
    error::{AppError, Reason, Result, invalid},
    records::{Row, counties, customers, merge::Match, protected, rows},
    vault::seal::Sealer,
};

/// The customer fields that a printed list can fill. The county comes with a ZIP, and the name can only be a
/// difference that the user taps.
pub const FILLABLE: [&str; 9] =
    ["zip", "address", "phone", "email", "birth_date", "member_id", "join_date", "current_coverage", "notes"];

/// Most people the question list offers for one row.
const CANDIDATES: usize = 10;

// Medicare match tags

/// Where a hidden Medicare ID was printed, and its keyed match tag in hex. Never the ID.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tag {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub tag: String,
}

/// The match tags of the Medicare IDs among words that are about to be hidden. The joined text is wiped.
pub fn tags(words: &[Word], hidden: &[usize], sealer: &Sealer) -> Vec<Tag> {
    let mut out: Vec<Tag> = vec![];
    for line in layout::lines(words) {
        let n = line.words.len();
        for start in 0..n {
            for end in start + 1..=n.min(start + 4) {
                let part = &line.words[start..end];
                if !part.iter().all(|w| hidden.contains(&w.i)) {
                    continue;
                }
                let text = Zeroizing::new(part.iter().map(|w| w.t.as_str()).collect::<Vec<_>>().join(" "));
                let after = text.rsplit(':').next().unwrap_or_default();
                let Some(value) = [&text[..], after]
                    .into_iter()
                    .find_map(|t| protected::parse(protected::Field::MedicareId, t).ok())
                else {
                    continue;
                };
                let tag = hex::encode(sealer.match_tag("medicare_id", &value));
                let x = part.iter().map(|w| w.x).fold(f64::MAX, f64::min);
                let y = part.iter().map(|w| w.y).fold(f64::MAX, f64::min);
                let right = part.iter().map(|w| w.x + w.w).fold(f64::MIN, f64::max);
                let bottom = part.iter().map(|w| w.y + w.h).fold(f64::MIN, f64::max);
                let found = Tag { x, y, w: right - x, h: bottom - y, tag };
                if !out.contains(&found) {
                    out.push(found);
                }
            }
        }
    }
    out
}

/// The Medicare match tag printed in a person's cells. Two different ones say nothing.
pub fn tags_of(cells: &[Spot], pages: &HashMap<String, Vec<Tag>>) -> Option<Vec<u8>> {
    let mut found = BTreeSet::new();
    for spot in cells {
        for tag in pages.get(&spot.page).into_iter().flatten() {
            let (cx, cy) = (tag.x + tag.w / 2.0, tag.y + tag.h / 2.0);
            if cx >= spot.x && cx <= spot.x + spot.w && cy >= spot.y && cy <= spot.y + spot.h {
                found.insert(tag.tag.clone());
            }
        }
    }
    match found.len() {
        1 => found.pop_first().and_then(|t| hex::decode(t).ok()),
        _ => None,
    }
}

// Names

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NameFit {
    Same,
    /// The same but for a suffix such as Jr on one side.
    Near,
    /// The same first and last name, but both sides have a middle name and they differ.
    Middle,
    No,
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| w.replace('\'', "").to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

fn suffix(word: &str) -> bool {
    customers::SUFFIXES.contains(&word)
}

fn sorted(mut all: Vec<String>) -> Vec<String> {
    all.sort();
    all
}

fn bare(all: &[String]) -> Vec<String> {
    sorted(all.iter().filter(|w| !suffix(w)).cloned().collect())
}

/// The first word of a first name and a whole last name, as the index keys them.
fn parts(first: Option<&str>, last: Option<&str>) -> Option<(String, Vec<String>)> {
    let first = words(first?).into_iter().next()?;
    let last = words(last?);
    (!last.is_empty()).then_some((first, last))
}

fn customer_parts(first: Option<&str>, last: Option<&str>, whole: &str) -> Option<(String, Vec<String>)> {
    parts(first, last).or_else(|| {
        let (f, l) = customers::split(whole);
        parts(f.as_deref(), l.as_deref())
    })
}

/// The words of a first name after the first one.
fn middles(first: Option<&str>) -> Vec<String> {
    first.map(|f| words(f).into_iter().skip(1).filter(|w| !suffix(w)).collect()).unwrap_or_default()
}

fn initial(word: &str) -> bool {
    word.chars().count() == 1
}

/// Middle names fit when one side has none, or each one on the shorter side is on the other, as a name or its
/// initial.
fn middles_fit(a: &[String], b: &[String]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let fits =
        |s: &str, l: &str| s == l || (initial(s) && l.starts_with(s)) || (initial(l) && s.starts_with(l));
    short.iter().all(|s| long.iter().any(|l| fits(s, l)))
}

/// How a printed name fits a customer. A missing middle name, initials, case and signs don't count. Two
/// different middle names do. Nicknames are no fit.
pub fn name_fit(paper: &str, first: Option<&str>, last: Option<&str>, whole: &str) -> NameFit {
    let (on_paper, in_nura) = (words(paper), words(whole));
    if on_paper.is_empty() || in_nura.is_empty() {
        return NameFit::No;
    }
    if sorted(on_paper.clone()) == sorted(in_nura.clone()) {
        return NameFit::Same;
    }
    let (pf, pl) = customers::split(paper);
    let printed = parts(pf.as_deref(), pl.as_deref());
    let customer = customer_parts(first, last, whole);
    if let (Some((a, x)), Some((b, y))) = (&printed, &customer) {
        let customer_first =
            if parts(first, last).is_some() { first.map(str::to_owned) } else { customers::split(whole).0 };
        if a == b && x == y {
            return if middles_fit(&middles(pf.as_deref()), &middles(customer_first.as_deref())) {
                NameFit::Same
            } else {
                NameFit::Middle
            };
        }
        if a == b && bare(x) == bare(y) && !bare(x).is_empty() {
            return NameFit::Near;
        }
    }
    let (x, y) = (bare(&on_paper), bare(&in_nura));
    if !x.is_empty() && x == y { NameFit::Near } else { NameFit::No }
}

/// Live customers, found by name without looking at every one for each row, and by member ID.
pub struct Names {
    pub people: Vec<Row>,
    by: HashMap<String, Vec<usize>>,
    at: HashMap<String, usize>,
    /// Who has each member ID: the customer's own, or a policy number kept before customers had one.
    ids: HashMap<String, Vec<usize>>,
}

fn keys(whole: &str, first: Option<&str>, last: Option<&str>) -> Vec<String> {
    let mut out = vec![format!("w:{}", bare(&words(whole)).join(" "))];
    if let Some((first, last)) = customer_parts(first, last, whole) {
        out.push(format!("p:{first}|{}", bare(&last).join(" ")));
    }
    out
}

impl Names {
    pub fn load(db: &Connection) -> Result<Self> {
        Ok(Self::new(rows(db, "SELECT * FROM customer WHERE deleted_at IS NULL ORDER BY name, id", [])?))
    }

    pub fn new(people: Vec<Row>) -> Self {
        let mut by: HashMap<String, Vec<usize>> = HashMap::new();
        let mut at = HashMap::new();
        let mut ids: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, row) in people.iter().enumerate() {
            at.insert(text(row, "id").unwrap_or_default(), i);
            if let Some(key) = text(row, "member_id").and_then(|m| member_key(&m)) {
                ids.entry(key).or_default().push(i);
            }
            let name = text(row, "name").unwrap_or_default();
            for key in keys(&name, text(row, "first_name").as_deref(), text(row, "last_name").as_deref()) {
                let list = by.entry(key).or_default();
                if !list.contains(&i) {
                    list.push(i);
                }
            }
        }
        Self { people, by, at, ids }
    }

    /// Adds a number that a customer's policy keeps, which scans stored before customers had a member ID.
    pub fn add_id(&mut self, customer: &str, number: &str) {
        let (Some(i), Some(key)) = (self.at.get(customer).copied(), member_key(number)) else { return };
        let list = self.ids.entry(key).or_default();
        if !list.contains(&i) {
            list.push(i);
        }
    }

    /// The customers who have a member ID.
    fn owners(&self, key: &str) -> &[usize] {
        self.ids.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn get(&self, id: &str) -> Option<&Row> {
        self.at.get(id).map(|i| &self.people[*i])
    }

    /// Customers whose name is the same as the printed one, or the same but for a suffix.
    pub fn find(&self, paper: &str) -> Vec<(usize, NameFit)> {
        let (first, last) = customers::split(paper);
        let mut seen = BTreeSet::new();
        let mut out = vec![];
        for key in keys(paper, first.as_deref(), last.as_deref()) {
            for i in self.by.get(&key).into_iter().flatten() {
                if !seen.insert(*i) {
                    continue;
                }
                let row = &self.people[*i];
                let fit = name_fit(
                    paper,
                    text(row, "first_name").as_deref(),
                    text(row, "last_name").as_deref(),
                    &text(row, "name").unwrap_or_default(),
                );
                if fit != NameFit::No {
                    out.push((*i, fit));
                }
            }
        }
        out
    }
}

// Details that agree

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    BirthDate,
    Phone,
    Street,
    Zip,
    MedicareId,
    /// The carrier's member ID, kept on the customer or as a policy number.
    MemberId,
}

/// Member IDs and Medicare IDs belong to one person each, so one that agrees tells two namesakes apart.
fn unique(detail: &Detail) -> bool {
    matches!(detail, Detail::MemberId | Detail::MedicareId)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreement {
    Agree,
    Differ,
}

fn text(row: &Row, field: &str) -> Option<String> {
    row.get(field).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned)
}

/// The ten digits of a US phone number, without a leading 1 or an extension.
pub fn phone_key(phone: &str) -> Option<String> {
    let lower = phone.to_lowercase();
    let main = lower.split(['x', '#']).next().unwrap_or_default();
    let main = main.split("ext").next().unwrap_or_default();
    let mut digits: String = main.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 11 && digits.starts_with('1') {
        digits.remove(0);
    }
    digits.truncate(10);
    (digits.len() >= 7).then_some(digits)
}

/// A member ID written one way: capitals, without spaces, dashes or other signs. Too short to tell people
/// apart is nothing.
pub fn member_key(id: &str) -> Option<String> {
    let key: String = id.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_uppercase();
    (key.len() >= 5).then_some(key)
}

/// The first five digits of a ZIP.
pub fn zip_key(zip: &str) -> Option<String> {
    let five: String = zip.trim().chars().take(5).collect();
    (five.len() == 5 && five.bytes().all(|b| b.is_ascii_digit())).then_some(five)
}

const STREET: &[(&str, &[&str])] = &[
    ("st", &["st", "street", "str"]),
    ("ave", &["ave", "av", "avenue"]),
    ("rd", &["rd", "road"]),
    ("dr", &["dr", "drive"]),
    ("ln", &["ln", "lane"]),
    ("ct", &["ct", "court"]),
    ("blvd", &["blvd", "boulevard"]),
    ("pl", &["pl", "place"]),
    ("cir", &["cir", "circle"]),
    ("way", &["way"]),
    ("pkwy", &["pkwy", "parkway"]),
    ("hwy", &["hwy", "highway"]),
    ("ter", &["ter", "terrace"]),
];
const UNITS: &[&str] = &["apt", "apartment", "unit", "suite", "ste"];

/// The house number and the street, with the suffix written one way and any unit left out. Without a suffix
/// it is the number and the next two words. A unit before the street, as in "APT 5, 248 Birch Rd", is passed
/// over. Nothing when the address doesn't start with a number.
pub fn street_key(address: &str) -> Option<String> {
    let unit = |part: &str| {
        part.split_whitespace()
            .next()
            .is_some_and(|t| t.starts_with('#') || UNITS.contains(&plain(t).as_str()))
    };
    let first = address.split(',').find(|part| !unit(part)).unwrap_or_default();
    let tokens: Vec<&str> = first.split_whitespace().collect();
    let number = plain(tokens.first()?);
    if !number.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut out = vec![number];
    let mut rest = vec![];
    for token in &tokens[1..] {
        let word = plain(token);
        if token.starts_with('#') || UNITS.contains(&word.as_str()) {
            break;
        }
        if word.is_empty() {
            continue;
        }
        if let Some((short, _)) = STREET.iter().find(|(_, all)| all.contains(&word.as_str())) {
            out.extend(rest);
            out.push((*short).to_owned());
            return Some(out.join(" "));
        }
        rest.push(word);
    }
    out.extend(rest.into_iter().take(2));
    (out.len() > 1).then(|| out.join(" "))
}

/// Two-letter codes of states and places with ZIPs.
const STATES: &[&str] = &[
    "AL", "AK", "AZ", "AR", "CA", "CO", "CT", "DE", "DC", "FL", "GA", "HI", "ID", "IL", "IN", "IA", "KS",
    "KY", "LA", "ME", "MD", "MA", "MI", "MN", "MS", "MO", "MT", "NE", "NV", "NH", "NJ", "NM", "NY", "NC",
    "ND", "OH", "OK", "OR", "PA", "RI", "SC", "SD", "TN", "TX", "UT", "VT", "VA", "WA", "WV", "WI", "WY",
    "PR", "VI", "GU", "AS", "MP", "AA", "AE", "AP",
];

/// The ZIP at the very end of an address, after a state code, such as 45040 in "12 Elm St, Mason OH 45040".
pub fn zip_in_address(address: &str) -> Option<String> {
    let tokens: Vec<&str> =
        address.split([' ', ',', '\t', '\n']).map(str::trim).filter(|t| !t.is_empty()).collect();
    let [.., state, zip] = tokens[..] else { return None };
    if tokens.len() < 3 || !STATES.contains(&state) {
        return None;
    }
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let ok = match zip.split_once('-') {
        Some((five, four)) => digits(five, 5) && digits(four, 4),
        None => digits(zip, 5),
    };
    ok.then(|| zip.to_owned())
}

/// The county of a ZIP, when it names only one.
pub fn county_for(zip: &str) -> Option<&'static str> {
    match counties::candidates(zip) {
        [one] => Some(one),
        _ => None,
    }
}

/// A ZIP on paper, from its own column or the end of the address.
fn zip_of(row: &Row) -> Option<String> {
    text(row, "zip").or_else(|| text(row, "address").and_then(|a| zip_in_address(&a)))
}

/// What the paper and a customer say about the details that tell people apart. Missing ones are left out.
pub fn details(
    paper: &Row,
    paper_zip: Option<&str>,
    tag: Option<&[u8]>,
    customer: &Row,
    customer_tag: Option<&[u8]>,
) -> Vec<(Detail, Agreement)> {
    let mut out = vec![];
    let mut put = |detail, a: Option<String>, b: Option<String>| {
        if let (Some(a), Some(b)) = (a, b) {
            out.push((detail, if a == b { Agreement::Agree } else { Agreement::Differ }));
        }
    };
    put(Detail::BirthDate, text(paper, "birth_date"), text(customer, "birth_date"));
    put(
        Detail::Phone,
        text(paper, "phone").and_then(|p| phone_key(&p)),
        text(customer, "phone").and_then(|p| phone_key(&p)),
    );
    put(
        Detail::Street,
        text(paper, "address").and_then(|a| street_key(&a)),
        text(customer, "address").and_then(|a| street_key(&a)),
    );
    put(Detail::Zip, paper_zip.and_then(zip_key), zip_of(customer).as_deref().and_then(zip_key));
    put(Detail::MedicareId, tag.map(hex::encode), customer_tag.map(hex::encode));
    out
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub fit: NameFit,
    pub agree: Vec<Detail>,
    pub differ: Vec<Detail>,
    /// Same email. It never fills without asking.
    pub hints: Vec<Match>,
    /// What Nura has for the details that tell people apart, to set beside the paper.
    pub values: Vec<(&'static str, String)>,
    /// The customer's version when the review was made. Saying "Same person" sends it back.
    pub version: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum Class {
    NoName,
    NotInNura,
    /// One customer for sure: the same name and at least one more detail.
    Match(String),
    /// Is this the same person?
    Question(Vec<Candidate>),
}

fn hints(paper: &Row, customer: &Row) -> Vec<Match> {
    let mut out = vec![];
    let email = |r: &Row| text(r, "email").map(|e| e.to_lowercase());
    if email(paper).is_some() && email(paper) == email(customer) {
        out.push(Match::Email);
    }
    out
}

/// True when a customer could still be the printed person: no birth date or Medicare ID says otherwise.
fn could_be(c: &Candidate) -> bool {
    !c.differ.iter().any(|d| matches!(d, Detail::BirthDate | Detail::MedicareId))
}

/// Who a printed person is, by owner decision 3: a row fills without asking only when the name and at least one
/// more detail agree (birth date, phone, street, ZIP, Medicare ID or member ID), the birth date and Medicare ID
/// don't differ, and no other customer could be them. Another customer with the name, or the name but for a
/// suffix or middle name, makes it a question, even one who has no details in Nura to compare. A member ID or
/// Medicare ID that agrees for only one of them settles it, as those belong to one person. A member ID that two
/// customers share, or that belongs to a customer by another name, settles nothing, and the row is always asked.
/// So does one that agrees for a customer whose birth date or Medicare ID says it isn't them.
pub fn classify(
    paper: &Row,
    tag: Option<&[u8]>,
    names: &Names,
    customer_tags: &HashMap<String, Vec<u8>>,
) -> Class {
    let Some(name) = text(paper, "name") else { return Class::NoName };
    let zip = zip_of(paper);
    let member = text(paper, "member_id").and_then(|m| member_key(&m));
    let owners = member.as_deref().map_or(&[][..], |k| names.owners(k));
    let mut candidates: Vec<Candidate> = names
        .find(&name)
        .into_iter()
        .map(|(i, fit)| {
            let row = &names.people[i];
            let id = text(row, "id").unwrap_or_default();
            let mut found =
                details(paper, zip.as_deref(), tag, row, customer_tags.get(&id).map(Vec::as_slice));
            if member.is_some() {
                if owners.contains(&i) {
                    found.push((Detail::MemberId, Agreement::Agree));
                } else if text(row, "member_id").and_then(|m| member_key(&m)).is_some() {
                    found.push((Detail::MemberId, Agreement::Differ));
                }
            }
            let with = |a: Agreement| found.iter().filter(|(_, x)| *x == a).map(|(d, _)| *d).collect();
            Candidate {
                name: text(row, "name").unwrap_or_default(),
                id,
                fit,
                agree: with(Agreement::Agree),
                differ: with(Agreement::Differ),
                hints: hints(paper, row),
                values: ["birth_date", "phone", "address", "zip"]
                    .into_iter()
                    .filter_map(|f| text(row, f).map(|v| (f, v)))
                    .collect(),
                version: row.get("version").and_then(Value::as_i64),
            }
        })
        .collect();
    if candidates.is_empty() {
        return Class::NotInNura;
    }
    // A member ID that is someone else's, by another name, says this may not be who Nura thinks.
    let elsewhere = !owners.is_empty() && !candidates.iter().any(|c| c.agree.contains(&Detail::MemberId));
    if owners.len() < 2 && !elsewhere {
        let possible: Vec<&Candidate> = candidates.iter().filter(|c| could_be(c)).collect();
        // One who could be them and one whose own ID agrees: either one alone settles it.
        let by_id: Vec<&&Candidate> = possible.iter().filter(|c| c.agree.iter().any(unique)).collect();
        let sure = match (&possible[..], &by_id[..]) {
            ([one], _) if !one.agree.is_empty() => Some(*one),
            (_, [one]) => Some(**one),
            _ => None,
        };
        // An ID that agrees for anyone else, also one whose birth date says otherwise, leaves it to the user.
        let sure =
            sure.filter(|s| candidates.iter().filter(|c| c.agree.iter().any(unique)).all(|c| c.id == s.id));
        if let Some(one) = sure.filter(|c| c.fit == NameFit::Same) {
            return Class::Match(one.id.clone());
        }
    }
    candidates
        .sort_by(|a, b| b.agree.len().cmp(&a.agree.len()).then(a.name.cmp(&b.name)).then(a.id.cmp(&b.id)));
    candidates.truncate(CANDIDATES);
    Class::Question(candidates)
}

// Values

/// True for a value that a fill may write: nothing, or only spaces.
pub fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

/// True when two rows for one customer print the same value. An address with its town and one without are two
/// values to choose from, so the longer one isn't lost.
fn alike(field: &str, a: &str, b: &str) -> bool {
    if field == "address" { plain(a) == plain(b) } else { same(field, a, b) }
}

/// True when a value on paper says the same as the one in Nura, so no difference is listed.
pub fn same(field: &str, now: &str, paper: &str) -> bool {
    match field {
        "name" => sorted(words(now)) == sorted(words(paper)),
        "phone" => {
            let digits = |s: &str| {
                let mut d: String = s.chars().filter(char::is_ascii_digit).collect();
                if d.len() == 11 && d.starts_with('1') {
                    d.remove(0);
                }
                d
            };
            digits(now) == digits(paper)
        }
        "email" => now.trim().to_lowercase() == paper.trim().to_lowercase(),
        "address" => {
            // The same street, where one side only adds the town, state or ZIP, says the same.
            let (a, b) = (plain(now), plain(paper));
            let street_only = |s: &str| !s.contains(',');
            a == b
                || (street_key(now).is_some()
                    && street_key(now) == street_key(paper)
                    && (street_only(now) || street_only(paper) || a.starts_with(&b) || b.starts_with(&a)))
        }
        "member_id" => {
            let key =
                |s: &str| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_uppercase();
            key(now) == key(paper)
        }
        _ => now.trim() == paper.trim(),
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum From {
    Paper,
    /// A ZIP at the end of the printed address.
    Address,
    /// A county that the ZIP names.
    Zip,
}

/// A blank in Nura that the paper fills.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Fill {
    /// The printed row it comes from.
    pub row: String,
    pub field: &'static str,
    pub value: Option<String>,
    /// What was printed, for a value that needs a look.
    pub printed: String,
    pub from: From,
    pub marks: Vec<super::fields::Mark>,
    pub settled: bool,
    /// The county by name.
    pub shown: Option<String>,
    pub spots: Vec<Spot>,
}

impl Fill {
    /// It fills without another look.
    pub fn ready(&self) -> bool {
        self.value.is_some() && (self.marks.is_empty() || self.settled)
    }
}

/// A value in Nura that the paper says otherwise. It changes only when the user taps it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Diff {
    pub row: String,
    pub field: &'static str,
    pub now: String,
    pub paper: String,
    pub used: bool,
    /// Nura isn't sure it read the paper right, so it can't be used before the value is checked.
    pub open: bool,
    pub spots: Vec<Spot>,
}

#[derive(Default, Debug)]
pub struct Look {
    pub fills: Vec<Fill>,
    pub diffs: Vec<Diff>,
}

impl Look {
    fn ready(&self, field: &str) -> Option<&Fill> {
        self.fills.iter().find(|f| f.field == field && f.ready())
    }

    /// A difference the user can take from paper.
    fn diff(&self, field: &str) -> Option<&Diff> {
        self.diffs.iter().find(|d| d.field == field && !d.open)
    }
}

/// What one printed person fills and where they differ from a customer.
pub fn look(record: &Record, now: &Row) -> Look {
    let mut out = Look::default();
    let read = |field: &str| record.reads.iter().find(|r| r.field == field);
    let quiet = |r: &super::fields::Read| {
        r.marks.iter().any(|m| matches!(m, super::fields::Mark::Hidden | super::fields::Mark::NotPrinted))
    };
    for field in FILLABLE {
        let (found, from) = match (field, read(field)) {
            ("zip", None) => match read("address") {
                Some(address) => {
                    let value = address.value.as_deref().and_then(zip_in_address);
                    let printed = zip_in_address(&address.read);
                    if value.is_none() && printed.is_none() {
                        continue;
                    }
                    let mut zip = address.clone();
                    zip.value = value;
                    zip.read = printed.unwrap_or_default();
                    (zip, From::Address)
                }
                None => continue,
            },
            (_, Some(r)) => (r.clone(), From::Paper),
            (_, None) => continue,
        };
        let in_nura = now.get(field).cloned().unwrap_or(Value::Null);
        if blank(&in_nura) {
            // A ZIP that doesn't go with the customer's address doesn't fill.
            if field == "zip" && zip_against_address(record, now, &found) {
                continue;
            }
            let open = found.open();
            if (found.value.is_some() && !open) || (open && !found.read.trim().is_empty() && !quiet(&found)) {
                out.fills.push(Fill {
                    row: record.id.clone(),
                    field,
                    value: found.value.clone(),
                    printed: found.read.clone(),
                    from,
                    marks: if found.settled { vec![] } else { found.marks.clone() },
                    settled: found.settled,
                    shown: None,
                    spots: found.spots.clone(),
                });
            }
        } else if let (Some(paper), Some(now)) = (&found.value, in_nura.as_str())
            && !same(field, now, paper)
        {
            // Every difference is listed, also one Nura isn't sure it read right.
            let open = found.open();
            out.diffs.push(Diff {
                row: record.id.clone(),
                field,
                now: now.to_owned(),
                paper: paper.clone(),
                used: !open && record.fields.iter().any(|f| f == field),
                open,
                spots: found.spots.clone(),
            });
        }
    }
    if let Some(name) = read("name")
        && let (Some(paper), Some(now)) = (&name.value, now.get("name").and_then(Value::as_str))
        && !same("name", now, paper)
    {
        let open = name.open();
        out.diffs.push(Diff {
            row: record.id.clone(),
            field: "name",
            now: now.to_owned(),
            paper: paper.clone(),
            used: !open && record.fields.iter().any(|f| f == "name"),
            open,
            spots: name.spots.clone(),
        });
    }
    out
}

/// True when a printed ZIP would not go with the address the customer has: that address ends in another ZIP, or
/// it ends in none and the paper prints another street. Then the ZIP fills only when the user takes the paper's
/// address too.
fn zip_against_address(record: &Record, now: &Row, zip: &super::fields::Read) -> bool {
    let Some(address) = text(now, "address") else { return false };
    if record.fields.iter().any(|f| f == "address") {
        return false;
    }
    let paper = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    let printed = paper(zip.value.as_deref()).or_else(|| paper(Some(&zip.read)));
    // An address in Nura that ends in a ZIP says which ZIP goes with it.
    if let (Some(mine), Some(printed)) = (zip_in_address(&address), printed) {
        return zip_key(&mine) != zip_key(&printed);
    }
    record
        .reads
        .iter()
        .find(|r| r.field == "address")
        .and_then(|r| r.value.clone().or_else(|| paper(Some(&r.read))))
        .is_some_and(|printed| match (street_key(&address), street_key(&printed)) {
            (Some(mine), Some(theirs)) => mine != theirs,
            _ => !same("address", &address, &printed),
        })
}

/// What a column that only helps, such as County, prints for a person.
fn printed(record: &Record, field: &str) -> Option<String> {
    let at = record.mapping.iter().position(|m| m.as_deref() == Some(field))?;
    record.cells.get(at).and_then(says)
}

/// The text of a cell that only helps. A cell with a doubt, such as one between two rows of a photo, may be a
/// neighbour's, so it says nothing.
fn says(cell: &Cell) -> Option<String> {
    Some(cell.text.trim().to_owned()).filter(|t| !t.is_empty() && !super::fields::doubted(cell))
}

/// The county of a ZIP: the one it names, or the one of its counties that a County column prints.
fn county_of(zip: &str, printed: Option<&str>) -> Option<(&'static str, From)> {
    if let Some(one) = county_for(zip) {
        return Some((one, From::Zip));
    }
    let name = counties::normalize(printed?);
    let mut fits = counties::candidates(zip)
        .iter()
        .filter(|fips| counties::find(fips).is_some_and(|(n, _)| counties::normalize(n) == name));
    match (fits.next(), fits.next()) {
        (Some(one), None) => Some((one, From::Paper)),
        _ => None,
    }
}

/// The county that comes with a ZIP the paper fills, when the customer has none.
fn county(record: &Record, zip: &str, now: &Row) -> Option<Fill> {
    if !blank(now.get("county_fips").unwrap_or(&Value::Null)) {
        return None;
    }
    let printed = printed(record, "county");
    let (fips, from) = county_of(zip, printed.as_deref())?;
    Some(Fill {
        row: record.id.clone(),
        field: "county_fips",
        value: Some(fips.to_owned()),
        printed: printed.unwrap_or_default(),
        from,
        marks: vec![],
        settled: true,
        shown: counties::find(fips).map(|(name, state)| format!("{name}, {state}")),
        spots: vec![],
    })
}

/// The values that one record writes to its customer: its fields, and the county of a ZIP.
pub fn patch(record: &Record, now: &Row) -> Row {
    let found = look(record, now);
    let mut out = Row::new();
    for field in &record.fields {
        if let Some(fill) = found.ready(field) {
            out.insert(field.clone(), fill.value.clone().into());
        } else if let Some(diff) = found.diff(field) {
            out.insert(field.clone(), diff.paper.clone().into());
            if field == "name"
                && let Some(name) = record.reads.iter().find(|r| r.field == "name")
            {
                out.insert("first_name".into(), name.first.clone().into());
                out.insert("last_name".into(), name.last.clone().into());
            }
        }
    }
    if let Some(zip) = out.get("zip").and_then(Value::as_str).filter(|_| blank(&now["zip"]))
        && let Some(county) = county(record, zip, now)
    {
        out.insert("county_fips".into(), county.value.into());
    }
    out
}

// Decisions and the plan

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Name and one more detail agreed.
    Auto,
    /// The user said that it is the same person.
    Confirmed,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Ready,
    /// Only values that need a look first.
    Check,
    Question,
    /// The customer changed since the user looked.
    Changed,
    /// The customer is in Trash now.
    Gone,
    /// The customer has everything this row shows.
    Nothing,
    NotInNura,
    NoName,
    /// The user skipped this row.
    Skipped,
}

/// Two rows for one customer that print different values for one blank.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Conflict {
    pub field: &'static str,
    /// The row and its value.
    pub values: Vec<(String, String)>,
    /// The row whose value the user chose.
    pub chosen: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    pub how: Option<How>,
    pub paper_name: String,
    /// What the paper says about the details that tell people apart.
    pub paper: Vec<(&'static str, String)>,
    pub customer: Option<Near>,
    /// The customer's version that this entry shows. A decision sends it back, so a value the user never saw is
    /// never written.
    pub version: Option<i64>,
    pub fills: Vec<Fill>,
    pub differences: Vec<Diff>,
    pub candidates: Vec<Candidate>,
    pub conflicts: Vec<Conflict>,
    /// Other rows of the scan that are the same customer.
    pub rows: Vec<String>,
    pub spots: Vec<Spot>,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Skipped {
    pub not_in_nura: usize,
    pub no_name: usize,
    pub by_you: usize,
    pub unread_lines: usize,
}

#[derive(Serialize, Debug, Default)]
pub struct Summary {
    /// Customers that "Fill N customers" writes.
    pub customers: usize,
    /// Values that it writes.
    pub values: usize,
    pub by_field: Vec<(&'static str, usize)>,
    pub questions: usize,
    /// Paper values that need a look before they fill.
    pub checks: usize,
    pub changed: usize,
    pub nothing: usize,
    pub skipped: Skipped,
}

/// Holds paper values and customer names, so it only goes to the page.
#[derive(Serialize, Debug)]
pub struct Plan {
    pub summary: Summary,
    pub entries: Vec<Entry>,
}

/// What a plan needs besides the records: customers by name, and Medicare match tags on both sides.
struct Known {
    names: Names,
    customer_tags: HashMap<String, Vec<u8>>,
    pages: HashMap<String, Vec<Tag>>,
    how: HashMap<String, How>,
}

impl Known {
    fn load(db: &Connection) -> Result<Self> {
        let mut customer_tags = HashMap::new();
        let mut query =
            db.prepare_cached("SELECT customer_id, match_tag FROM protected WHERE field = 'medicare_id'")?;
        let mut found = query.query([])?;
        while let Some(r) = found.next()? {
            if let Some(tag) = r.get::<_, Option<Vec<u8>>>(1)? {
                customer_tags.insert(r.get(0)?, tag);
            }
        }
        let mut pages = HashMap::new();
        let mut query = db.prepare_cached("SELECT id, tags FROM scan_page WHERE tags IS NOT NULL")?;
        let mut found = query.query([])?;
        while let Some(r) = found.next()? {
            let text: String = r.get(1)?;
            pages.insert(r.get(0)?, from_json::<Vec<Tag>>(&text)?);
        }
        let mut how = HashMap::new();
        let mut query = db.prepare_cached("SELECT id, how FROM scan_record WHERE how IS NOT NULL")?;
        let mut found = query.query([])?;
        while let Some(r) = found.next()? {
            let text: String = r.get(1)?;
            how.insert(r.get(0)?, if text == "auto" { How::Auto } else { How::Confirmed });
        }
        let mut names = Names::load(db)?;
        // Scans kept the member ID as the policy number before customers had one.
        let mut query = db.prepare_cached(
            "SELECT customer_id, policy_number FROM policy WHERE deleted_at IS NULL AND policy_number IS NOT NULL",
        )?;
        let mut found = query.query([])?;
        while let Some(r) = found.next()? {
            names.add_id(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?);
        }
        Ok(Self { names, customer_tags, pages, how })
    }

    fn class(&self, record: &Record, records: &[Record]) -> Class {
        // Most people are on one line, so the others are looked for only when there are more.
        let lines: Vec<&Record> = if record.lines.len() > 1 {
            records.iter().filter(|r| r.lead == record.id).collect()
        } else {
            vec![record]
        };
        let spots: Vec<Spot> =
            lines.iter().flat_map(|r| r.cells.iter().flat_map(|c| c.spots.clone())).collect();
        let tag = tags_of(&spots, &self.pages);
        classify(&record.row(), tag.as_deref(), &self.names, &self.customer_tags)
    }

    fn version(&self, id: &str) -> Option<i64> {
        self.names.get(id).and_then(|r| r["version"].as_i64())
    }
}

fn open_leads(records: &[Record]) -> impl Iterator<Item = &Record> {
    records.iter().filter(|r| r.leads() && !r.finished())
}

/// The fields of each decided record, with the values two rows for one customer agree on given to the first
/// row, and a value they disagree on only to the row the user chose. `prior` is what each record holds now.
fn assign(
    decided: &[(&Record, &str)],
    known: &Known,
    prior: &HashMap<String, Vec<String>>,
) -> (HashMap<String, Vec<String>>, HashMap<String, Vec<Conflict>>) {
    let mut fields: HashMap<String, Vec<String>> = HashMap::new();
    let mut conflicts: HashMap<String, Vec<Conflict>> = HashMap::new();
    let mut targets: Vec<&str> = decided.iter().map(|(_, t)| *t).collect();
    targets.sort_unstable();
    targets.dedup();
    for target in targets {
        let Some(now) = known.names.get(target) else { continue };
        let group: Vec<(&Record, Look)> =
            decided.iter().filter(|(_, t)| *t == target).map(|(r, _)| (*r, look(r, now))).collect();
        let mut taken: BTreeSet<&str> = BTreeSet::new();
        for (record, found) in &group {
            let had = prior.get(&record.id).cloned().unwrap_or_default();
            let mut mine: Vec<String> = vec![];
            for fill in found.fills.iter().filter(|f| f.ready() && f.from != From::Zip) {
                let values: Vec<(String, String)> = group
                    .iter()
                    .filter_map(|(r, l)| {
                        l.ready(fill.field).map(|f| (r.id.clone(), f.value.clone().unwrap_or_default()))
                    })
                    .collect();
                let agree = values.iter().all(|(_, v)| alike(fill.field, v, &values[0].1));
                if agree {
                    if taken.insert(fill.field) {
                        mine.push(fill.field.to_owned());
                    }
                    continue;
                }
                let choosers: Vec<&String> = group
                    .iter()
                    .filter(|(r, _)| prior.get(&r.id).is_some_and(|p| p.iter().any(|f| f == fill.field)))
                    .map(|(r, _)| &r.id)
                    .collect();
                let chosen = if let [one] = choosers[..] { Some(one.clone()) } else { None };
                if chosen.as_ref() == Some(&record.id) {
                    mine.push(fill.field.to_owned());
                }
                let list = conflicts.entry(target.to_owned()).or_default();
                if !list.iter().any(|c| c.field == fill.field) {
                    list.push(Conflict { field: fill.field, values, chosen });
                }
            }
            for diff in found.diffs.iter().filter(|d| !d.open) {
                if had.iter().any(|f| f == diff.field) {
                    mine.push(diff.field.to_owned());
                }
            }
            fields.insert(record.id.clone(), mine);
        }
    }
    (fields, conflicts)
}

/// Brings every decision up to date with the customers and the paper, the first step of the review. A row
/// that matches for sure is approved by itself. One whose customer changed or went to Trash waits for a tap.
pub fn refresh(db: &Connection) -> Result<()> {
    only(db, Mode::Fill)?;
    records::follow_undo(db)?;
    let records = records::all(db)?;
    let known = Known::load(db)?;
    // (record, target, version, how) for every person who is someone, and those who wait.
    let mut decided: Vec<(&Record, &str)> = vec![];
    let mut versions: HashMap<String, (Option<i64>, How)> = HashMap::new();
    let mut waiting: Vec<&Record> = vec![];
    let mut nobody: Vec<&Record> = vec![];
    for record in open_leads(&records).filter(|r| r.state != "skipped") {
        let how = known.how.get(&record.id).copied();
        let target = record.target.as_deref().filter(|_| record.action.as_deref() == Some("update"));
        if let (Some(How::Confirmed), Some(target)) = (how, target) {
            if known.version(target).is_some_and(|v| Some(v) == record.target_version) {
                decided.push((record, target));
                versions.insert(record.id.clone(), (record.target_version, How::Confirmed));
            } else {
                waiting.push(record);
            }
            continue;
        }
        // A customer who was going to be filled and is in Trash now is asked about again.
        if let Some(target) = target
            && !record.fields.is_empty()
            && known.version(target).is_none()
        {
            waiting.push(record);
            continue;
        }
        match known.class(record, &records) {
            Class::Match(found) => {
                let live = known.version(&found);
                let was = target == Some(found.as_str()) && !record.fields.is_empty();
                if was && record.target_version != live {
                    waiting.push(record);
                } else if let Some(target) = known.names.get(&found).and_then(|r| r["id"].as_str()) {
                    decided.push((record, target));
                    versions.insert(record.id.clone(), (live, How::Auto));
                }
            }
            _ => nobody.push(record),
        }
    }
    let prior: HashMap<String, Vec<String>> =
        records.iter().map(|r| (r.id.clone(), r.fields.clone())).collect();
    let (fields, _) = assign(&decided, &known, &prior);
    for (record, target) in &decided {
        let mine = fields.get(&record.id).cloned().unwrap_or_default();
        let (version, how) = versions[&record.id];
        let state = if mine.is_empty() { "open" } else { "approved" };
        write(db, &records, record, Some(target), version, Some(how), &mine, state)?;
    }
    for record in waiting {
        records::set_state(db, &records, &record.id, "open")?;
    }
    for record in nobody {
        if record.target.is_some() || record.state != "open" || !record.fields.is_empty() {
            write(db, &records, record, None, None, None, &[], "open")?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write(
    db: &Connection,
    records: &[Record],
    record: &Record,
    target: Option<&str>,
    version: Option<i64>,
    how: Option<How>,
    fields: &[String],
    state: &str,
) -> Result<()> {
    let how = how.map(|h| if h == How::Auto { "auto" } else { "confirmed" });
    db.execute(
        "UPDATE scan_record SET action = ?2, target = ?3, target_version = ?4, fields = ?5, how = ?6 WHERE id = ?1",
        params![record.id, target.map(|_| "update"), target, version, json(fields)?, how],
    )?;
    records::set_state(db, records, &record.id, state)
}

/// Every printed person, what Nura would fill for them, and what needs the user.
pub fn plan(db: &Connection) -> Result<Plan> {
    only(db, Mode::Fill)?;
    let records = records::all(db)?;
    let known = Known::load(db)?;
    let mut entries: Vec<Entry> = vec![];
    let mut summary = Summary::default();
    let decided: Vec<(&Record, &str)> = open_leads(&records)
        .filter(|r| r.state != "skipped")
        .filter_map(|r| r.target.as_deref().map(|t| (r, t)))
        .filter(|(r, t)| known.version(t).is_some_and(|v| Some(v) == r.target_version))
        .collect();
    let prior: HashMap<String, Vec<String>> =
        records.iter().map(|r| (r.id.clone(), r.fields.clone())).collect();
    let (_, conflicts) = assign(&decided, &known, &prior);
    let mut first_of: HashMap<&str, usize> = HashMap::new();
    let mut nothing_of: HashMap<&str, usize> = HashMap::new();
    for record in open_leads(&records) {
        let how = known.how.get(&record.id).copied();
        let reads = |field: &str| record.reads.iter().find(|r| r.field == field);
        let mut entry = Entry {
            id: record.id.clone(),
            kind: Kind::Nothing,
            how,
            paper_name: record.name(),
            paper: ["birth_date", "phone", "address", "zip"]
                .into_iter()
                .filter_map(|f| reads(f).and_then(|r| r.value.clone()).map(|v| (f, v)))
                .collect(),
            customer: None,
            version: None,
            fills: vec![],
            differences: vec![],
            candidates: vec![],
            conflicts: vec![],
            rows: vec![],
            spots: reads("name").map(|r| r.spots.clone()).unwrap_or_default(),
        };
        let target = record.target.as_deref();
        let now = target.and_then(|t| known.names.get(t));
        if let (Some(t), Some(now)) = (target, now) {
            entry.customer = Some(Near { id: t.to_owned(), name: text(now, "name").unwrap_or_default() });
            entry.version = now.get("version").and_then(Value::as_i64);
        }
        if record.state == "skipped" {
            entry.kind = Kind::Skipped;
            summary.skipped.by_you += 1;
            entries.push(entry);
            continue;
        }
        match (target, now) {
            (Some(t), None) => {
                entry.kind = Kind::Gone;
                entry.customer = Some(Near { id: t.to_owned(), name: gone_name(db, t)? });
                summary.changed += 1;
            }
            (Some(t), Some(now)) => {
                let found = look(record, now);
                entry.differences = found.diffs;
                entry.fills = found.fills;
                if let Some(zip) =
                    entry.fills.iter().find(|f| f.field == "zip" && f.ready()).and_then(|f| f.value.clone())
                    && let Some(county) = county(record, &zip, now)
                {
                    entry.fills.push(county);
                }
                let conflicted = conflicts.get(t).cloned().unwrap_or_default();
                if known.version(t) != record.target_version {
                    entry.kind = Kind::Changed;
                    summary.changed += 1;
                } else if let Some(at) = first_of.get(t) {
                    // Two rows for one customer are one entry, under the first row.
                    merge(&mut entries[*at], entry, record);
                    continue;
                } else if record.state == "approved" || !conflicted.is_empty() {
                    entry.kind = Kind::Ready;
                    // A value that two rows print differently is chosen there, not filled.
                    let fields: Vec<&str> = conflicted.iter().map(|c| c.field).collect();
                    let zip = fields.contains(&"zip");
                    entry.fills.retain(|f| !fields.contains(&f.field) && !(zip && f.field == "county_fips"));
                    entry.conflicts = conflicted;
                    first_of.insert(t, entries.len());
                } else if entry.fills.iter().any(|f| !f.ready()) {
                    entry.kind = Kind::Check;
                } else if let Some(at) = nothing_of.get(t) {
                    // A customer printed twice who has everything is one customer.
                    merge(&mut entries[*at], entry, record);
                    continue;
                } else {
                    entry.kind = Kind::Nothing;
                    summary.nothing += 1;
                    nothing_of.insert(t, entries.len());
                }
            }
            (None, _) => match known.class(record, &records) {
                Class::NoName => {
                    entry.kind = Kind::NoName;
                    summary.skipped.no_name += 1;
                }
                Class::NotInNura => {
                    entry.kind = Kind::NotInNura;
                    summary.skipped.not_in_nura += 1;
                }
                Class::Question(candidates) => {
                    entry.kind = Kind::Question;
                    entry.candidates = candidates;
                    summary.questions += 1;
                }
                // The review decides these first.
                Class::Match(_) => entry.kind = Kind::Nothing,
            },
        }
        entries.push(entry);
    }
    // Values to check: blanks that a marked paper value would fill.
    summary.checks = entries
        .iter()
        .filter(|e| matches!(e.kind, Kind::Ready | Kind::Check))
        .map(|e| e.fills.iter().filter(|f| !f.ready()).count())
        .sum();
    let mut by_field: Vec<(&'static str, usize)> = vec![];
    let approved = open_leads(&records).filter(|r| r.state == "approved");
    let mut targets: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for record in approved {
        let (Some(t), Some(now)) =
            (record.target.as_deref(), record.target.as_deref().and_then(|t| known.names.get(t)))
        else {
            continue;
        };
        targets
            .entry(t)
            .or_default()
            .extend(patch(record, now).keys().filter(|k| !k.ends_with("_name")).cloned());
    }
    for written in targets.values() {
        for field in written {
            let name: &'static str = FILLABLE
                .iter()
                .chain(&["county_fips", "name"])
                .find(|f| *f == field)
                .copied()
                .unwrap_or("notes");
            match by_field.iter_mut().find(|(f, _)| *f == name) {
                Some((_, n)) => *n += 1,
                None => by_field.push((name, 1)),
            }
        }
    }
    by_field.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    summary.customers = targets.len();
    summary.values = targets.values().map(BTreeSet::len).sum();
    summary.by_field = by_field;
    summary.skipped.unread_lines =
        db.query_row("SELECT count(*) FROM scan_line WHERE state = 'unread' AND decision IS NULL", [], |r| {
            r.get::<_, i64>(0)
        })? as usize;
    Ok(Plan { summary, entries })
}

/// The name of a customer in Trash, so the review can say who it was.
fn gone_name(db: &Connection, id: &str) -> Result<String> {
    Ok(crate::records::image(db, "customer", id).ok().and_then(|row| text(&row, "name")).unwrap_or_default())
}

/// Puts a second row for one customer into the entry of the first. Values that agree are listed once.
fn merge(into: &mut Entry, other: Entry, record: &Record) {
    into.rows.push(record.id.clone());
    let conflicted: Vec<&str> = into.conflicts.iter().map(|c| c.field).collect();
    let chosen_elsewhere =
        |field: &str| conflicted.contains(&field) || (field == "county_fips" && conflicted.contains(&"zip"));
    for fill in other.fills {
        if !chosen_elsewhere(fill.field) && !into.fills.iter().any(|f| f.field == fill.field) {
            into.fills.push(fill);
        }
    }
    for diff in other.differences {
        if !into.differences.iter().any(|d| d.field == diff.field && d.paper == diff.paper) {
            into.differences.push(diff);
        }
    }
    into.spots.extend(other.spots);
}

/// Why an approved fill can't be written as it is. A row that Nura matched by itself must still match only its
/// customer, so one who arrived since, by sync, makes it a question again.
fn problem(db: &Connection, record: &Record, records: &[Record], known: &Known) -> Result<Option<AppError>> {
    let no = |field, reason| Ok(Some(AppError::Invalid { field, reason }));
    let Some(target) = record.target.as_deref() else { return no("target", Reason::Required) };
    let now = match crate::records::live(db, "customer", target) {
        Ok(now) => now,
        Err(AppError::NotFound) => return no("target", Reason::NotAllowed),
        Err(other) => return Err(other),
    };
    if now["version"].as_i64() != record.target_version {
        return Ok(Some(AppError::Conflict));
    }
    if record.fields.is_empty() {
        return no("fields", Reason::Required);
    }
    if known.how.get(&record.id) == Some(&How::Auto)
        && known.class(record, records) != Class::Match(target.to_owned())
    {
        return no("target", Reason::NotAllowed);
    }
    let found = look(record, &now);
    for field in &record.fields {
        if !FILLABLE.contains(&field.as_str()) && field != "name" {
            return no("fields", Reason::NotAllowed);
        }
        let blank_now = blank(now.get(field.as_str()).unwrap_or(&Value::Null));
        let fine = if blank_now { found.ready(field).is_some() } else { found.diff(field).is_some() };
        if !fine {
            return no("fields", Reason::Required);
        }
    }
    let twice = records.iter().any(|r| {
        r.id != record.id
            && r.leads()
            && r.state == "approved"
            && r.target.as_deref() == Some(target)
            && r.fields.iter().any(|f| record.fields.contains(f))
    });
    if twice { no("target", Reason::NotAllowed) } else { Ok(None) }
}

/// What the user says about one printed person: the same as a customer (`approved`), not to fill (`skipped`), or
/// back to what Nura found (`open`). `used` are the differences and choices between rows to take from paper.
/// `seen` is the customer's version that the review showed. When the customer changed since, nothing is decided.
pub fn decide(
    db: &Connection,
    id: &str,
    target: Option<&str>,
    state: &str,
    used: &[String],
    seen: Option<i64>,
) -> Result<()> {
    only(db, Mode::Fill)?;
    let records = records::all(db)?;
    let line = records.iter().find(|r| r.id == id).ok_or(AppError::NotFound)?;
    let record = records.iter().find(|r| r.id == line.lead).ok_or(AppError::NotFound)?;
    if records.iter().any(|r| r.lead == record.id && r.finished()) {
        return Err(AppError::Conflict);
    }
    if used.iter().any(|f| !FILLABLE.contains(&f.as_str()) && f != "name") || used.len() > FILLABLE.len() + 1
    {
        return invalid("fields", Reason::NotAllowed);
    }
    match state {
        "skipped" => records::set_state(db, &records, &record.id, "skipped")?,
        "open" => write(db, &records, record, None, None, None, &[], "open")?,
        "approved" => {
            let Some(target) = target else { return invalid("target", Reason::Required) };
            let known = Known::load(db)?;
            let offered = record.target.as_deref() == Some(target)
                || matches!(known.class(record, &records), Class::Question(c) if c.iter().any(|c| c.id == target))
                || matches!(known.class(record, &records), Class::Match(c) if c == target);
            if !offered {
                return invalid("target", Reason::NotAllowed);
            }
            let Some(now) = known.names.get(target) else { return invalid("target", Reason::NotAllowed) };
            let Some(seen) = seen else { return invalid("version", Reason::Required) };
            if known.version(target) != Some(seen) {
                return Err(AppError::Conflict);
            }
            let found = look(record, now);
            // Values another row for this customer prints differently can be chosen too.
            let others: Vec<&Record> = open_leads(&records)
                .filter(|r| r.id != record.id && r.state != "skipped" && r.target.as_deref() == Some(target))
                .collect();
            let differs_elsewhere = |field: &str| {
                found.ready(field).is_some_and(|mine| {
                    others.iter().any(|o| {
                        look(o, now).ready(field).is_some_and(|f| {
                            !alike(
                                field,
                                f.value.as_deref().unwrap_or_default(),
                                mine.value.as_deref().unwrap_or_default(),
                            )
                        })
                    })
                })
            };
            if used.iter().any(|f| found.diff(f).is_none() && !differs_elsewhere(f)) {
                return invalid("fields", Reason::NotAllowed);
            }
            // A choice between two rows is this row's alone.
            for other in &others {
                let kept: Vec<String> = other.fields.iter().filter(|f| !used.contains(f)).cloned().collect();
                if kept != other.fields {
                    db.execute(
                        "UPDATE scan_record SET fields = ?2 WHERE id = ?1",
                        params![other.id, json(&kept)?],
                    )?;
                }
            }
            write(db, &records, record, Some(target), Some(seen), Some(How::Confirmed), used, "open")?;
        }
        _ => return invalid("state", Reason::NotAllowed),
    }
    refresh(db)
}

/// Approved rows that can't be written as they are go back to open. Returns how many people that was.
pub fn reopen(db: &Connection) -> Result<usize> {
    let records = records::all(db)?;
    let known = Known::load(db)?;
    let mut count = 0;
    for record in open_leads(&records).filter(|r| r.state == "approved") {
        if problem(db, record, &records, &known)?.is_some() {
            records::set_state(db, &records, &record.id, "open")?;
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row;

    fn names(people: &[Row]) -> Names {
        Names::new(people.to_vec())
    }

    fn customer(id: &str, name: &str, more: Row) -> Row {
        let (first, last) = customers::split(name);
        let mut row =
            row! { "id" => id, "name" => name, "first_name" => first, "last_name" => last, "version" => 1 };
        row.extend(more);
        row
    }

    fn class(paper: Row, people: &[Row]) -> Class {
        classify(&paper, None, &names(people), &HashMap::new())
    }

    #[test]
    fn names_fit_without_middle_names_case_or_order() {
        let fit = |paper: &str, whole: &str| {
            let (f, l) = customers::split(whole);
            name_fit(paper, f.as_deref(), l.as_deref(), whole)
        };
        assert_eq!(fit("ALVAREZ, RUTH", "Ruth Alvarez"), NameFit::Same);
        assert_eq!(fit("ALVAREZ, RUTH M", "Ruth Alvarez"), NameFit::Same);
        assert_eq!(fit("Ruth M. Alvarez", "Ruth Alvarez"), NameFit::Same);
        assert_eq!(fit("Harold Finch Jr", "Harold Finch"), NameFit::Near);
        assert_eq!(fit("Harold Finch", "Harold Finch Jr."), NameFit::Near);
        assert_eq!(fit("Harold Finch Jr", "Harold Finch Jr"), NameFit::Same);
        assert_eq!(fit("Ruthie Alvarez", "Ruth Alvarez"), NameFit::No);
        assert_eq!(fit("Ruth Alvarado", "Ruth Alvarez"), NameFit::No);
        assert_eq!(fit("JONES, MARY ANN", "Mary Beth Jones"), NameFit::Middle);
        assert_eq!(fit("JONES, MARY A", "Mary Ann Jones"), NameFit::Same);
        assert_eq!(fit("JONES, MARY B", "Mary Ann Jones"), NameFit::Middle);
        assert_eq!(fit("JONES, MARY", "Mary Beth Jones"), NameFit::Same);
        assert_eq!(fit("", "Ruth Alvarez"), NameFit::No);
    }

    #[test]
    fn streets_phones_and_zips_have_one_spelling() {
        assert_eq!(street_key("12 Elm St, Mason OH 45040").as_deref(), Some("12 elm st"));
        assert_eq!(street_key("12 Elm Street"), street_key("12 Elm St"));
        assert_eq!(street_key("12 Elm St Apt 4"), street_key("12 Elm St"));
        assert_eq!(street_key("12 Elm St #4"), street_key("12 Elm St"));
        assert_ne!(street_key("12 Elm St"), street_key("14 Elm St"));
        assert_eq!(street_key("77 Birch Road Apartment 4").as_deref(), Some("77 birch rd"));
        assert_eq!(street_key("5 Long Meadow Hollow Bend").as_deref(), Some("5 long meadow"));
        assert_eq!(street_key("PO Box 9"), None);
        // A list that keeps the unit in its first address column, and the street in the second.
        assert_eq!(street_key("APT 5, 248 BIRCH RD, MIAMISBURG, OH").as_deref(), Some("248 birch rd"));
        assert_eq!(street_key("#4, 12 Elm St"), street_key("12 Elm St"));
        assert_eq!(street_key("APT 5"), None);
        assert!(same("address", "248 Birch Rd APT 5", "APT 5, 248 BIRCH RD, MIAMISBURG, OH"));
        assert_eq!(phone_key("(555) 555-0142"), phone_key("1-555-555-0142 x12"));
        assert_eq!(phone_key("555.555.0142 ext 9").as_deref(), Some("5555550142"));
        assert_eq!(phone_key("12"), None);
        assert_eq!(zip_key("45040-1234").as_deref(), Some("45040"));
        assert_eq!(zip_key("4504"), None);
    }

    #[test]
    fn a_zip_comes_only_from_the_end_of_an_address_after_a_state() {
        assert_eq!(zip_in_address("12 Elm St, Mason OH 45040").as_deref(), Some("45040"));
        assert_eq!(zip_in_address("9 Oak Ave, Hamilton, OH 45011-1234").as_deref(), Some("45011-1234"));
        assert_eq!(zip_in_address("9 Oak Ave, Hamilton, OH, 45011").as_deref(), Some("45011"));
        for none in [
            "77 Birch Road Apartment 45040",
            "45040 Main St",
            "12 Elm St",
            "K1A 0B1",
            "Ottawa ON K1A 0B1",
            "OH 45040",
            "",
        ] {
            assert_eq!(zip_in_address(none), None, "{none}");
        }
    }

    #[test]
    fn a_county_comes_with_a_zip_that_names_only_one() {
        assert_eq!(county_for("45040"), Some("39165"));
        assert_eq!(county_for("45040-1234"), Some("39165"));
        let several = counties::candidates("45011");
        assert!(several.len() > 1 || county_for("45011").is_some());
        // A ZIP that crosses a county line names no county.
        let crossing = include_str!("../records/zips.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .flat_map(|l| l.split(' ').skip(1));
        let mut seen = HashMap::new();
        for zip in crossing {
            *seen.entry(zip).or_insert(0) += 1;
        }
        let zip = seen.iter().find(|(_, n)| **n > 1).map(|(z, _)| *z).unwrap();
        assert_eq!(county_for(zip), None, "{zip}");
        assert_eq!(county_for("00000"), None);
    }

    /// A County cell read between two rows of a photo, or with any other doubt, never picks a ZIP's county.
    #[test]
    fn a_doubted_county_cell_says_nothing() {
        let cell = |text: &str| Cell { text: text.into(), sure: 1.0, ..Cell::default() };
        assert_eq!(says(&cell("Butler")).as_deref(), Some("Butler"));
        assert_eq!(says(&cell("  ")), None);
        assert_eq!(says(&Cell { between: true, ..cell("Butler") }), None);
        assert_eq!(says(&Cell { crosses: true, ..cell("Butler") }), None);
        assert_eq!(says(&Cell { sure: 0.5, ..cell("Butler") }), None);
    }

    #[test]
    fn blank_and_same() {
        assert!(blank(&Value::Null) && blank(&"".into()) && blank(&"  ".into()));
        assert!(!blank(&"N/A".into()) && !blank(&"1".into()) && !blank(&Value::from(0)));
        assert!(same("name", "Ruth Alvarez", "ALVAREZ, RUTH"));
        assert!(!same("name", "Ruth Alvarez", "RUTH M ALVAREZ"));
        assert!(same("phone", "(555) 555-0142", "1 555 555 0142"));
        assert!(!same("phone", "555-555-0142 x1", "555-555-0142"));
        assert!(same("email", " R@E.co", "r@e.co"));
        assert!(same("address", "12 Elm St., Mason", "12 elm st mason"));
        assert!(same("address", "9 Oak Ave", "9 Oak Ave, Hamilton OH 45011"));
        assert!(same("address", "9 Oak Ave, Hamilton OH", "9 Oak Ave, Hamilton OH 45011"));
        assert!(!same("address", "9 Oak Ave, Mason OH", "9 Oak Ave, Hamilton OH 45011"));
        assert!(!same("address", "9 Oak Ave", "11 Oak Ave, Hamilton"));
        assert!(same("birth_date", "1958-04-12", "1958-04-12"));
        assert!(!same("join_date", "2020-01-01", "2020-01-02"));
        assert!(same("member_id", "h12-34 5", "H12345"));
        assert!(same("zip", "45040 ", "45040"));
        assert!(!same("zip", "45040", "45040-1234"));
        assert!(same("notes", "Hi ", "Hi"));
    }

    #[test]
    fn people_are_matched_questioned_or_left_out() {
        let ruth =
            customer("r", "Ruth Alvarez", row! { "birth_date" => "1958-04-12", "phone" => "555-000-1111" });
        let paper = |more: Row| {
            let mut row = row! { "name" => "RUTH ALVAREZ" };
            row.extend(more);
            row
        };
        assert_eq!(
            class(paper(row! { "birth_date" => "1958-04-12" }), std::slice::from_ref(&ruth)),
            Class::Match("r".into())
        );
        let Class::Question(only_name) = class(paper(Row::new()), std::slice::from_ref(&ruth)) else {
            panic!()
        };
        assert!(only_name[0].agree.is_empty());
        let Class::Question(born) = class(
            paper(row! { "birth_date" => "1958-04-13", "phone" => "(555) 000-1111" }),
            std::slice::from_ref(&ruth),
        ) else {
            panic!()
        };
        assert_eq!(
            (born[0].agree.clone(), born[0].differ.clone()),
            (vec![Detail::Phone], vec![Detail::BirthDate])
        );
        assert_eq!(
            class(
                row! { "name" => "Ruthie Alvarez", "birth_date" => "1958-04-12" },
                std::slice::from_ref(&ruth)
            ),
            Class::NotInNura
        );
        assert_eq!(class(row! { "phone" => "555-000-1111" }, std::slice::from_ref(&ruth)), Class::NoName);

        let one = customer("h1", "Harold Finch", row! { "phone" => "555-555-0107" });
        let two = customer("h2", "Harold Finch", row! { "phone" => "555-555-0199" });
        let harold = row! { "name" => "HAROLD FINCH", "phone" => "(555) 555-0107" };
        // Owner decision 3: a second Harold could still be the printed one, so it is asked even though only the
        // first one's phone agrees.
        let Class::Question(two_harolds) = class(harold.clone(), &[one.clone(), two.clone()]) else {
            panic!()
        };
        assert_eq!(two_harolds[0].id, "h1");
        // A different birth date says the second one is someone else.
        let older = customer("h2", "Harold Finch", row! { "birth_date" => "1930-01-01" });
        let born =
            row! { "name" => "HAROLD FINCH", "phone" => "(555) 555-0107", "birth_date" => "1951-01-30" };
        assert_eq!(class(born, &[one.clone(), older]), Class::Match("h1".into()));
        let same_phone = customer("h2", "Harold Finch", row! { "phone" => "555-555-0107" });
        let Class::Question(both) = class(harold.clone(), &[one.clone(), same_phone]) else { panic!() };
        assert_eq!(both.len(), 2);
        let Class::Question(near) = class(
            row! { "name" => "Harold Finch Jr", "phone" => "555-555-0107" },
            std::slice::from_ref(&one),
        ) else {
            panic!()
        };
        assert_eq!((near[0].fit, near[0].agree.clone()), (NameFit::Near, vec![Detail::Phone]));

        let mail = customer("r", "Ruth Alvarez", row! { "email" => "ruth@example.com" });
        let Class::Question(hinted) = class(paper(row! { "email" => "Ruth@Example.com" }), &[mail]) else {
            panic!()
        };
        assert_eq!(hinted[0].hints, [Match::Email]);

        let street = customer("r", "Ruth Alvarez", row! { "address" => "12 Elm Street" });
        assert_eq!(
            class(paper(row! { "address" => "12 Elm St, Mason OH 45040" }), std::slice::from_ref(&street)),
            Class::Match("r".into())
        );
        let zip = customer("r", "Ruth Alvarez", row! { "zip" => "45040" });
        assert_eq!(
            class(paper(row! { "address" => "1 Other Rd, Mason OH 45040" }), &[zip]),
            Class::Match("r".into())
        );
        let tagged: HashMap<String, Vec<u8>> = [("r".to_owned(), vec![7u8; 32])].into();
        let only_ruth = names(&[customer("r", "Ruth Alvarez", Row::new())]);
        assert_eq!(
            classify(&paper(Row::new()), Some(&[7u8; 32]), &only_ruth, &tagged),
            Class::Match("r".into())
        );
        assert!(matches!(
            classify(&paper(Row::new()), Some(&[8u8; 32]), &only_ruth, &tagged),
            Class::Question(_)
        ));
    }

    /// Owner decisions 1 and 3 of the second round: a member ID is the second detail, an email is not, and a
    /// member ID or Medicare ID that only one of two namesakes has settles which one is printed.
    #[test]
    fn a_member_id_is_the_second_detail_and_tells_namesakes_apart() {
        assert_eq!(member_key(" xh-100 000 01 ").as_deref(), Some("XH10000001"));
        assert_eq!(member_key("X-12"), None);
        let ruth = customer("r", "Ruth Alvarez", row! { "member_id" => "XH10000001" });
        let paper = |id: &str| row! { "name" => "ALVAREZ, RUTH", "member_id" => id };
        assert_eq!(class(paper("xh-1000-0001"), std::slice::from_ref(&ruth)), Class::Match("r".into()));
        let Class::Question(other) = class(paper("XH10000002"), std::slice::from_ref(&ruth)) else {
            panic!()
        };
        assert_eq!((other[0].agree.clone(), other[0].differ.clone()), (vec![], vec![Detail::MemberId]));
        // An email alone is still only a hint.
        let mail = customer("r", "Ruth Alvarez", row! { "email" => "ruth@example.com" });
        assert!(matches!(
            class(row! { "name" => "Ruth Alvarez", "email" => "ruth@example.com" }, &[mail]),
            Class::Question(_)
        ));

        // A policy number kept before customers had a member ID counts too.
        let mut kept = names(&[customer("r", "Ruth Alvarez", Row::new())]);
        kept.add_id("r", "XH1000-0003");
        assert_eq!(classify(&paper("XH10000003"), None, &kept, &HashMap::new()), Class::Match("r".into()));

        // Two Harolds: a matching phone doesn't settle it, a member ID only one of them has does.
        let one =
            customer("h1", "Harold Finch", row! { "phone" => "555-555-0107", "member_id" => "XH20000001" });
        let two = customer("h2", "Harold Finch", row! { "phone" => "555-555-0107" });
        let harold = |more: Row| {
            let mut row = row! { "name" => "FINCH, HAROLD", "phone" => "(555) 555-0107" };
            row.extend(more);
            row
        };
        assert!(matches!(class(harold(Row::new()), &[one.clone(), two.clone()]), Class::Question(_)));
        assert_eq!(
            class(harold(row! { "member_id" => "XH20000001" }), &[one.clone(), two.clone()]),
            Class::Match("h1".into())
        );
        // The same with a Medicare ID.
        let tagged: HashMap<String, Vec<u8>> = [("h2".to_owned(), vec![9u8; 32])].into();
        assert_eq!(
            classify(&harold(Row::new()), Some(&[9u8; 32]), &names(&[one.clone(), two.clone()]), &tagged),
            Class::Match("h2".into())
        );
        // When both have it, it settles nothing.
        let both = customer("h2", "Harold Finch", row! { "member_id" => "XH2000-0001" });
        assert!(matches!(
            class(harold(row! { "member_id" => "XH20000001" }), &[one.clone(), both]),
            Class::Question(_)
        ));
        // A member ID that two customers share never fills by itself, even when the other has another name.
        let flora =
            customer("f", "Flora Moss", row! { "member_id" => "XH30000001", "phone" => "555-555-0110" });
        let mixup = customer("m", "Milo Reyes", row! { "member_id" => "XH30000001" });
        let printed =
            row! { "name" => "MOSS, FLORA", "member_id" => "XH30000001", "phone" => "555-555-0110" };
        assert!(matches!(class(printed.clone(), &[flora.clone(), mixup]), Class::Question(_)));
        assert_eq!(class(printed, std::slice::from_ref(&flora)), Class::Match("f".into()));
        // A member ID that belongs to another customer, by another name, is asked about too, so it is never
        // filled into the wrong person.
        let milo = customer("m", "Milo Reyes", row! { "member_id" => "XH40000001" });
        let other = row! { "name" => "MOSS, FLORA", "member_id" => "XH40000001", "phone" => "555-555-0110" };
        assert!(matches!(class(other, &[flora, milo]), Class::Question(_)));
    }

    /// Verification: rows that try to fill the wrong person by member ID. Every person and ID is invented.
    #[test]
    fn a_member_id_never_fills_the_wrong_person() {
        let paper = |more: Row| {
            let mut row = row! { "name" => "FINCH, HAROLD" };
            row.extend(more);
            row
        };
        // The member ID is one Harold's, the birth date says it isn't him, and the other Harold has the phone.
        // Neither is sure, so it is asked, and the ID is never filled onto the other Harold.
        let owner = customer(
            "h1",
            "Harold Finch",
            row! { "member_id" => "XH50000001", "birth_date" => "1950-01-01" },
        );
        let phone = customer("h2", "Harold Finch", row! { "phone" => "555-555-0107" });
        let printed = paper(row! {
            "member_id" => "XH50000001", "birth_date" => "1980-02-02", "phone" => "555-555-0107"
        });
        assert!(matches!(class(printed.clone(), &[owner.clone(), phone.clone()]), Class::Question(_)));
        // The same when the Medicare ID of the first Harold agrees.
        let tagged: HashMap<String, Vec<u8>> = [("h1".to_owned(), vec![7u8; 32])].into();
        let by_tag = paper(row! { "birth_date" => "1980-02-02", "phone" => "555-555-0107" });
        let both =
            names(&[customer("h1", "Harold Finch", row! { "birth_date" => "1950-01-01" }), phone.clone()]);
        assert!(matches!(classify(&by_tag, Some(&[7u8; 32]), &both, &tagged), Class::Question(_)));
        // One Harold alone: the member ID agrees and the birth date differs.
        assert!(matches!(class(printed, std::slice::from_ref(&owner)), Class::Question(_)));

        // Father and son, one name. The son's member ID is on paper, the father has none: the son, for sure.
        let father =
            customer("f", "Harold Finch", row! { "phone" => "555-555-0107", "address" => "9 Oak Ave" });
        let son =
            customer("s", "Harold Finch", row! { "phone" => "555-555-0107", "member_id" => "XH50000002" });
        let sons =
            paper(row! { "member_id" => "XH50000002", "phone" => "555-555-0107", "address" => "9 Oak Ave" });
        assert_eq!(class(sons.clone(), &[father.clone(), son.clone()]), Class::Match("s".into()));
        // The son with a Jr in Nura is only near the printed name, so it is asked.
        let junior = customer("s", "Harold Finch Jr", row! { "member_id" => "XH50000002" });
        assert!(matches!(class(sons, &[father.clone(), junior]), Class::Question(_)));
        // The father's row prints no ID and fits both: asked.
        let fathers = paper(row! { "phone" => "555-555-0107" });
        assert!(matches!(class(fathers, &[father, son]), Class::Question(_)));

        // Spaces, dashes and dots don't make two IDs, and a different ID is listed, not filled.
        let ruth = customer("r", "Ruth Alvarez", row! { "member_id" => "xh 5000-0003" });
        for printed in ["XH50000003", "XH-5000-0003", "xh 500 000 03", "XH.5000.0003"] {
            assert_eq!(
                class(row! { "name" => "Ruth Alvarez", "member_id" => printed }, std::slice::from_ref(&ruth)),
                Class::Match("r".into()),
                "{printed}"
            );
            assert!(same("member_id", "xh 5000-0003", printed), "{printed}");
        }
        assert!(!same("member_id", "XH50000003", "XH50000004"));
    }

    #[test]
    fn a_tag_belongs_to_the_person_whose_cells_hold_it() {
        let spot = |page: &str, y: f64| Spot { page: page.into(), x: 0.5, y, w: 0.2, h: 0.02 };
        let tag = |y: f64, t: &str| Tag { x: 0.55, y, w: 0.1, h: 0.01, tag: t.into() };
        let pages: HashMap<String, Vec<Tag>> =
            [("a".to_owned(), vec![tag(0.105, "0a0b"), tag(0.205, "0c0d")])].into();
        assert_eq!(tags_of(&[spot("a", 0.1)], &pages), Some(vec![10, 11]));
        assert_eq!(tags_of(&[spot("b", 0.1)], &pages), None);
        assert_eq!(
            tags_of(&[spot("a", 0.1), spot("a", 0.2)], &pages),
            None,
            "two IDs in one person say nothing"
        );
    }

    #[test]
    #[ignore = "timing; run with --ignored --release"]
    fn ten_thousand_people_are_classified_in_under_a_second() {
        let people: Vec<Row> = (0..10_000)
            .map(|i| {
                customer(
                    &format!("c{i}"),
                    &format!("Person{i} Family{}", i % 700),
                    row! { "phone" => format!("555-{:07}", i) },
                )
            })
            .collect();
        let started = std::time::Instant::now();
        let index = names(&people);
        for i in 0..10_000 {
            let paper =
                row! { "name" => format!("FAMILY{}, PERSON{i}", i % 700), "phone" => format!("555{:07}", i) };
            assert!(matches!(classify(&paper, None, &index, &HashMap::new()), Class::Match(_)));
        }
        assert!(started.elapsed().as_secs_f64() < 1.0, "{:?}", started.elapsed());
    }
}
