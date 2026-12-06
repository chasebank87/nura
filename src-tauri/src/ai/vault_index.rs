//! What the redactor and the tripwire look for (spec §4.6, §4.8): `VaultIndex`, the vault's names, phones,
//! emails, member IDs, policy numbers, birth dates and addresses and its record names, and with it the
//! `FreeTextIndex` of `redact`. Both are built in memory at unlock and dropped at lock. Neither is ever
//! written anywhere, and nothing in them goes into a request: they only decide what is swapped or blocked.
//!
//! Text is compared in one folded form: NFKC with the accents taken off, lower case, and zero-width and
//! bidi characters removed. Words are runs of letters and digits, so "Lopez, Mary", "Mary-Kate" and
//! "Mr. Lopez" are word sequences like any other.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{Arc, LazyLock},
};

use rusqlite::Connection;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::{outbound::Match, redact::FreeTextIndex};
use crate::{
    error::Result,
    records::ai_index::{self, Entry, Field},
};

/// Zero-width, joiner, bidi and other characters that show nothing. They are dropped before any match.
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
    )
}

/// Text in the folded form, with the place in the original text of each byte, so a match can be swapped
/// in what the user typed.
#[derive(Debug, Clone, Default)]
pub struct Folded {
    pub text: String,
    /// For each byte of `text`, the original character's start and end.
    from: Vec<(usize, usize)>,
}

impl Folded {
    /// Where the folded bytes `start..end` came from in the original text.
    pub fn original(&self, start: usize, end: usize) -> (usize, usize) {
        (self.from[start].0, self.from[end - 1].1)
    }
}

/// The folded form of `text`.
pub fn fold(text: &str) -> Folded {
    let mut out = Folded { text: String::with_capacity(text.len()), from: Vec::with_capacity(text.len()) };
    let mut one = [0u8; 4];
    for (at, c) in text.char_indices() {
        if invisible(c) || is_combining_mark(c) {
            // A mark or a joiner belongs with the character before it, so a swap takes it too.
            if let Some(last) = out.from.last_mut()
                && last.1 == at
            {
                last.1 = at + c.len_utf8();
            }
            continue;
        }
        let place = (at, at + c.len_utf8());
        for d in std::iter::once(c).nfkd().filter(|d| !is_combining_mark(*d) && !invisible(*d)) {
            for l in d.to_lowercase() {
                out.text.push_str(l.encode_utf8(&mut one));
                out.from.extend(std::iter::repeat_n(place, l.len_utf8()));
            }
        }
    }
    out
}

/// The folded form alone.
pub fn folded(text: &str) -> String {
    fold(text).text
}

/// A run of letters and digits in folded text, by byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
}

impl Word {
    pub fn of<'t>(&self, text: &'t str) -> &'t str {
        &text[self.start..self.end]
    }
}

/// The words of folded text.
pub fn words(text: &str) -> Vec<Word> {
    runs(text, char::is_alphanumeric)
}

/// Maximal runs of characters of one class, by byte range.
pub fn runs(text: &str, class: impl Fn(char) -> bool) -> Vec<Word> {
    let mut out = vec![];
    let mut start = None;
    for (at, c) in text.char_indices() {
        match (class(c), start) {
            (true, None) => start = Some(at),
            (false, Some(s)) => {
                out.push(Word { start: s, end: at });
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(Word { start: s, end: text.len() });
    }
    out
}

/// Whether two runs belong to one value written with separators, such as "(513) 555-0101" or
/// "1EG4-TE5-MK73": the gap is at most three characters and has no letter or digit.
pub fn joined(text: &str, left: Word, right: Word) -> bool {
    let gap = &text[left.end..right.start];
    gap.chars().count() <= 3 && !gap.chars().any(char::is_alphanumeric)
}

/// Every run of consecutive runs that `joined` allows, up to `most` characters, as the concatenated text
/// with the first and last run's index. Shortest first for each start.
pub fn windows(text: &str, runs: &[Word], most: usize) -> Vec<(String, usize, usize)> {
    let mut out = vec![];
    for i in 0..runs.len() {
        let mut joined_text = String::new();
        for j in i..runs.len() {
            if j > i && !joined(text, runs[j - 1], runs[j]) {
                break;
            }
            joined_text.push_str(runs[j].of(text));
            if joined_text.len() > most {
                break;
            }
            out.push((joined_text.clone(), i, j));
        }
    }
    out
}

/// Street words written in full or short, so "12 Elm Street" and "12 Elm St" are one address.
fn canon(word: &str) -> &str {
    match word {
        "street" => "st",
        "avenue" => "ave",
        "road" => "rd",
        "drive" => "dr",
        "lane" => "ln",
        "boulevard" => "blvd",
        "court" => "ct",
        "place" => "pl",
        "circle" => "cir",
        "parkway" => "pkwy",
        "highway" => "hwy",
        "terrace" => "ter",
        "north" => "n",
        "south" => "s",
        "east" => "e",
        "west" => "w",
        other => other,
    }
}

/// The street words an address pattern ends with, in their short form.
pub const STREET_WORDS: &[&str] =
    &["st", "ave", "rd", "dr", "ln", "blvd", "ct", "pl", "cir", "pkwy", "hwy", "ter", "way", "trl", "sq"];

/// The words of folded text in the form phrases are kept in.
pub fn phrase_words<'t>(text: &'t str, words: &[Word]) -> Vec<&'t str> {
    words.iter().map(|w| canon(w.of(text))).collect()
}

/// Common words, and the words of state and county names. A single word on this list is never asked
/// about, and a record name made only of these is left alone (spec §4.6 rule 3).
static COMMON: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut out: HashSet<String> = listed(include_str!("common_words.txt")).collect();
    // A one-word place, such as Ohio, or Hamilton in "Hamilton County". A word inside a longer name, such
    // as Mary in "St. Mary's County", is still asked about.
    for place in crate::records::counties::place_names() {
        let text = folded(place);
        let all: Vec<&str> = words(&text).iter().map(|w| w.of(&text)).collect();
        if let [one] | [one, "county" | "parish" | "borough" | "city" | "municipality"] = all[..] {
            out.insert(one.to_owned());
        }
    }
    out
});

/// The entries of a bundled word list: one per line, `#` starts a comment.
pub fn listed(text: &'static str) -> impl Iterator<Item = String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(folded)
}

/// Whether a folded word is a common word or part of a place's name. Words of one or two characters
/// count as common.
pub fn common(word: &str) -> bool {
    word.chars().count() <= 2 || COMMON.contains(word)
}

/// What a value in the index is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Name,
    Attendee,
    Address,
    Email,
    Phone,
    MemberId,
    PolicyNumber,
    Plan,
    PlanType,
    ActivityType,
    Carrier,
    Venue,
    Event,
    Folder,
    Document,
    BatchTask,
    Device,
}

impl Kind {
    /// What the tripwire reports for this kind. Catalog plan, plan type, activity type and carrier names are
    /// the agent's catalog and often a public plan's own name, so the redactor swaps them but the tripwire
    /// doesn't look for them.
    pub fn matched(self) -> Option<Match> {
        use Kind::*;
        Some(match self {
            Name | Attendee => Match::Name,
            Address => Match::Address,
            Email => Match::Email,
            Phone => Match::Phone,
            MemberId => Match::MemberId,
            PolicyNumber => Match::PolicyNumber,
            Plan | PlanType | ActivityType | Carrier => return None,
            Venue | Event | Folder | Document | BatchTask | Device => Match::RecordName,
        })
    }

    /// Whether a match of this kind names one customer.
    pub fn person(self) -> bool {
        matches!(
            self,
            Kind::Name | Kind::Attendee | Kind::Address | Kind::Email | Kind::Phone | Kind::MemberId
        )
    }
}

/// One thing a value points at: the record, or for a carrier label or venue, the text as stored.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hit {
    pub kind: Kind,
    pub record: Option<String>,
}

/// The vault's identifying values and record names, in folded form.
#[derive(Debug, Default)]
pub struct VaultIndex {
    /// Word sequences joined by one space: names, addresses and record names.
    phrases: HashMap<String, BTreeSet<Hit>>,
    /// The most words in one phrase.
    longest: usize,
    /// Phrases written with no spaces, for text spelled out a letter at a time.
    compact: Vec<(String, Kind)>,
    emails: HashMap<String, BTreeSet<Hit>>,
    /// Ten digits.
    phones: HashMap<String, BTreeSet<Hit>>,
    /// Member IDs and policy numbers, letters and digits only.
    ids: HashMap<String, BTreeSet<Hit>>,
    longest_id: usize,
    /// Birth dates as digits: year-month-day, month-day-year, and without leading zeros.
    births: HashSet<String>,
    /// Each word of a customer's first or last name, with the customers who have it.
    name_words: HashMap<String, BTreeSet<String>>,
}

/// The shortest phrase written with no spaces that the tripwire looks for in spelled-out text.
const COMPACT: usize = 6;
/// Member IDs and policy numbers shorter than this are too common to look for.
const SHORTEST_ID: usize = 4;

impl VaultIndex {
    pub fn new(entries: &[Entry]) -> Self {
        let mut index = VaultIndex::default();
        let mut people: HashMap<&str, (bool, [Option<&str>; 3])> = HashMap::new();
        for e in entries {
            // A value of a record in Trash is still looked for. It is masked, never swapped for a handle.
            let record = if e.live { e.record.clone() } else { None };
            match e.field {
                Field::Name | Field::First | Field::Last => {
                    let Some(id) = e.record.as_deref() else { continue };
                    let at = match e.field {
                        Field::Name => 0,
                        Field::First => 1,
                        _ => 2,
                    };
                    let person = people.entry(id).or_default();
                    person.0 = e.live;
                    person.1[at] = Some(e.text.as_str());
                }
                Field::Attendee => index.phrase(&e.text, Hit { kind: Kind::Attendee, record }, 2),
                Field::Phone => index.phone(&e.text, Hit { kind: Kind::Phone, record }),
                Field::Email => {
                    let email = folded(e.text.trim());
                    if email.contains('@') {
                        index.emails.entry(email).or_default().insert(Hit { kind: Kind::Email, record });
                    }
                }
                Field::MemberId => index.id(&e.text, Hit { kind: Kind::MemberId, record }),
                Field::PolicyNumber => index.id(&e.text, Hit { kind: Kind::PolicyNumber, record }),
                Field::BirthDate => index.births.extend(birth_forms(&e.text)),
                Field::Address => {
                    let street = e.text.split([',', '\n']).next().unwrap_or_default();
                    let text = folded(street);
                    let all = words(&text);
                    if all.len() >= 2 && all.iter().any(|w| w.of(&text).chars().all(|c| c.is_ascii_digit())) {
                        index.phrase(street, Hit { kind: Kind::Address, record }, 2);
                    }
                }
                Field::FreeText => {}
                field => {
                    let kind = match field {
                        Field::Plan => Kind::Plan,
                        Field::PlanType => Kind::PlanType,
                        Field::ActivityType => Kind::ActivityType,
                        Field::Carrier => Kind::Carrier,
                        Field::Venue => Kind::Venue,
                        Field::Event => Kind::Event,
                        Field::Folder => Kind::Folder,
                        Field::Document => Kind::Document,
                        Field::BatchTask => Kind::BatchTask,
                        _ => Kind::Device,
                    };
                    let text = folded(&e.text);
                    let all = words(&text);
                    if all.iter().all(|w| common(w.of(&text))) {
                        continue;
                    }
                    // A carrier label or a venue has no record of its own: the handle keeps the text.
                    let record = if matches!(kind, Kind::Carrier | Kind::Venue) {
                        Some(e.text.trim().to_owned())
                    } else {
                        record
                    };
                    index.phrase(&e.text, Hit { kind, record }, 1);
                }
            }
        }
        index.people(&people);
        index
    }

    /// A customer's names: as stored, first and last, the first word of the first name and the last,
    /// "Last, First", and "Mr. Last" when no other customer has that last name. A customer in Trash is
    /// looked for under no record, and isn't offered by rule 3.
    fn people(&mut self, people: &HashMap<&str, (bool, [Option<&str>; 3])>) {
        let split = |name: &str| -> Vec<String> {
            let text = folded(name);
            words(&text).iter().map(|w| w.of(&text).to_owned()).collect()
        };
        let mut lasts: HashMap<Vec<String>, usize> = HashMap::new();
        let mut parts = vec![];
        for (id, (live, [name, first, last])) in people {
            let whole = name.map(split).unwrap_or_default();
            let mut first = first.map(split).unwrap_or_default();
            let mut last = last.map(split).unwrap_or_default();
            if first.is_empty() && whole.len() >= 2 {
                first = whole[..whole.len() - 1].to_vec();
            }
            if last.is_empty() && whole.len() >= 2 {
                last = whole[whole.len() - 1..].to_vec();
            }
            if !last.is_empty() {
                *lasts.entry(last.clone()).or_default() += 1;
            }
            parts.push((*id, *live, whole, first, last));
        }
        for (id, live, whole, first, last) in parts {
            let hit = || Hit { kind: Kind::Name, record: live.then(|| id.to_owned()) };
            if live {
                for word in first.iter().chain(&last) {
                    self.name_words.entry(word.clone()).or_default().insert(id.to_owned());
                }
            }
            let mut forms = vec![];
            if whole.len() >= 2 {
                forms.push(whole.clone());
            }
            if !first.is_empty() && !last.is_empty() {
                forms.push([first.as_slice(), last.as_slice()].concat());
                forms.push([&first[..1], last.as_slice()].concat());
                forms.push([last.as_slice(), first.as_slice()].concat());
                forms.push([last.as_slice(), &first[..1]].concat());
            }
            if !last.is_empty() && lasts.get(&last) == Some(&1) {
                for title in ["mr", "mrs", "ms"] {
                    forms.push([&[title.to_owned()], last.as_slice()].concat());
                }
            }
            for form in forms {
                self.insert(form.join(" "), form.concat(), hit());
            }
        }
    }

    /// Adds a phrase of at least `least` words.
    fn phrase(&mut self, text: &str, hit: Hit, least: usize) {
        let text = folded(text);
        let all = words(&text);
        if all.len() >= least && !all.is_empty() {
            let compact = all.iter().map(|w| w.of(&text)).collect();
            self.insert(phrase_words(&text, &all).join(" "), compact, hit);
        }
    }

    /// Adds a phrase, and as written with no spaces when the tripwire looks for it.
    fn insert(&mut self, phrase: String, compact: String, hit: Hit) {
        let count = phrase.split(' ').count();
        self.longest = self.longest.max(count);
        if compact.len() >= COMPACT && count >= 2 && hit.kind.matched().is_some() {
            self.compact.push((compact, hit.kind));
        }
        self.phrases.entry(phrase).or_default().insert(hit);
    }

    fn phone(&mut self, text: &str, hit: Hit) {
        if let Some(digits) = ten_digits(&folded(text)) {
            self.phones.entry(digits).or_default().insert(hit);
        }
    }

    fn id(&mut self, text: &str, hit: Hit) {
        let id: String = folded(text).chars().filter(|c| c.is_alphanumeric()).collect();
        if id.len() >= SHORTEST_ID {
            self.longest_id = self.longest_id.max(id.len());
            self.ids.entry(id).or_default().insert(hit);
        }
    }

    /// Whether the index holds nothing.
    pub fn is_empty(&self) -> bool {
        self.phrases.is_empty()
            && self.emails.is_empty()
            && self.phones.is_empty()
            && self.ids.is_empty()
            && self.births.is_empty()
            && self.name_words.is_empty()
    }

    /// What a phrase in `phrase_words` form points at.
    pub fn phrase_hits(&self, phrase: &str) -> Option<&BTreeSet<Hit>> {
        self.phrases.get(phrase)
    }

    pub fn longest(&self) -> usize {
        self.longest
    }

    pub fn email_hits(&self, email: &str) -> Option<&BTreeSet<Hit>> {
        self.emails.get(email)
    }

    pub fn emails(&self) -> impl Iterator<Item = &str> {
        self.emails.keys().map(String::as_str)
    }

    pub fn phone_hits(&self, digits: &str) -> Option<&BTreeSet<Hit>> {
        self.phones.get(digits)
    }

    pub fn id_hits(&self, id: &str) -> Option<&BTreeSet<Hit>> {
        self.ids.get(id)
    }

    pub fn longest_id(&self) -> usize {
        self.longest_id
    }

    pub fn birth(&self, digits: &str) -> bool {
        self.births.contains(digits)
    }

    /// The tripwire kind of a phrase written with no spaces inside `run`.
    pub fn compact_in(&self, run: &str) -> Option<Kind> {
        self.compact.iter().find(|(c, _)| run.contains(c.as_str())).map(|(_, k)| *k)
    }

    /// The customers whose first or last name has this word.
    pub fn name_word(&self, word: &str) -> Option<&BTreeSet<String>> {
        self.name_words.get(word)
    }
}

/// Ten digits of a US phone number, without the leading 1.
pub fn ten_digits(text: &str) -> Option<String> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    match digits.len() {
        10 => Some(digits),
        11 if digits.starts_with('1') => Some(digits[1..].to_owned()),
        _ => None,
    }
}

/// The digit forms of an ISO birth date.
pub fn birth_forms(iso: &str) -> Vec<String> {
    let parts: Vec<&str> = iso.trim().split('-').collect();
    let [y, m, d] = parts[..] else { return vec![] };
    let (Ok(_), Ok(mn), Ok(dn)) = (y.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>()) else {
        return vec![];
    };
    if y.len() != 4 || !(1..=12).contains(&mn) || !(1..=31).contains(&dn) {
        return vec![];
    }
    let mut out = vec![format!("{y}{mn:02}{dn:02}"), format!("{mn:02}{dn:02}{y}")];
    let short = format!("{mn}{dn}{y}");
    if !out.contains(&short) {
        out.push(short);
    }
    out
}

/// Both indexes, as they were built from the vault.
#[derive(Debug, Default)]
pub struct Indexes {
    pub vault: VaultIndex,
    pub free: FreeTextIndex,
    stamp: String,
}

impl Indexes {
    pub fn read(db: &Connection) -> Result<Indexes> {
        let stamp = ai_index::stamp(db)?;
        let entries = ai_index::entries(db)?;
        let free = FreeTextIndex::new(
            entries.iter().filter(|e| e.field == Field::FreeText).map(|e| e.text.as_str()),
        );
        Ok(Indexes { vault: VaultIndex::new(&entries), free, stamp })
    }

    pub fn is_empty(&self) -> bool {
        self.vault.is_empty() && self.free.is_empty()
    }
}

/// The indexes of the open vault. Tests keep one per thread, so tests that lock a vault don't touch
/// another test's.
#[cfg(not(test))]
static HELD: std::sync::RwLock<Option<Arc<Indexes>>> = std::sync::RwLock::new(None);

#[cfg(not(test))]
fn held<T>(work: impl FnOnce(&mut Option<Arc<Indexes>>) -> T) -> T {
    work(&mut HELD.write().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
thread_local! {
    static HELD: std::cell::RefCell<Option<Arc<Indexes>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn held<T>(work: impl FnOnce(&mut Option<Arc<Indexes>>) -> T) -> T {
    HELD.with(|h| work(&mut h.borrow_mut()))
}

/// Builds both indexes from the vault and keeps them until the lock. At unlock, and when the assistant is
/// turned on.
pub fn build(db: &Connection) -> Result<Arc<Indexes>> {
    let built = Arc::new(Indexes::read(db)?);
    held(|h| *h = Some(Arc::clone(&built)));
    Ok(built)
}

/// The indexes, built again first when a record they read has changed since. The agent loop calls this
/// before it redacts a message or builds a body.
pub fn refresh(db: &Connection) -> Result<Arc<Indexes>> {
    let stamp = ai_index::stamp(db)?;
    match current() {
        Some(now) if now.stamp == stamp => Ok(now),
        _ => build(db),
    }
}

/// Drops both indexes. At lock.
pub fn forget() {
    held(|h| *h = None);
}

/// The indexes of the open vault. `None` when none were built, so nothing can be checked and nothing is
/// sent.
#[cfg(not(test))]
pub fn current() -> Option<Arc<Indexes>> {
    held(|h| h.clone())
}

/// In tests, a thread that built nothing checks against empty indexes.
#[cfg(test)]
pub fn current() -> Option<Arc<Indexes>> {
    Some(held(|h| h.clone()).unwrap_or_default())
}

#[cfg(test)]
pub fn installed() -> bool {
    held(|h| h.is_some())
}

/// Keeps these indexes for this test thread, as an unlock would.
#[cfg(test)]
pub fn install(vault: VaultIndex, free: FreeTextIndex) {
    held(|h| *h = Some(Arc::new(Indexes { vault, free, stamp: String::new() })));
}
