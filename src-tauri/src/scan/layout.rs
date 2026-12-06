//! Finds records in the words of a page. Pure functions: no camera, no database, no page pictures.
//!
//! Nothing here corrects text. A line that makes no record is kept in `left_out` with its reason, so the
//! user can see that nothing was lost.

use serde::{Deserialize, Serialize};

use super::{grid, ink, secret, sheet};

/// One word as it was read. Both directions are measured in page widths, from the top left.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub t: String,
    pub c: f64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Its text was removed because it looks like a protected number.
    #[serde(default)]
    pub hidden: bool,
    /// What other looks at the same place read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alts: Vec<String>,
    /// Other looks agree about the letters around it, and not about where words end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
    /// Another look had no space before it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loose: bool,
    /// Only one look saw it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// The printed line that it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// Its number on the page.
    #[serde(skip)]
    pub i: usize,
}

impl Word {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn middle(&self) -> f64 {
        self.y + self.h / 2.0
    }
}

#[derive(Clone, Debug)]
pub struct Line {
    pub words: Vec<Word>,
    pub y: f64,
    pub h: f64,
}

/// Words next to each other with no wide gap.
type Segment = Vec<Word>;

/// Columns and rows that the user marked, for a page the app could not understand.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manual {
    /// Where one column ends and the next starts, in page widths.
    pub dividers: Vec<f64>,
    /// Numbers of the lines that start a record.
    pub starts: Vec<usize>,
    /// The line that names the columns.
    pub heading: Option<usize>,
}

#[derive(Default)]
pub struct Page {
    pub id: String,
    pub words: Vec<Word>,
    pub manual: Option<Manual>,
    /// The printed lines, when they were looked for.
    pub lines: Vec<ink::Line>,
    /// The user said that the columns the app found here are right.
    pub fits: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Spot {
    pub page: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    /// The lowest confidence of its words.
    pub sure: f64,
    pub spots: Vec<Spot>,
    #[serde(default)]
    pub hidden: bool,
    /// A word lies across a column line, so it may belong to the next cell.
    #[serde(default)]
    pub crosses: bool,
    /// What other looks at the same place read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alts: Vec<String>,
    /// Only one look saw a part of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// Its end is missing on paper.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// There is print here that was not read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// It stands between two rows of a photo that leans, so it may belong to the row above or below.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub between: bool,
}

/// Why a whole record needs a look.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Doubt {
    /// It has a first cell and nothing else.
    Alone,
    /// Its first cell was on two lines.
    WrappedStart,
    /// Nothing clear says where it begins.
    Start,
    /// The same label is in it twice.
    Twice,
    /// The first line of a page was added to it.
    OverPage,
    /// A line below was added to it that may be a row of its own.
    Below,
    /// Its columns are so close that a value may be in the wrong one.
    Packed,
    /// The columns of its page are not sure.
    Fit,
    /// The reader saw nothing on this line, so it has to be typed.
    Unread,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub group: usize,
    pub cells: Vec<Cell>,
    pub doubts: Vec<Doubt>,
    /// A name that stays the same when its text doesn't say which record it is.
    pub key: Option<String>,
}

/// Columns that were found on a page, for showing them over its picture.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Columns {
    pub page: String,
    /// Where each column starts at the top and at the bottom of the page.
    pub edges: Vec<(f64, f64)>,
    /// The names are printed on this page.
    pub named: bool,
    /// They fit well.
    pub sure: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A print of a wide spreadsheet, where each line is a policy.
    Sheet,
    Table,
    Form,
    Manual,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub kind: Kind,
    pub headings: Vec<String>,
    pub secret: Vec<bool>,
}

impl Group {
    /// Names the layout, so its matching is found again.
    pub fn signature(&self) -> String {
        let kind = match self.kind {
            // A name that was cut off reads a little differently each time.
            Kind::Sheet => {
                let names: Vec<String> = self
                    .headings
                    .iter()
                    .map(|h| sheet::role(h).map_or_else(|| plain(h), |r| r.name().to_owned()))
                    .collect();
                return format!("sheet:{}", names.join("|"));
            }
            Kind::Table => "table",
            Kind::Form => "form",
            Kind::Manual => "manual",
        };
        let mut names: Vec<String> = self.headings.iter().map(|h| plain(h)).collect();
        if self.kind == Kind::Form {
            names.sort();
        }
        format!("{kind}:{}", names.join("|"))
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Title,
    Heading,
    Footer,
    Total,
    NoRecord,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LeftOut {
    pub page: String,
    pub text: String,
    pub why: Why,
}

#[derive(Default, Debug)]
pub struct Structure {
    pub groups: Vec<Group>,
    pub records: Vec<Found>,
    pub left_out: Vec<LeftOut>,
    /// Pages where the app can't tell where records begin.
    pub unclear: Vec<String>,
    /// Words to hide because of their column: the page and the number of the word.
    pub secret: Vec<(String, usize)>,
    pub columns: Vec<Columns>,
}

pub fn plain(text: &str) -> String {
    latin_only(text).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

const NAMES: &[&str] = &[
    "name",
    "fullname",
    "customer",
    "customername",
    "client",
    "clientname",
    "member",
    "membername",
    "insured",
    "insuredname",
    "policyholder",
    "beneficiary",
    "lastname",
    "last",
    "surname",
    "lname",
    "firstname",
    "first",
    "fname",
];
const OTHERS: &[&str] = &[
    "email",
    "emailaddress",
    "mail",
    "phone",
    "phonenumber",
    "phoneno",
    "mobile",
    "cell",
    "cellphone",
    "homephone",
    "telephone",
    "tel",
    "primaryphone",
    "address",
    "streetaddress",
    "street",
    "mailingaddress",
    "homeaddress",
    "addr",
    "address1",
    "city",
    "town",
    "state",
    "st",
    "zip",
    "zipcode",
    "postalcode",
    "postcode",
    "county",
    "birthdate",
    "dateofbirth",
    "dob",
    "birthday",
    "born",
    "joindate",
    "joined",
    "customersince",
    "status",
    "policystatus",
    "customerstatus",
    "currentcoverage",
    "coverage",
    "currentplan",
    "notes",
    "note",
    "comments",
    "plan",
    "planname",
    "carrier",
    "company",
    "policy",
    "policyno",
    "policynumber",
    "premium",
    "effective",
    "effectivedate",
    "effdate",
    "id",
    "memberid",
    "clientid",
    "customerid",
    "agent",
    "gender",
    "sex",
    "age",
    "middlename",
    "mi",
    "enddate",
    "termdate",
    "writtendate",
    "product",
    "type",
    "plantype",
];
const SECRETS: &[&str] = &[
    "ssn",
    "ss",
    "socialsecurity",
    "socialsecurityno",
    "socialsecuritynumber",
    "socialsec",
    "socsec",
    "social",
    "ssno",
    "medicareid",
    "medicare",
    "medicareno",
    "medicarenumber",
    "medicareidnumber",
    "mbi",
    "mbino",
    "mbinumber",
    "hicn",
    "hic",
    "medicarebeneficiaryid",
    "medicareclaimnumber",
    "taxid",
    "tin",
    "itin",
];

pub fn is_name(label: &str) -> bool {
    NAMES.contains(&plain(label).as_str())
}

pub fn is_secret(label: &str) -> bool {
    SECRETS.contains(&plain(label).as_str())
}

/// A column name: one a printed table knows, or a field's name after a lead, as `fields::named` reads it.
pub(super) fn known(label: &str) -> bool {
    let plain = plain(label);
    [NAMES, OTHERS, SECRETS].iter().any(|all| all.contains(&plain.as_str()))
        || super::fields::named(label).is_some()
}

pub fn median(mut all: Vec<f64>) -> f64 {
    if all.is_empty() {
        return 0.0;
    }
    all.sort_by(f64::total_cmp);
    all[all.len() / 2]
}

/// Groups words into lines from the top down.
pub fn lines(words: &[Word]) -> Vec<Line> {
    let mut words: Vec<Word> =
        words.iter().enumerate().map(|(i, w)| Word { i, ..w.clone() }).filter(|w| w.h > 0.0).collect();
    words.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    let typical = median(words.iter().map(|w| w.h).collect());
    let mut out: Vec<Line> = vec![];
    for word in words {
        let middle = word.middle();
        // The middle of the line so far, so a line that leans a little stays one line.
        match out.last_mut().filter(|l| (middle - l.y).abs() < 0.5 * typical.min(1.6 * word.h)) {
            Some(line) => {
                line.words.push(word);
                line.y = line.words.iter().map(Word::middle).sum::<f64>() / line.words.len() as f64;
            }
            None => out.push(Line { y: middle, h: typical, words: vec![word] }),
        }
    }
    for line in &mut out {
        line.words.sort_by(|a, b| a.x.total_cmp(&b.x));
        line.h = median(line.words.iter().map(|w| w.h).collect());
    }
    out
}

fn segments(line: &Line) -> Vec<Segment> {
    let mut out: Vec<Segment> = vec![];
    for word in &line.words {
        match out.last_mut() {
            Some(last) if word.x - last.last().map_or(0.0, Word::right) < 0.95 * line.h => {
                last.push(word.clone())
            }
            _ => out.push(vec![word.clone()]),
        }
    }
    out
}

fn text(words: &[Word]) -> String {
    words.iter().map(|w| w.t.as_str()).collect::<Vec<_>>().join(" ")
}

pub fn line_text(line: &Line) -> String {
    text(&line.words)
}

fn left_edge(words: &[Word]) -> f64 {
    words.first().map_or(0.0, |w| w.x)
}

fn right_edge(words: &[Word]) -> f64 {
    words.last().map_or(0.0, Word::right)
}

/// Names of columns: at least two known ones, no digits but in a known name such as "Address 2", and nothing with
/// a colon.
fn heading(line: &Line) -> Option<Vec<Segment>> {
    let parts: Vec<Segment> = segments(line).into_iter().flat_map(apart).collect();
    let names: Vec<String> = parts.iter().map(|p| text(p)).collect();
    let digits = |n: &str| n.chars().any(|c| c.is_ascii_digit()) && super::fields::named(n).is_none();
    if parts.len() < 2 || names.iter().any(|n| n.contains(':') || digits(n)) {
        return None;
    }
    let found = names.iter().filter(|n| known(n)).count();
    (found >= 2 && found * 2 >= names.len()).then_some(parts)
}

/// Column names printed close together can be read as one, such as "Resident Address 2 Resident Address 3". A
/// part that only known names make up, of up to four words each, is those names. Anything else stays whole.
fn apart(part: Segment) -> Vec<Segment> {
    if part.len() < 2 || known(&text(&part)) {
        return vec![part];
    }
    // Two looks at one number can leave it twice, as in "Address 2 2".
    let mut part = part;
    part.dedup_by(|b, a| a.t == b.t && a.t.chars().all(|c| c.is_ascii_digit()));
    // The fewest known names that make up the words from each place to the end.
    let n = part.len();
    let mut best: Vec<Option<Vec<usize>>> = vec![None; n + 1];
    best[n] = Some(vec![]);
    for from in (0..n).rev() {
        for to in (from + 1..=n.min(from + 4)).rev() {
            if let Some(rest) = best[to].clone().filter(|_| known(&text(&part[from..to]))) {
                let mut ends = vec![to];
                ends.extend(rest);
                if best[from].as_ref().is_none_or(|b| ends.len() < b.len()) {
                    best[from] = Some(ends);
                }
            }
        }
    }
    match best[0].take() {
        Some(ends) if ends.len() > 1 => {
            let mut from = 0;
            ends.into_iter()
                .map(|to| {
                    let piece = part[from..to].to_vec();
                    from = to;
                    piece
                })
                .collect()
        }
        _ => vec![part],
    }
}

/// The same names as before, allowing for a few that were read differently.
fn same_heading(names: &[String], parts: &[Segment]) -> bool {
    let same = names.iter().zip(parts).filter(|(n, p)| plain(n) == plain(&text(p))).count();
    // A name that stands for another column means that the columns moved, not that it was misread.
    let moved = names.iter().zip(parts).any(|(n, p)| {
        let now = plain(&text(p));
        now != plain(n) && (names.iter().any(|other| plain(other) == now) || known(n) && known(&now))
    });
    names.len() == parts.len() && same * 10 >= names.len() * 6 && !moved
}

pub fn date_like(text: &str) -> bool {
    let parts: Vec<&str> = text.split(['/', '-']).collect();
    parts.len() == 3
        && parts.iter().all(|p| (1..=4).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()))
}

fn time_like(text: &str) -> bool {
    text.split_once(':').is_some_and(|(a, b)| {
        a.parse::<u32>().is_ok() && !b.is_empty() && b.chars().all(|c| c.is_ascii_digit() || c == ':')
    })
}

pub fn phone_like(text: &str) -> bool {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    (10..=11).contains(&digits) && text.chars().all(|c| c.is_ascii_digit() || "()-. +".contains(c))
}

/// A page number, a date, a total or a print note. `None` for anything that may be a record.
pub fn furniture(line: &Line) -> Option<Why> {
    let text = line_text(line).to_lowercase();
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Some(Why::Footer);
    }
    let number = |w: &str| {
        let w = w.trim_matches([',', '.', '-', '(', ')', '#', '/']);
        !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == ',')
    };
    let day = |w: &str| date_like(w) || time_like(w) || matches!(w, "am" | "pm");
    // A row of people has a phone or a name with a comma, or is long.
    if words.iter().any(|w| phone_like(w)) || words.len() > 12 {
        return None;
    }
    let starts = |all: &[&str]| all.iter().any(|s| text.starts_with(s));
    if (words[0] == "page" && words.len() <= 5 && words.get(1).is_some_and(|w| number(w)))
        || (words.len() == 3 && matches!(words[1], "of" | "/") && number(words[0]) && number(words[2]))
        || words.iter().all(|w| day(w))
        || (words.len() == 1 && number(words[0]) && words[0].len() <= 3)
        || starts(&[
            "printed on",
            "printed:",
            "printed by",
            "run date",
            "report date",
            "report run",
            "as of ",
            "generated on",
            "confidential",
        ])
        || text.contains("page ")
            && words.windows(4).any(|w| w[0] == "page" && number(w[1]) && w[2] == "of" && number(w[3]))
    {
        return Some(Why::Footer);
    }
    // People can be called Count, Grand or Total, so the rest of the line has to fit too.
    let amount = |w: &str| number(w.trim_matches(['$', ':', '.'])) || w.starts_with('$');
    let counted = |w: &str| {
        matches!(
            w.trim_end_matches(':'),
            "total"
                | "totals"
                | "customers"
                | "records"
                | "clients"
                | "members"
                | "policies"
                | "premium"
                | "premiums"
                | "pages"
                | "rows"
                | "count"
                | "of"
        )
    };
    let total = matches!(
        words[0].trim_end_matches(':'),
        "total" | "totals" | "subtotal" | "grand" | "count" | "records"
    ) && (words[0].ends_with(':')
        || words.len() > 1 && words[1..].iter().all(|w| amount(w))
        || words.get(1).is_some_and(|w| w.ends_with(':') || counted(w)));
    total.then_some(Why::Total)
}

struct Table {
    group: usize,
    /// The left and right edge of each column name.
    names: Vec<(f64, f64)>,
    anchor: usize,
    /// Number of the last record, for a cell that goes on.
    last: Option<usize>,
}

/// Where each column ends: the widest gap that the fewest words touch, between two names.
fn dividers(names: &[(f64, f64)], body: &[&Line]) -> Vec<f64> {
    const STEPS: usize = 120;
    names
        .windows(2)
        .map(|pair| {
            let (from, to) = ((pair[0].0 + pair[0].1) / 2.0, (pair[1].0 + pair[1].1) / 2.0);
            let at = |i: usize| from + (to - from) * i as f64 / STEPS as f64;
            // A column name is worth several rows, so a few long values don't move the line into it.
            let weight = 1.0 + body.len() as f64 / 2.0;
            let mut cover = [0.0; STEPS + 1];
            for (i, cover) in cover.iter_mut().enumerate() {
                let x = at(i);
                *cover = pair.iter().filter(|n| n.0 <= x && x <= n.1).count() as f64 * weight
                    + body
                        .iter()
                        .flat_map(|l| segments(l))
                        .filter(|s| left_edge(s) <= x && x <= right_edge(s))
                        .count() as f64;
            }
            let least = cover.iter().copied().fold(f64::INFINITY, f64::min);
            let (mut best, mut run) = ((0usize, 0usize), 0usize);
            for (i, c) in cover.iter().enumerate() {
                run = if *c <= least { run + 1 } else { 0 };
                if run > best.1 {
                    best = (i + 1 - run, run);
                }
            }
            // Nearer to the right column, because text starts at the left of its column.
            at(best.0) + (to - from) * (best.1 as f64 * 0.7) / STEPS as f64
        })
        .collect()
}

/// Keeps what the whole cell would say with another reading of this word.
fn variants(cell: &mut Cell, word: &Word) {
    let join = |a: &str, b: &str| if a.is_empty() { b.to_owned() } else { format!("{a} {b}") };
    let mut next: Vec<String> = cell.alts.iter().map(|a| join(a, &word.t)).collect();
    next.extend(word.alts.iter().map(|a| join(&cell.text, a)));
    // A space in a number says nothing.
    let letters = cell.text.ends_with(char::is_alphabetic) && word.t.starts_with(char::is_alphabetic);
    if word.loose && letters {
        next.push(format!("{}{}", cell.text, word.t));
    }
    next.truncate(6);
    cell.alts = next;
}

pub fn add_word(cell: &mut Cell, page: &str, word: &Word) {
    if cell.spots.is_empty() {
        cell.sure = 1.0;
    }
    variants(cell, word);
    if !cell.text.is_empty() {
        cell.text.push(' ');
    }
    cell.sure = cell.sure.min(word.c);
    // A Greek or Cyrillic letter among Latin ones, such as an H read as the Cyrillic one, is a misreading. It
    // would look the same and be another text, so it becomes the Latin letter it looks like, and is marked.
    let folded = latin_only(&word.t);
    if folded != word.t {
        cell.sure = cell.sure.min(0.5);
    }
    cell.text.push_str(&folded);
    // Another look that differs only in such a letter says nothing more.
    let text = cell.text.clone();
    cell.alts = std::mem::take(&mut cell.alts)
        .into_iter()
        .map(|a| latin_only(&a))
        .filter(|a| *a != text)
        .fold(vec![], |mut all, a| {
            if !all.contains(&a) {
                all.push(a);
            }
            all
        });
    cell.once |= word.once;
    cell.hidden |= word.hidden;
    // Words of one line make one box.
    match cell.spots.last_mut().filter(|s| s.page == page && (s.y - word.y).abs() < 0.6 * word.h) {
        Some(spot) => {
            let right = (spot.x + spot.w).max(word.right());
            let bottom = (spot.y + spot.h).max(word.y + word.h);
            spot.x = spot.x.min(word.x);
            spot.y = spot.y.min(word.y);
            spot.w = right - spot.x;
            spot.h = bottom - spot.y;
        }
        None => cell.spots.push(Spot { page: page.to_owned(), x: word.x, y: word.y, w: word.w, h: word.h }),
    }
}

/// Text with Latin letters, where the Greek or Cyrillic letters among them become the Latin ones they look like.
/// So does text whose every letter looks like a Latin one, as "ОН" read for "OH". Other Greek or Cyrillic text
/// stays as it is.
fn latin_only(text: &str) -> String {
    let foreign = |c: &char| ('\u{0370}'..='\u{052F}').contains(c);
    if !text.chars().any(|c| foreign(&c)) {
        return text.to_owned();
    }
    let latin = text.chars().any(|c| c.is_ascii_alphabetic());
    let alike = text.chars().filter(foreign).all(|c| lookalike(c) != c);
    if latin || alike { text.chars().map(lookalike).collect() } else { text.to_owned() }
}

/// The Latin letter that a Greek or Cyrillic one looks like.
fn lookalike(c: char) -> char {
    const PAIRS: [(char, char); 22] = [
        ('А', 'A'),
        ('В', 'B'),
        ('Е', 'E'),
        ('К', 'K'),
        ('М', 'M'),
        ('Н', 'H'),
        ('О', 'O'),
        ('Р', 'P'),
        ('С', 'C'),
        ('Т', 'T'),
        ('Х', 'X'),
        ('І', 'I'),
        ('а', 'a'),
        ('е', 'e'),
        ('о', 'o'),
        ('р', 'p'),
        ('с', 'c'),
        ('х', 'x'),
        ('у', 'y'),
        ('Α', 'A'),
        ('Ο', 'O'),
        ('Ι', 'I'),
    ];
    PAIRS.iter().find(|p| p.0 == c).map_or(c, |p| p.1)
}

/// True for a line of one piece that holds what a person has, such as a date, a phone or an email.
fn person_like(line: &Line) -> bool {
    line.words.iter().any(|w| {
        date_like(&w.t)
            || phone_like(&w.t)
            || w.t.contains('@')
            || w.t.chars().filter(char::is_ascii_digit).count() >= 5
    })
}

/// Puts the words of one line into its columns.
fn cells(line: &Line, dividers: &[f64], page: &str) -> Vec<Cell> {
    let mut out = vec![Cell::default(); dividers.len() + 1];
    let mut before: Option<(usize, f64)> = None;
    for word in &line.words {
        let column = dividers.iter().filter(|d| **d < word.x + word.w / 2.0).count();
        // Only a space between words of two columns: one value may run into the next column.
        if let Some((other, _)) = before.filter(|b| b.0 != column && word.x - b.1 < 0.6 * line.h) {
            out[other].crosses = true;
            out[column].crosses = true;
        }
        before = Some((column, word.right()));
        add_word(&mut out[column], page, word);
        if dividers.iter().any(|d| d - word.x > 0.2 * word.w && word.right() - d > 0.2 * word.w) {
            out[column].crosses = true;
        }
    }
    out
}

fn append(to: &mut [Cell], from: Vec<Cell>) {
    for (a, b) in to.iter_mut().zip(from) {
        if b.spots.is_empty() {
            continue;
        }
        if a.spots.is_empty() {
            *a = b;
            continue;
        }
        a.text = format!("{} {}", a.text, b.text);
        a.sure = a.sure.min(b.sure);
        a.hidden |= b.hidden;
        a.crosses |= b.crosses;
        a.once |= b.once;
        a.unread |= b.unread;
        a.cut |= b.cut;
        a.between |= b.between;
        // Two parts with other readings have too many whole ones to offer.
        a.alts = [&a.alts[..], &b.alts[..]].concat();
        a.spots.extend(b.spots);
    }
}

pub fn filled(cells: &[Cell]) -> usize {
    cells.iter().filter(|c| !c.spots.is_empty()).count()
}

/// The answers while going through the pages.
struct Finder {
    out: Structure,
    table: Option<Table>,
    form: Option<Form>,
    /// The column names of the last photo of a spreadsheet on a screen.
    grid: Option<(usize, grid::Memory)>,
}

impl Finder {
    fn leave(&mut self, page: &str, line: &Line, why: Why) {
        self.out.left_out.push(LeftOut { page: page.to_owned(), text: line_text(line), why });
    }

    fn group(&mut self, kind: Kind, headings: Vec<String>) -> usize {
        let secret = headings.iter().map(|h| is_secret(h)).collect();
        let group = Group { kind, headings, secret };
        match self.out.groups.iter().position(|g| g.signature() == group.signature()) {
            Some(at) => at,
            None => {
                self.out.groups.push(group);
                self.out.groups.len() - 1
            }
        }
    }

    /// Rows of a table below its heading, or on a later page.
    fn rows(&mut self, page: &str, body: &[&Line]) {
        let Some(mut table) = self.table.take() else { return };
        let mut kept: Vec<&Line> = vec![];
        for (i, line) in body.iter().enumerate() {
            // A number right below a row, away from the first column, can be the end of an address.
            let wrapped = line.words.len() == 1
                && line.words[0].t.chars().all(|c| c.is_ascii_digit())
                && i > 0
                && line.y - body[i - 1].y < 1.6 * line.h
                && table.names.get(table.anchor).is_some_and(|n| line.words[0].x > n.1);
            match furniture(line) {
                Some(why) if !wrapped => self.leave(page, line, why),
                _ => kept.push(line),
            }
        }
        let lines = dividers(&table.names, &kept);
        // One run of text across a column line, with nothing else beside it, is a title or a note.
        kept.retain(|line| {
            let parts = segments(line);
            let across = parts.len() == 1
                && parts[0].len() > 1
                && lines
                    .iter()
                    .any(|d| left_edge(&parts[0]) < d - line.h && right_edge(&parts[0]) > d + line.h);
            // Columns can be so close that a whole row is one run. It is kept, and marked.
            let row = cells(line, &lines, page);
            let across =
                across && !(person_like(line) && filled(&row) >= 2 && !row[table.anchor].spots.is_empty());
            if across {
                self.leave(page, line, Why::NoRecord);
            }
            !across
        });
        let all: Vec<Vec<Cell>> = kept.iter().map(|l| cells(l, &lines, page)).collect();
        let has_start = |c: &[Cell]| !c[table.anchor].spots.is_empty();
        let only_start = |c: &[Cell]| has_start(c) && filled(c) == 1 && c.len() > 1;
        let tops: Vec<f64> = (0..all.len())
            .filter(|i| has_start(&all[*i]) && !only_start(&all[*i]))
            .map(|i| kept[i].y)
            .collect();
        let apart = median(tops.windows(2).map(|w| w[1] - w[0]).collect());
        let nearest = {
            let mut gaps: Vec<f64> = tops.windows(2).map(|w| w[1] - w[0]).collect();
            gaps.sort_by(f64::total_cmp);
            gaps.get(gaps.len().saturating_sub(1) / 2).copied().unwrap_or(0.0)
        };
        // Which line each one belongs to. A start belongs to itself.
        let mut home: Vec<Option<usize>> = vec![None; all.len()];
        let mut doubts: Vec<Vec<Doubt>> = vec![vec![]; all.len()];
        let mut before: Option<usize> = None;
        for i in 0..all.len() {
            let above = if i > 0 { kept[i].y - kept[i - 1].y } else { f64::INFINITY };
            // Without other rows to compare with, text right below belongs together.
            let tight = above < if nearest > 0.0 { 0.8 * nearest } else { 2.0 * kept[i].h };
            let below = if i + 1 < all.len() { kept[i + 1].y - kept[i].y } else { f64::INFINITY };
            let close = apart > 0.0 && above < 0.8 * apart;
            if only_start(&all[i]) {
                if close && before.is_some() {
                    home[i] = before;
                    if let Some(b) = before {
                        doubts[b].push(Doubt::WrappedStart);
                    }
                    continue;
                }
                doubts[i].push(Doubt::Alone);
            } else if !has_start(&all[i]) {
                // A date or phone where the row above has one is a row of its own whose first cell was not read.
                let own = before.is_some_and(|b: usize| {
                    all[i].iter().zip(&all[b]).any(|(now, up)| {
                        !up.spots.is_empty()
                            && !now.hidden
                            && now.text.split(' ').any(|w| date_like(w) || phone_like(w))
                            || phone_like(&now.text) && phone_like(&up.text)
                    })
                });
                if !own {
                    // A cell that is centered on its row can start above it.
                    let next_is_start = i + 1 < all.len() && has_start(&all[i + 1]);
                    let gap = match i {
                        0 if table.last.is_some() => apart,
                        _ => above,
                    };
                    home[i] = if next_is_start && below < 0.7 * gap { Some(i + 1) } else { before };
                    // At the distance of a row, or with several values, it may be somebody whose name was not read.
                    let alone = kept[i].words.len() == 1 && furniture(kept[i]).is_some();
                    if let Some(owner) = home[i]
                        && (!tight && owner < i || filled(&all[i]) >= 2 || alone)
                        && !doubts[owner].contains(&Doubt::Below)
                    {
                        doubts[owner].push(Doubt::Below);
                    }
                    continue;
                }
                doubts[i].push(Doubt::Start);
            } else if let Some(b) = before.filter(|b| kept[i].y - kept[*b].y < 0.55 * apart) {
                // Every cell of the row above may go on here.
                doubts[b].push(Doubt::WrappedStart);
                doubts[i].push(Doubt::Start);
            }
            let parts = segments(kept[i]);
            if parts.len() == 1 && filled(&all[i]) > 1 {
                doubts[i].push(Doubt::Packed);
            }
            home[i] = Some(i);
            before = Some(i);
        }
        let mut numbers: Vec<Option<usize>> = vec![None; all.len()];
        for (i, row) in all.into_iter().enumerate() {
            let Some(owner) = home[i] else {
                // The first lines of a page can finish the last record of the page before.
                match table.last {
                    Some(last) => {
                        let record = &mut self.out.records[last];
                        append(&mut record.cells, row);
                        if !record.doubts.contains(&Doubt::OverPage) {
                            record.doubts.push(Doubt::OverPage);
                        }
                    }
                    None => self.leave(page, kept[i], Why::NoRecord),
                }
                continue;
            };
            let at = match numbers[owner] {
                Some(at) => at,
                None => {
                    // Each doubt once, however many lines raise it.
                    let mut about: Vec<Doubt> = vec![];
                    for doubt in std::mem::take(&mut doubts[owner]) {
                        if !about.contains(&doubt) {
                            about.push(doubt);
                        }
                    }
                    self.out.records.push(Found {
                        group: table.group,
                        cells: vec![Cell::default(); row.len()],
                        doubts: about,
                        key: None,
                    });
                    self.out.records.len() - 1
                }
            };
            numbers[owner] = Some(at);
            append(&mut self.out.records[at].cells, row);
            table.last = Some(at);
        }
        self.table = Some(table);
    }

    fn table_page(&mut self, page: &str, lines: &[Line]) {
        let mut body: Vec<&Line> = vec![];
        let mut seen = false;
        for line in lines {
            let parts = heading(line).filter(|parts| match &self.table {
                // Inside a table, a row of ordinary words must not look like a new heading.
                Some(table) => {
                    let names = &self.out.groups[table.group].headings;
                    let named = parts.len() >= 3 || parts.iter().any(|p| is_name(&text(p)));
                    same_heading(names, parts) || named && parts.iter().all(|p| known(&text(p)))
                }
                None => true,
            });
            let Some(parts) = parts else {
                body.push(line);
                continue;
            };
            if seen || self.continues(&body) {
                self.rows(page, &body);
            } else {
                for line in &body {
                    self.leave(page, line, Why::Title);
                }
            }
            body.clear();
            seen = true;
            self.leave(page, line, Why::Heading);
            let names: Vec<(f64, f64)> = parts.iter().map(|p| (left_edge(p), right_edge(p))).collect();
            let before = self.table.take();
            let group = match &before {
                Some(table) if same_heading(&self.out.groups[table.group].headings, &parts) => table.group,
                _ => self.group(Kind::Table, parts.iter().map(|p| text(p)).collect()),
            };
            let headings = &self.out.groups[group].headings;
            let anchor = headings.iter().position(|h| is_name(h)).unwrap_or(0);
            // A record only goes on under the same heading.
            let last = before.filter(|t| t.group == group).and_then(|t| t.last);
            self.table = Some(Table { group, names, anchor, last });
        }
        if seen {
            self.rows(page, &body);
        } else {
            // A title on a later page is not a row, and it is listed.
            let first = body.iter().position(|l| self.fits(l)).unwrap_or(0);
            for line in &body[..first] {
                self.leave(page, line, Why::Title);
            }
            self.rows(page, &body[first..]);
        }
    }

    /// True when a line starts under at least two column names.
    fn fits(&self, line: &Line) -> bool {
        let Some(table) = &self.table else { return false };
        let parts = segments(line);
        let under =
            table.names.iter().filter(|n| parts.iter().any(|p| (left_edge(p) - n.0).abs() < 1.5 * line.h));
        under.count() >= 2.min(table.names.len())
    }

    /// True when a page without a heading goes on with the table of the page before.
    fn continues(&self, body: &[&Line]) -> bool {
        let real: Vec<_> = body.iter().filter(|l| furniture(l).is_none()).collect();
        let fit = real.iter().filter(|l| self.fits(l)).count();
        fit >= 1 && fit * 2 >= real.len()
    }

    fn manual_page(&mut self, page: &str, lines: &[Line], manual: &Manual) {
        self.table = None;
        self.finish_form();
        let mut dividers = manual.dividers.clone();
        dividers.sort_by(f64::total_cmp);
        let named = manual.heading.and_then(|at| lines.get(at)).map(|l| cells(l, &dividers, page));
        let headings = (0..=dividers.len())
            .map(|i| match named.as_ref().map(|n| n[i].text.clone()) {
                Some(name) if !name.is_empty() => name,
                _ => format!("Column {}", i + 1),
            })
            .collect();
        let group = self.group(Kind::Manual, headings);
        let mut started = false;
        for (at, line) in lines.iter().enumerate() {
            if Some(at) == manual.heading {
                self.leave(page, line, Why::Heading);
                continue;
            }
            let row = cells(line, &dividers, page);
            if manual.starts.contains(&at) {
                self.out.records.push(Found { group, cells: row, doubts: vec![], key: None });
                started = true;
            } else if let Some(why) = furniture(line) {
                self.leave(page, line, why);
            } else if started && let Some(last) = self.out.records.last_mut() {
                append(&mut last.cells, row);
            } else {
                self.leave(page, line, Why::NoRecord);
            }
        }
    }
}

// Labeled forms

#[derive(Clone, Debug)]
struct Pair {
    label: String,
    cell: Cell,
}

struct Form {
    /// Every pair since the form started, over all its pages.
    pairs: Vec<Pair>,
}

/// A word such as "DOB:04/12/1958" holds the end of a label and the start of a value.
fn split_colon(word: &Word) -> Option<(Word, Option<Word>)> {
    let (label, value) = word.t.split_once(':')?;
    if time_like(&word.t) || !label.is_empty() && !label.chars().any(char::is_alphabetic) {
        return None;
    }
    if value.is_empty() {
        return Some((word.clone(), None));
    }
    let share = word.w * (label.chars().count() + 1) as f64 / word.t.chars().count() as f64;
    let first = Word { t: format!("{label}:"), w: share, hidden: false, ..word.clone() };
    let rest = Word { t: value.to_owned(), x: word.x + share, w: word.w - share, ..word.clone() };
    Some((first, Some(rest)))
}

/// A label, the words after it, and where it starts.
type Labeled = (String, Vec<Word>, f64);

/// Labels of a line with the words after each one. The first part is what comes before any label.
fn pairs(line: &Line) -> (Vec<Word>, Vec<Labeled>) {
    let mut words: Vec<Word> = vec![];
    for word in &line.words {
        match split_colon(word) {
            Some((label, rest)) => {
                words.push(label);
                words.extend(rest);
            }
            None => words.push(word.clone()),
        }
    }
    let mut out: Vec<Labeled> = vec![];
    let mut before: Vec<Word> = vec![];
    for word in words {
        if !word.t.ends_with(':') || time_like(&word.t) || word.hidden {
            before.push(word);
            continue;
        }
        before.push(word);
        // The label ends here. It starts at the longest known name, or after the last wide gap.
        let end = before.len();
        let name = |from: usize| text(&before[from..end]).trim_end_matches([':', ' ']).to_owned();
        let tight = (0..end - 1)
            .rev()
            .take_while(|i| before[i + 1].x - before[*i].right() < 0.95 * line.h)
            .last()
            .unwrap_or(end - 1);
        let from = (tight..end)
            .find(|from| end - from <= 4 && known(&name(*from)))
            .unwrap_or(if end - tight <= 4 { tight } else { end - 1 });
        let label = name(from);
        let x = before[from].x;
        let value = before[..from].to_vec();
        match out.last_mut() {
            Some(last) => last.1 = value,
            None => {
                if !value.is_empty() {
                    out.push((String::new(), value, 0.0));
                }
            }
        }
        out.push((label, vec![], x));
        before.clear();
    }
    let loose = match out.last_mut() {
        Some(last) => {
            last.1 = before;
            vec![]
        }
        None => before,
    };
    let mut lead = loose;
    if out.first().is_some_and(|(label, ..)| label.is_empty()) {
        lead = out.remove(0).1;
    }
    (lead, out)
}

fn form_score(lines: &[Line]) -> usize {
    let mut labels: Vec<String> =
        lines.iter().flat_map(|l| pairs(l).1).map(|p| plain(&p.0)).filter(|l| known(l)).collect();
    labels.sort();
    labels.dedup();
    labels.len()
}

fn cell_of(words: &[Word], page: &str) -> Cell {
    let mut cell = Cell::default();
    for word in words {
        add_word(&mut cell, page, word);
    }
    cell
}

impl Finder {
    fn form_page(&mut self, page: &str, lines: &[Line]) {
        self.table = None;
        let parsed: Vec<_> = lines.iter().map(pairs).collect();
        // Two people side by side can't be told apart by lines.
        let beside = parsed.iter().any(|(_, all)| {
            all.iter().enumerate().any(|(i, a)| all[..i].iter().any(|b| plain(&a.0) == plain(&b.0)))
        });
        if beside {
            self.finish_form();
            self.out.unclear.push(page.to_owned());
            return;
        }
        let form = self.form.get_or_insert_with(|| Form { pairs: vec![] });
        let mut left = vec![];
        // Where the value of the last label starts, for a line that goes on below it.
        let mut open: Option<f64> = None;
        let mut empty_label = false;
        for (at, (lead, found)) in parsed.into_iter().enumerate() {
            let line = &lines[at];
            if found.is_empty() && furniture(line).is_some() {
                left.push((at, furniture(line).unwrap_or(Why::Footer)));
                open = None;
                continue;
            }
            if !lead.is_empty() {
                let start = left_edge(&lead);
                let near = at > 0 && line.y - lines[at - 1].y < 2.2 * line.h;
                let below = open.is_some_and(|x| (x - start).abs() < 1.5 * line.h);
                match form.pairs.last_mut() {
                    Some(last) if near && below && (empty_label || found.is_empty()) => {
                        append(std::slice::from_mut(&mut last.cell), vec![cell_of(&lead, page)]);
                        empty_label = false;
                        if found.is_empty() {
                            continue;
                        }
                    }
                    _ => left.push((at, if form.pairs.is_empty() { Why::Title } else { Why::NoRecord })),
                }
            }
            for (label, words, x) in found {
                empty_label = words.is_empty();
                open = Some(if words.is_empty() { x } else { left_edge(&words) });
                form.pairs.push(Pair { label, cell: cell_of(&words, page) });
            }
        }
        for (at, why) in left {
            self.leave(page, &lines[at], why);
        }
    }

    /// Cuts the pairs of a form into records.
    fn finish_form(&mut self) {
        let Some(form) = self.form.take() else { return };
        let labels: Vec<String> = form.pairs.iter().map(|p| plain(&p.label)).collect();
        let Some(starter) = starter(&labels) else { return };
        let mut headings: Vec<String> = vec![];
        let first = labels.iter().position(|l| *l == starter).unwrap_or(0);
        for pair in &form.pairs[first..] {
            if !headings.iter().any(|h| plain(h) == plain(&pair.label)) {
                headings.push(pair.label.clone());
            }
        }
        let group = self.group(Kind::Form, headings);
        let headings: Vec<String> = self.out.groups[group].headings.iter().map(|h| plain(h)).collect();
        let mut now: Option<Found> = None;
        for (at, pair) in form.pairs.into_iter().enumerate() {
            let label = &labels[at];
            let column = headings.iter().position(|h| h == label);
            let (Some(column), true) = (column, at >= first) else {
                let hide = is_secret(&pair.label) && !pair.cell.spots.is_empty();
                self.out.left_out.push(LeftOut {
                    page: pair.cell.spots.first().map(|s| s.page.clone()).unwrap_or_default(),
                    text: format!("{}: {}", pair.label, if hide { secret::HIDDEN } else { &pair.cell.text }),
                    why: Why::Title,
                });
                continue;
            };
            let fresh = *label == starter;
            if fresh {
                self.out.records.extend(now.take());
            }
            let record = now.get_or_insert_with(|| Found {
                group,
                cells: vec![Cell::default(); headings.len()],
                doubts: vec![],
                key: None,
            });
            if !record.cells[column].spots.is_empty() && !fresh {
                // The label that should start a record may not have been read. Neither value is thrown away.
                if !record.doubts.contains(&Doubt::Twice) {
                    record.doubts.push(Doubt::Twice);
                }
            }
            append(std::slice::from_mut(&mut record.cells[column]), vec![pair.cell]);
        }
        self.out.records.extend(now);
    }
}

/// The label that starts each record: a name, or the label that always comes right before it.
fn starter(labels: &[String]) -> Option<String> {
    let count = |l: &str| labels.iter().filter(|x| *x == l).count();
    let mut start = labels
        .iter()
        .find(|l| NAMES.contains(&l.as_str()))
        .or_else(|| labels.iter().find(|l| count(l) == labels.iter().map(|x| count(x)).max().unwrap_or(0)))?
        .clone();
    let mut tried = vec![start.clone()];
    while count(&start) >= 2 {
        let places: Vec<usize> = (0..labels.len()).filter(|i| labels[*i] == start).collect();
        let before: Option<Vec<&String>> =
            places.iter().map(|at| at.checked_sub(1).map(|b| &labels[b])).collect();
        match before.as_deref() {
            Some([first, rest @ ..])
                if rest.iter().all(|l| l == first)
                    && count(first) == places.len()
                    && !tried.contains(first) =>
            {
                start = (*first).clone();
                tried.push(start.clone());
            }
            _ => break,
        }
    }
    Some(start)
}

pub fn find(pages: &[Page]) -> Structure {
    let mut finder = Finder { out: Structure::default(), table: None, form: None, grid: None };
    let sheet = sheet::Sheet::learn(pages);
    for page in pages {
        let before = finder.grid.as_ref().map(|g| &g.1);
        if page.manual.is_none()
            && let Some(found) = grid::read(page, before)
        {
            finder.finish_form();
            finder.table = None;
            let group = match &finder.grid {
                Some((group, memory)) if memory.headings == found.headings => *group,
                _ => finder.group(Kind::Table, found.headings.clone()),
            };
            finder.out.records.extend(found.rows.into_iter().map(|r| Found {
                group,
                cells: r.cells,
                doubts: r.doubts,
                key: None,
            }));
            finder.out.left_out.extend(found.left_out);
            finder.out.columns.push(found.columns);
            finder.grid = Some((group, found.memory));
            continue;
        }
        if let Some(sheet) = sheet.as_ref().filter(|_| page.manual.is_none())
            && let Some(found) = sheet.read(page)
        {
            finder.finish_form();
            let group = finder.group(Kind::Sheet, sheet.headings());
            finder.out.records.extend(found.rows.into_iter().map(|r| Found {
                group,
                cells: r.cells,
                doubts: r.doubts,
                key: None,
            }));
            finder.out.left_out.extend(found.left_out);
            finder.out.columns.push(found.columns);
            continue;
        }
        let lines = lines(&page.words);
        if lines.is_empty() {
            continue;
        }
        if let Some(manual) = &page.manual {
            finder.manual_page(&page.id, &lines, manual);
            continue;
        }
        let refs: Vec<&Line> = lines.iter().collect();
        if lines.iter().any(|l| heading(l).is_some()) {
            finder.finish_form();
            finder.table_page(&page.id, &lines);
        } else if finder.table.is_some() && finder.continues(&refs) {
            finder.table_page(&page.id, &lines);
        } else if form_score(&lines) >= 2 {
            finder.form_page(&page.id, &lines);
        } else {
            finder.finish_form();
            finder.out.unclear.push(page.id.clone());
        }
    }
    finder.finish_form();
    let mut out = finder.out;
    hide_columns(&mut out, pages);
    out
}

/// A column counts as secret by its name, or when at least half of its values look like protected numbers.
fn hide_columns(out: &mut Structure, pages: &[Page]) {
    // A number that goes on below in its column only shows once its cell is put together.
    let mut split: Vec<Spot> = vec![];
    let ids: Vec<Option<usize>> = out
        .groups
        .iter()
        .map(|g| {
            let sheet = g.kind == Kind::Sheet;
            g.headings
                .iter()
                .position(|h| sheet && matches!(sheet::role(h), Some(sheet::Role::Id | sheet::Role::Policy)))
        })
        .collect();
    let cells = out.records.iter_mut().flat_map(|r| {
        let id = ids[r.group];
        r.cells.iter_mut().enumerate().map(move |(at, c)| (Some(at) == id, c))
    });
    for (id, cell) in cells {
        // A column of member IDs is made of one letter and eight digits, which no protected number is.
        if secret::inside(&cell.text) && !(id && secret::member_id(&cell.text)) {
            cell.text = secret::HIDDEN.into();
            cell.alts.clear();
            cell.hidden = true;
            split.extend(cell.spots.iter().cloned());
        }
    }
    for spot in &split {
        hide_spot(&mut out.secret, spot, pages);
    }
    for (at, group) in out.groups.iter_mut().enumerate() {
        for (column, secret) in group.secret.iter_mut().enumerate() {
            let cells = || {
                out.records
                    .iter()
                    .filter(|r| r.group == at)
                    .filter_map(|r| r.cells.get(column))
                    .filter(|c| !c.spots.is_empty())
            };
            let (all, hidden) = (cells().count(), cells().filter(|c| c.hidden).count());
            *secret |= hidden > 0 && hidden * 2 >= all;
        }
        for record in out.records.iter_mut().filter(|r| r.group == at) {
            for (cell, _) in record.cells.iter_mut().zip(&group.secret).filter(|(_, secret)| **secret) {
                if !cell.spots.is_empty() {
                    cell.text = secret::HIDDEN.into();
                    cell.alts.clear();
                    cell.hidden = true;
                }
                for spot in &cell.spots {
                    hide_spot(&mut out.secret, spot, pages);
                }
            }
        }
    }
}

fn hide_spot(out: &mut Vec<(String, usize)>, spot: &Spot, pages: &[Page]) {
    let Some(page) = pages.iter().find(|p| p.id == spot.page) else { return };
    for (i, word) in page.words.iter().enumerate() {
        let (x, y) = (word.x + word.w / 2.0, word.y + word.h / 2.0);
        let inside = spot.x <= x && x <= spot.x + spot.w && spot.y <= y && y <= spot.y + spot.h;
        if inside && !word.hidden {
            out.push((page.id.clone(), i));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn lookalike_letters_read_as_latin_ones_only_when_they_can() {
        // An H read as the Cyrillic one, alone or with Latin letters.
        assert_eq!(latin_only("\u{041E}\u{041D}"), "OH");
        assert_eq!(latin_only("O\u{041D}"), "OH");
        // Cyrillic with letters that look like no Latin one stays as it is.
        assert_eq!(
            latin_only("\u{0421}\u{041E}\u{041A}\u{041E}\u{041B}"),
            "\u{0421}\u{041E}\u{041A}\u{041E}\u{041B}"
        );
        let mut cell = Cell::default();
        add_word(&mut cell, "p", &Word { t: "\u{041E}\u{041D}".into(), c: 1.0, ..Word::default() });
        assert_eq!(cell.text, "OH");
        assert!(cell.sure < 0.8, "the change is marked");
    }

    /// A fixture: each row is a height, and pieces of text at their left edge. Letters are 0.008 wide.
    pub fn page(id: &str, rows: &[(f64, &[(f64, &str)])]) -> Page {
        let mut words = vec![];
        for (y, pieces) in rows {
            for (x, piece) in *pieces {
                let mut at = *x;
                for word in piece.split(' ') {
                    let w = 0.008 * word.chars().count() as f64;
                    words.push(Word { t: word.into(), c: 1.0, x: at, y: *y, w, h: 0.018, ..Word::default() });
                    at += w + 0.007;
                }
            }
        }
        Page { id: id.into(), words, ..Page::default() }
    }

    fn texts(found: &Structure) -> Vec<Vec<&str>> {
        found.records.iter().map(|r| r.cells.iter().map(|c| c.text.as_str()).collect()).collect()
    }

    const HEAD: &[(f64, &str)] = &[(0.04, "Name"), (0.26, "DOB"), (0.38, "Phone"), (0.55, "Address")];

    /// A carrier's export prints its column names close together, so a look can read several as one. Invented.
    #[test]
    fn column_names_read_as_one_are_taken_apart() {
        let head: &[(f64, &str)] = &[
            (0.02, "MbrLastName"),
            (0.14, "Humana ID"),
            (0.26, "Mail ZipCd"),
            (0.38, "Resident Address Resident Address 2 2 Resident City"),
        ];
        let page = page("a", &[(0.1, head), (0.14, &[(0.02, "ALVAREZ"), (0.14, "XH10000001")])]);
        let all = lines(&page.words);
        let names: Vec<String> = heading(&all[0]).unwrap().iter().map(|p| text(p)).collect();
        assert_eq!(
            names,
            [
                "MbrLastName",
                "Humana ID",
                "Mail ZipCd",
                "Resident Address",
                "Resident Address 2",
                "Resident City"
            ]
        );
        // Words that aren't all column names stay one.
        let other = page_words(&["Resident Address", "Total 12 people"]);
        assert_eq!(apart(other).len(), 1);
    }

    fn page_words(texts: &[&str]) -> Segment {
        let words: Vec<Word> = texts
            .join(" ")
            .split(' ')
            .enumerate()
            .map(|(i, t)| Word { t: t.into(), x: 0.05 * i as f64, w: 0.04, h: 0.018, ..Word::default() })
            .collect();
        words
    }

    #[test]
    fn a_table_with_title_total_and_page_number() {
        let found = find(&[page(
            "a",
            &[
                (0.02, &[(0.3, "Example Agency Customer List")]),
                (0.05, &[(0.8, "Report Date 12/01/2026")]),
                (0.10, HEAD),
                (
                    0.14,
                    &[
                        (0.04, "ALVAREZ, RUTH"),
                        (0.26, "04/12/1958"),
                        (0.38, "(555) 555-0142"),
                        (0.55, "12 Elm St"),
                    ],
                ),
                (0.18, &[(0.04, "PAGE, ROBERT"), (0.26, "01/30/1951"), (0.55, "9 Oak Ave")]),
                (0.22, &[(0.04, "TOTAL, ANN"), (0.26, "01/30/1961")]),
                (0.30, &[(0.04, "Total customers: 3")]),
                (0.60, &[(0.45, "Page 1 of 1")]),
            ],
        )]);
        assert_eq!(
            texts(&found),
            [
                ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St"],
                ["PAGE, ROBERT", "01/30/1951", "", "9 Oak Ave"],
                ["TOTAL, ANN", "01/30/1961", "", ""]
            ]
        );
        assert!(found.records.iter().all(|r| r.doubts.is_empty()));
        let why: Vec<Why> = found.left_out.iter().map(|l| l.why).collect();
        assert_eq!(why.len(), 5, "every other line is listed: {:?}", found.left_out);
        assert!(why.contains(&Why::Total) && why.contains(&Why::Footer) && why.contains(&Why::Title));
        assert_eq!(found.groups[0].headings, ["Name", "DOB", "Phone", "Address"]);
        assert!(found.unclear.is_empty());
    }

    #[test]
    fn a_continued_table_with_the_heading_again_or_without_it() {
        let one =
            page("a", &[(0.10, HEAD), (0.14, &[(0.04, "Ann Lee"), (0.26, "04/12/1958"), (0.55, "12 Elm")])]);
        let two = page(
            "b",
            &[
                (0.05, &[(0.3, "Example Agency Customer List")]),
                (
                    0.10,
                    &[
                        (0.04, "Name"),
                        (0.26, "D0B".replace('0', "O").leak()),
                        (0.38, "Phone"),
                        (0.55, "Addross"),
                    ],
                ),
                (0.14, &[(0.04, "Bo Finch"), (0.26, "01/30/1951"), (0.55, "9 Oak Ave")]),
            ],
        );
        let three = page(
            "c",
            &[
                (0.05, &[(0.04, "Cy Park"), (0.26, "02/03/1950"), (0.38, "(555) 555-0107")]),
                (0.09, &[(0.04, "Di Ross"), (0.26, "02/03/1949"), (0.38, "(555) 555-0108")]),
                (0.60, &[(0.45, "Page 3 of 3")]),
            ],
        );
        let found = find(&[one, two, three]);
        assert_eq!(found.groups.len(), 1);
        let names: Vec<&str> = texts(&found).iter().map(|r| r[0]).collect();
        assert_eq!(names, ["Ann Lee", "Bo Finch", "Cy Park", "Di Ross"]);
        assert_eq!(texts(&found)[3][2], "(555) 555-0108");
        assert_eq!(found.records[2].cells[0].spots[0].page, "c");
    }

    #[test]
    fn wrapped_cells_stay_with_their_record_even_over_a_page() {
        let one = page(
            "a",
            &[
                (0.10, HEAD),
                (0.14, &[(0.04, "Ann Lee"), (0.26, "04/12/1958"), (0.55, "12 Elm St Apt 4")]),
                (0.163, &[(0.55, "Mason OH 45040")]),
                (0.21, &[(0.04, "Bo Finch"), (0.26, "01/30/1951"), (0.55, "9 Oak Ave")]),
                (0.28, &[(0.04, "Cy Alexander"), (0.26, "01/30/1952"), (0.55, "1 Fir Ave")]),
                (0.303, &[(0.04, "Montgomery")]),
                (0.32, &[(0.04, "Jr")]),
                (0.35, &[(0.04, "Di Ross"), (0.26, "01/30/1953"), (0.55, "77 Birch Road")]),
            ],
        );
        let two = page(
            "b",
            &[
                (0.10, HEAD),
                (0.13, &[(0.55, "Hamilton OH 45011")]),
                (0.18, &[(0.04, "Ed Vale"), (0.26, "01/30/1954")]),
                (0.25, &[(0.04, "Flo Moss")]),
            ],
        );
        let found = find(&[one, two]);
        let rows = texts(&found);
        assert_eq!(rows[0][3], "12 Elm St Apt 4 Mason OH 45040");
        assert_eq!(found.records[0].cells[3].spots.len(), 2);
        assert_eq!(rows[2][0], "Cy Alexander Montgomery Jr");
        assert_eq!(found.records[2].doubts, [Doubt::WrappedStart]);
        assert_eq!(rows[3][3], "77 Birch Road Hamilton OH 45011");
        assert_eq!(found.records[3].cells[3].spots[1].page, "b");
        assert_eq!(found.records[3].doubts, [Doubt::OverPage]);
        assert_eq!((rows[5][0], found.records[5].doubts.as_slice()), ("Flo Moss", &[Doubt::Alone][..]));
        assert_eq!(rows.len(), 6);
    }

    #[test]
    fn a_row_whose_name_was_not_read_is_its_own_record() {
        let found = find(&[page(
            "a",
            &[
                (0.10, HEAD),
                (0.14, &[(0.04, "Ann Lee"), (0.26, "04/12/1958"), (0.38, "(555) 555-0142")]),
                (0.18, &[(0.26, "01/30/1951"), (0.38, "(555) 555-0143")]),
            ],
        )]);
        assert_eq!(texts(&found).len(), 2);
        assert_eq!(found.records[1].doubts, [Doubt::Start]);
    }

    #[test]
    fn right_aligned_and_long_values_stay_in_their_column() {
        let found = find(&[page(
            "a",
            &[
                (0.10, &[(0.04, "Last Name"), (0.16, "First Name"), (0.35, "Premium"), (0.48, "City")]),
                (0.14, &[(0.04, "Vandersloot"), (0.16, "Ann"), (0.374, "9.10"), (0.48, "Mason")]),
                (0.18, &[(0.04, "Li"), (0.16, "Maximiliana Jo"), (0.342, "1,200.10"), (0.48, "Mobile")]),
            ],
        )]);
        assert_eq!(
            texts(&found),
            [["Vandersloot", "Ann", "9.10", "Mason"], ["Li", "Maximiliana Jo", "1,200.10", "Mobile"]]
        );
    }

    #[test]
    fn labeled_blocks_with_two_labels_on_a_line_and_wrapped_values() {
        let block = |y: f64, name: &'static str, born: &'static str| {
            vec![
                (y, vec![(0.05, "Client ID:"), (0.2, "77")]),
                (y + 0.03, vec![(0.05, "Name:"), (0.2, name), (0.6, "Date of Birth:"), (0.75, born)]),
                (y + 0.06, vec![(0.05, "Address:"), (0.2, "12 Elm St")]),
                (y + 0.085, vec![(0.2, "Mason OH 45040")]),
                (y + 0.11, vec![(0.05, "Phone:(555)"), (0.2, "555-0142")]),
            ]
        };
        let mut rows =
            vec![(0.01, vec![(0.3, "Customer details")]), (0.03, vec![(0.05, "Agent: Pat Example")])];
        rows.extend(block(0.1, "Ann Lee", "04/12/1958"));
        rows.extend(block(0.3, "Bo Finch", "01/30/1951"));
        rows.push((0.6, vec![(0.4, "Page 1 of 1")]));
        let rows: Vec<(f64, &[(f64, &str)])> = rows.iter().map(|(y, r)| (*y, r.as_slice())).collect();
        let found = find(&[page("a", &rows)]);
        assert_eq!(found.groups[0].headings, ["Client ID", "Name", "Date of Birth", "Address", "Phone"]);
        assert_eq!(
            texts(&found),
            [
                ["77", "Ann Lee", "04/12/1958", "12 Elm St Mason OH 45040", "(555) 555-0142"],
                ["77", "Bo Finch", "01/30/1951", "12 Elm St Mason OH 45040", "(555) 555-0142"]
            ]
        );
        assert!(found.left_out.iter().any(|l| l.text.contains("Pat Example")), "{:?}", found.left_out);
    }

    #[test]
    fn values_below_their_label() {
        let found = find(&[page(
            "a",
            &[
                (0.10, &[(0.05, "Name:")]),
                (0.125, &[(0.05, "Ann Lee")]),
                (0.16, &[(0.05, "Phone:")]),
                (0.185, &[(0.05, "(555) 555-0142")]),
            ],
        )]);
        assert_eq!(texts(&found), [["Ann Lee", "(555) 555-0142"]]);
    }

    #[test]
    fn a_form_goes_on_over_a_page_and_marks_a_repeated_label() {
        let one = page("a", &[(0.1, &[(0.05, "Name: Ann Lee")]), (0.13, &[(0.05, "DOB: 04/12/1958")])]);
        let two = page(
            "b",
            &[
                (0.1, &[(0.05, "Phone: (555) 555-0142")]),
                (0.2, &[(0.05, "Name: Bo Finch")]),
                (0.23, &[(0.05, "DOB: 01/30/1951")]),
                (0.3, &[(0.05, "DOB: 01/30/1952")]),
            ],
        );
        let found = find(&[one, two]);
        assert_eq!(texts(&found)[0], ["Ann Lee", "04/12/1958", "(555) 555-0142"]);
        assert_eq!(found.records[1].doubts, [Doubt::Twice]);
        assert_eq!(texts(&found)[1][1], "01/30/1951 01/30/1952", "neither value is thrown away");
    }

    #[test]
    fn unclear_pages_say_so_and_take_marks_by_hand() {
        let rows: &[(f64, &[(f64, &str)])] = &[
            (0.1, &[(0.05, "Ann Lee"), (0.4, "Mason")]),
            (0.14, &[(0.4, "Ohio")]),
            (0.18, &[(0.05, "Bo Finch"), (0.4, "Hamilton")]),
        ];
        let mut one = page("a", rows);
        let beside = page(
            "b",
            &[(0.1, &[(0.05, "Name: Ann"), (0.5, "Name: Bo")]), (0.13, &[(0.05, "DOB: 1"), (0.5, "DOB: 2")])],
        );
        let found = find(&[page("a", rows), beside]);
        assert_eq!(
            (found.unclear.as_slice(), found.records.len()),
            (&["a".to_owned(), "b".to_owned()][..], 0)
        );
        one.manual = Some(Manual { dividers: vec![0.3], starts: vec![0, 2], heading: None });
        let found = find(&[one]);
        assert_eq!(texts(&found), [["Ann Lee", "Mason Ohio"], ["Bo Finch", "Hamilton"]]);
        assert_eq!(found.groups[0].headings, ["Column 1", "Column 2"]);
    }

    #[test]
    fn a_secret_column_is_hidden_by_name_or_by_its_values() {
        for name in ["SSN", "Other"] {
            let mut p = page(
                "a",
                &[
                    (0.10, &[(0.04, "Name"), (0.26, name), (0.45, "Phone")]),
                    (0.14, &[(0.04, "Ann Lee"), (0.26, "123-45-6789"), (0.45, "(555) 555-0142")]),
                    (0.18, &[(0.04, "Bo Finch"), (0.26, "unreadable"), (0.45, "(555) 555-0143")]),
                ],
            );
            let which = secret::find(&lines(&p.words));
            assert!(secret::hide(&mut p.words, &which));
            let found = find(std::slice::from_ref(&p));
            assert_eq!(found.groups[0].secret, [false, true, false]);
            assert!(texts(&found).iter().all(|r| r[1] == secret::HIDDEN && r[2].starts_with("(555)")));
            assert_eq!(found.secret.len(), 1, "the value that did not look like one is hidden too");
            assert!(!format!("{found:?}").contains("6789"));
        }
    }
    /// Rows that start at the same places, 0.04 apart.
    fn grid<'a>(xs: &[f64], gap: f64, rows: &[&[&'a str]]) -> Vec<(f64, Vec<(f64, &'a str)>)> {
        rows.iter()
            .enumerate()
            .map(|(i, row)| {
                let cells =
                    xs.iter().zip(*row).filter(|(_, t)| !t.is_empty()).map(|(x, t)| (*x, *t)).collect();
                (0.10 + gap * i as f64, cells)
            })
            .collect()
    }

    fn paper(id: &str, rows: &[(f64, Vec<(f64, &str)>)]) -> Page {
        let rows: Vec<(f64, &[(f64, &str)])> = rows.iter().map(|(y, r)| (*y, r.as_slice())).collect();
        page(id, &rows)
    }

    /// Every word is in a record or in the list of lines that made none.
    fn nothing_lost(page: &Page, found: &Structure) {
        let mut kept: Vec<String> = found
            .records
            .iter()
            .flat_map(|r| &r.cells)
            .map(|c| c.text.clone())
            .chain(found.left_out.iter().map(|l| l.text.clone()))
            .flat_map(|t| t.split(' ').map(str::to_owned).collect::<Vec<_>>())
            .filter(|w| !w.is_empty())
            .collect();
        for word in &page.words {
            let at = kept.iter().position(|k| *k == word.t).unwrap_or_else(|| panic!("{} was lost", word.t));
            kept.remove(at);
        }
    }

    const FOUR: [f64; 4] = [0.04, 0.26, 0.38, 0.55];
    const NAMES4: &[&str] = &["Name", "DOB", "Phone", "Address"];

    #[test]
    fn layout_narrow_columns_make_marked_rows_and_not_lost_ones() {
        let p = paper(
            "a",
            &grid(
                &[0.04, 0.115, 0.21, 0.319],
                0.04,
                &[
                    NAMES4,
                    &["Cy Finch", "04/12/1958", "555-555-0142", "12 Elm"],
                    &["Bo Finch", "01/30/1951", "555-555-0143", "9 Oak"],
                ],
            ),
        );
        let found = find(std::slice::from_ref(&p));
        nothing_lost(&p, &found);
        assert_eq!(texts(&found)[0], ["Cy Finch", "04/12/1958", "555-555-0142", "12 Elm"]);
        assert!(found.records.len() == 2 && found.records.iter().all(|r| !r.doubts.is_empty()));
    }

    #[test]
    fn layout_rows_without_a_name_never_join_the_row_above_unmarked() {
        let p = paper(
            "a",
            &grid(
                &FOUR,
                0.04,
                &[
                    NAMES4,
                    &["Ann Lee", "04/12/1958", "", "12 Elm St"],
                    &["Bo Finch", "01/30/1951", "", "9 Oak Ave"],
                    &["", "", "", "77 Birch Road"],
                    &["Cy Park", "", "(555) 555-0107", ""],
                    &["Di Ross", "01/30/1953", "", ""],
                    &["Ed Vale", "01/30/1954", "", ""],
                ],
            ),
        );
        let found = find(std::slice::from_ref(&p));
        nothing_lost(&p, &found);
        assert!(found.records[0].doubts.is_empty() && found.records[2].doubts.is_empty());
        assert_eq!(found.records[1].doubts, [Doubt::Below]);
        // Single spaced, with no name and two values.
        let mut rows =
            grid(&FOUR, 0.06, &[NAMES4, &["A B", "04/12/1958", "", "12 Elm"], &["C D", "", "", "9 Oak"]]);
        rows.push((0.245, vec![(0.38, "none"), (0.55, "4 Fir")]));
        let found = find(&[paper("a", &rows)]);
        assert_eq!(found.records[1].doubts, [Doubt::Below]);
    }

    #[test]
    fn layout_right_aligned_numbers_and_an_empty_column() {
        let found = find(&[paper(
            "a",
            &[
                (
                    0.10,
                    vec![(0.04, "Name"), (0.26, "Email"), (0.45, "Zip"), (0.60, "Premium"), (0.75, "City")],
                ),
                (0.14, vec![(0.04, "Ann Lee"), (0.434, "45040"), (0.632, "9.1"), (0.75, "Mason")]),
                (0.18, vec![(0.04, "Bo Finch"), (0.434, "45011"), (0.584, "1,234.10"), (0.75, "Oxford")]),
            ],
        )]);
        assert_eq!(
            texts(&found),
            [["Ann Lee", "", "45040", "9.1", "Mason"], ["Bo Finch", "", "45011", "1,234.10", "Oxford"]]
        );
    }

    #[test]
    fn layout_double_spaced_rows_with_single_spaced_wraps() {
        let found = find(&[paper(
            "a",
            &[
                (0.10, vec![(0.04, "Name"), (0.26, "DOB"), (0.55, "Address")]),
                (0.16, vec![(0.04, "Ann Lee"), (0.26, "04/12/1958"), (0.55, "12 Elm St Apt")]),
                (0.185, vec![(0.55, "4")]),
                (0.26, vec![(0.04, "Bo Finch"), (0.26, "01/30/1951"), (0.55, "9 Oak Ave")]),
                (0.36, vec![(0.04, "Cy Park"), (0.26, "01/30/1952"), (0.55, "1 Fir Ave")]),
                (0.60, vec![(0.5, "3")]),
            ],
        )]);
        assert_eq!(texts(&found)[0][2], "12 Elm St Apt 4");
        assert_eq!(found.records[0].doubts, [Doubt::Below], "a lone number could be a page number");
        assert!(found.records.len() == 3 && found.records[2].doubts.is_empty());
        assert_eq!(found.left_out.last().unwrap().why, Why::Footer);
    }

    #[test]
    fn layout_page_headers_and_people_named_like_one() {
        let p = paper(
            "a",
            &[
                (0.02, vec![(0.04, "Example Agency"), (0.7, "Page 1 of 2")]),
                (0.05, vec![(0.04, "Run date 12/01/2026")]),
                (0.10, vec![(0.04, "Last Name"), (0.2, "First Name"), (0.4, "Zip")]),
                (0.14, vec![(0.04, "Grand"), (0.2, "Ann"), (0.4, "45040")]),
                (0.18, vec![(0.04, "Count"), (0.2, "Bo"), (0.4, "45011")]),
                (0.22, vec![(0.04, "Page"), (0.2, "Cy"), (0.4, "45012")]),
                (0.26, vec![(0.04, "Total"), (0.2, "Di"), (0.4, "45013")]),
                (0.32, vec![(0.04, "Grand total 4")]),
                (0.36, vec![(0.04, "Total premium"), (0.4, "1,200.00")]),
            ],
        );
        let found = find(std::slice::from_ref(&p));
        nothing_lost(&p, &found);
        let names: Vec<&str> = texts(&found).iter().map(|r| r[0]).collect();
        assert_eq!(names, ["Grand", "Count", "Page", "Total"]);
    }

    #[test]
    fn layout_two_tables_on_a_page_keep_their_own_columns() {
        let p = paper(
            "a",
            &[
                (0.10, vec![(0.04, "Name"), (0.26, "DOB"), (0.38, "Phone"), (0.55, "Address")]),
                (0.14, vec![(0.04, "Ann Lee"), (0.26, "04/12/1958"), (0.55, "12 Elm St")]),
                (0.30, vec![(0.04, "City"), (0.4, "Client")]),
                (0.34, vec![(0.04, "Mason"), (0.4, "Bo Finch")]),
                (0.38, vec![(0.04, "Oxford"), (0.4, "Cy Park")]),
            ],
        );
        let found = find(std::slice::from_ref(&p));
        assert_eq!(found.groups.len(), 2);
        assert_eq!(texts(&found)[1..], [["Mason", "Bo Finch"], ["Oxford", "Cy Park"]]);
    }

    #[test]
    fn layout_swapped_columns_are_another_table() {
        let xs = [0.04, 0.2, 0.36, 0.5, 0.7];
        let one = paper(
            "a",
            &grid(
                &xs,
                0.04,
                &[
                    &["Last Name", "First Name", "DOB", "Phone", "City"],
                    &["Lee", "Ann", "04/12/1958", "555-555-0142", "Mason"],
                ],
            ),
        );
        let two = paper(
            "b",
            &grid(
                &xs,
                0.04,
                &[
                    &["First Name", "Last Name", "DOB", "Phone", "City"],
                    &["Bo", "Finch", "01/30/1951", "555-555-0143", "Mason"],
                ],
            ),
        );
        let found = find(&[one, two]);
        assert_eq!((found.groups.len(), found.records[1].group), (2, 1));
    }

    #[test]
    fn layout_all_caps() {
        let found = find(&[paper(
            "a",
            &grid(
                &FOUR,
                0.03,
                &[
                    &["NAME", "DOB", "PHONE", "ADDRESS"],
                    &["DISTRIBUTOR, BILL", "04/12/1958", "(555) 555-0142", "12 SILO BLDG"],
                    &["BOGGS, LIZ", "01/30/1951", "(555) 555-0143", "9 GOLD ST"],
                ],
            ),
        )]);
        assert_eq!(texts(&found)[1], ["BOGGS, LIZ", "01/30/1951", "(555) 555-0143", "9 GOLD ST"]);
        assert!(found.records.iter().all(|r| r.doubts.is_empty() && r.cells.iter().all(|c| !c.crosses)));
    }

    #[test]
    fn layout_a_long_name_that_runs_into_the_next_column_is_marked() {
        let found = find(&[paper(
            "a",
            &grid(
                &[0.04, 0.22, 0.5],
                0.04,
                &[
                    &["Name", "Address", "Zip"],
                    &["Ann Lee", "12 Elm St", "45040"],
                    &["Bo Finch", "9 Oak Ave", "45011"],
                    &["Maximiliana Alexandria Montgomery", "", "45012"],
                ],
            ),
        )]);
        let last = &found.records[2].cells;
        assert!(last[0].crosses && (last[1].spots.is_empty() || last[1].crosses), "{last:?}");
        assert!(found.records[..2].iter().all(|r| r.cells.iter().all(|c| !c.crosses)));
    }

    #[test]
    fn layout_a_name_and_address_that_both_wrap_are_marked() {
        let mut rows = grid(
            &FOUR,
            0.07,
            &[
                NAMES4,
                &["Ann Lee", "04/12/1958", "", "12 Elm St"],
                &["Bo Alexander", "01/30/1951", "", "9 Oak Ave"],
                &["Cy Park", "01/30/1952", "", "1 Fir Ave"],
                &["Di Ross", "01/30/1953", "", "2 Fir Ave"],
            ],
        );
        rows.push((0.263, vec![(0.04, "Montgomery"), (0.55, "Mason OH")]));
        let found = find(&[paper("a", &rows)]);
        let at = texts(&found).iter().position(|r| r[0] == "Bo Alexander").unwrap();
        assert_eq!(found.records[at].doubts, [Doubt::WrappedStart]);
        assert_eq!(found.records[at + 1].doubts, [Doubt::Start]);
    }

    #[test]
    fn layout_a_tilted_page() {
        let mut p = paper(
            "a",
            &grid(
                &FOUR,
                0.04,
                &[
                    NAMES4,
                    &["Ann Lee", "04/12/1958", "(555) 555-0142", "12 Elm St"],
                    &["Bo Finch", "01/30/1951", "", "9 Oak Ave"],
                ],
            ),
        );
        // What is left of a lean after straightening.
        for w in &mut p.words {
            w.y += w.x * 0.004;
        }
        let found = find(&[p]);
        assert_eq!(texts(&found)[1], ["Bo Finch", "01/30/1951", "", "9 Oak Ave"]);
    }

    #[test]
    fn layout_a_number_split_over_lines_or_after_a_label_is_hidden() {
        let mut p = paper(
            "a",
            &[
                (0.10, vec![(0.04, "Name"), (0.26, "Remarks"), (0.45, "Phone")]),
                (0.14, vec![(0.04, "Ann Lee"), (0.26, "900-12-"), (0.45, "(555) 555-0142")]),
                (0.163, vec![(0.26, "3456")]),
                (0.21, vec![(0.04, "Bo Finch"), (0.26, "likes tea"), (0.45, "(555) 555-0143")]),
                (0.28, vec![(0.04, "Cy Park"), (0.26, "likes pie"), (0.45, "(555) 555-0144")]),
            ],
        );
        let which = secret::find(&lines(&p.words));
        secret::hide(&mut p.words, &which);
        let found = find(std::slice::from_ref(&p));
        assert!(found.records[0].cells[1].hidden && !format!("{:?}", found.records).contains("3456"));
        assert!(!found.groups[0].secret[1] || found.records.len() == 1);
        assert_eq!(found.secret.len(), 2, "both halves are hidden in the words too");
        let form = [paper(
            "a",
            &[
                (0.06, vec![(0.05, "SSN: 9OO-l2-34S")]),
                (0.10, vec![(0.05, "Name: Ann Lee")]),
                (0.13, vec![(0.05, "DOB: 04/12/1958")]),
            ],
        )];
        let mut words = form[0].words.clone();
        let which = secret::find(&lines(&words));
        secret::hide(&mut words, &which);
        let found = find(&[Page { words, ..page("a", &[]) }]);
        assert!(!format!("{:?}{:?}", found.left_out, found.records).contains("34S"));
    }

    #[test]
    fn layout_any_words_anywhere_never_panic() {
        let mut seed = 7u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let some = [
            "Name",
            "DOB",
            "Phone:",
            "SSN:",
            ":",
            "1",
            "Page",
            "Total",
            "04/12/58",
            "é:ß",
            "•••",
            "",
            "Address",
            "x:y",
        ];
        for _ in 0..400 {
            let words = (0..60)
                .map(|i| Word {
                    t: some[(next() * some.len() as f64) as usize].into(),
                    x: next(),
                    y: next() * 0.4,
                    w: next() * 0.2,
                    h: if i == 3 { f64::NAN } else { next() * 0.03 },
                    ..Word::default()
                })
                .collect();
            let p = Page { id: "a".into(), words, ..Page::default() };
            secret::find(&lines(&p.words));
            find(&[p]);
        }
    }
}
