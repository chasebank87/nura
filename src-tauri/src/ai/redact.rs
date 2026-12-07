//! The user's typed text is egress (spec §4.6). Before a message is stored or sent, `run` applies the rules
//! in order:
//!
//! 1. SSN and MBI patterns block.
//! 2. Vault names, phones, emails, member IDs and addresses become `p_` chips, policy numbers `pol_` chips,
//!    and record names the chips of `tools.md` §12.1. In a `public_only` conversation a person blocks.
//!    2b. A message that shares an 8-word shingle with the vault's free text blocks, with no override.
//! 3. A lone word that is a client's first or last name, and isn't a common word or a place, asks.
//! 4. Phones, emails and street addresses that aren't in the vault are masked, and so are runs of 4 or
//!    more digits next to a phone or ID word.
//! 5. A ZIP becomes a `z_` chip. In a conversation about a client, ages become their band and dates
//!    `[date]`.
//! 6. In a conversation about a client, a health or Medicaid word blocks with no override. Without one, a
//!    health word or a long paste warns.
//!
//! `run` reads only the indexes. The composer shows the chips, prompts, blocks and warnings it returns, and
//! the agent loop mints a handle for each chip with `Draft::finish`, which alone makes the `UserText` a chat
//! sends.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    sync::LazyLock,
};

use serde::Serialize;

use super::{
    outbound::{Blocked, UserText},
    sent::{self, Call},
    tripwire,
    vault_index::{
        Folded, Hit, Kind, STREET_WORDS, VaultIndex, Word, common, fold, folded, joined, listed,
        phrase_words, runs, ten_digits, windows, words,
    },
    wire::{Band, Handle, Prefix},
};

/// Blocks an SSN or MBI (rule 1).
pub const IDENTIFIER: &str = "That looks like a Social Security or Medicare number. Nura won't send it.";
/// Blocks a person in a conversation for public plan data (rule 2).
pub const PUBLIC_ONLY: &str =
    "This conversation is for public plan data. Ask about a client in a new conversation.";
/// Blocks vault free text (rule 2b).
pub const NOTES: &str = "This looks like text from your notes. Nura doesn't send notes.";
/// Blocks a health detail in a conversation about a client (rule 6).
pub const HEALTH_WITH_PERSON: &str = "Nura can't send health details in a conversation about a specific \
                                      client. Start a new conversation and ask in general terms.";
/// Warns about a health word or a long paste in a conversation with no client (rule 6).
pub const HEALTH_WARNING: &str = "This message mentions health details. Nura removes the names it \
                                  recognizes, but the rest is sent as you typed it.";
/// The buttons under that warning.
pub const WARNING_BUTTONS: [&str; 2] = ["Edit", "Send"];
/// A message longer than this, in characters, warns in a conversation with no client.
pub const LONG_PASTE: usize = 500;
/// How many words a free-text shingle has.
pub const SHINGLE: usize = 8;

/// Every normalized 8-word shingle of the vault's free text: notes, coverage, reasons, titles,
/// descriptions, attendee notes, and document and folder names. Built at unlock, dropped at lock. It keeps
/// only a hash of each shingle, never the text.
#[derive(Debug, Default)]
pub struct FreeTextIndex {
    shingles: HashSet<u64>,
}

/// The hashes of a text's shingles. Words are the runs of letters and digits of the folded text, so
/// punctuation and spacing don't matter.
fn shingles(text: &str) -> Vec<u64> {
    let text = folded(text);
    let all: Vec<&str> = words(&text).iter().map(|w| w.of(&text)).collect();
    all.windows(SHINGLE)
        .map(|shingle| {
            let mut hasher = DefaultHasher::new();
            shingle.hash(&mut hasher);
            hasher.finish()
        })
        .collect()
}

impl FreeTextIndex {
    pub fn new<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        FreeTextIndex { shingles: texts.into_iter().flat_map(shingles).collect() }
    }

    /// Whether the text shares a shingle with the vault's free text.
    pub fn holds(&self, text: &str) -> bool {
        !self.shingles.is_empty() && shingles(text).iter().any(|s| self.shingles.contains(s))
    }

    pub fn is_empty(&self) -> bool {
        self.shingles.is_empty()
    }
}

/// What `run` needs to know about the conversation.
#[derive(Debug, Clone, Copy, Default)]
pub struct Chat {
    /// A handle in this conversation resolves to one customer, or a chip in this message does.
    pub has_person: bool,
    /// Opened from a comparison card, for public plan data only.
    pub public_only: bool,
}

/// Why a message can't be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Identifier,
    PublicOnly,
    Notes,
    HealthWithPerson,
}

impl Why {
    pub fn copy(self) -> &'static str {
        match self {
            Why::Identifier => IDENTIFIER,
            Why::PublicOnly => PUBLIC_ONLY,
            Why::Notes => NOTES,
            Why::HealthWithPerson => HEALTH_WITH_PERSON,
        }
    }
}

/// What the redactor made of a message.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Redaction {
    /// Nothing is stored or sent. The composer shows the copy.
    Blocked { why: Why, copy: &'static str },
    /// Ready once the user has seen the chips, answered or kept the prompts, and chosen Send on a warning.
    Ready(Draft),
}

impl Redaction {
    pub fn blocked(&self) -> Option<Why> {
        match self {
            Redaction::Blocked { why, .. } => Some(*why),
            Redaction::Ready(_) => None,
        }
    }

    pub fn draft(self) -> Option<Draft> {
        match self {
            Redaction::Ready(draft) => Some(draft),
            Redaction::Blocked { .. } => None,
        }
    }
}

/// Writes the `ai_egress` row of a block that needs one: a health detail about a client (rule 6), with
/// its kind and no text. Other blocks stay in the composer.
pub fn log(db: &impl sent::Db, call: &Call, why: Why) -> Option<i64> {
    (why == Why::HealthWithPerson).then(|| sent::block(db, call, Blocked::HealthWithPerson)).flatten()
}

/// A swap shown before sending: "Mary Lopez, sent as ⟦Mary Lopez⟧".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chip {
    /// What the user typed.
    pub typed: String,
    /// The handle prefix the chip becomes, such as `p`.
    pub kind: &'static str,
    #[serde(skip)]
    pub prefix: Prefix,
    /// The records it may stand for. More than one when two customers share the name: the user picks.
    /// For a carrier label or a venue, the text as stored; for a ZIP, its five digits.
    pub records: Vec<String>,
    pub copy: String,
}

/// A lone first or last name. The user picks the person or keeps the word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Prompt {
    pub word: String,
    /// The customers it may be.
    pub candidates: Vec<String>,
    pub copy: String,
}

/// The health or long-paste warning, with its buttons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Caution {
    pub copy: &'static str,
    pub buttons: [&'static str; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Chip(usize),
}

/// A message the redactor let through, in pieces until each chip has a handle.
#[derive(Debug, Serialize)]
pub struct Draft {
    #[serde(skip)]
    pieces: Vec<Piece>,
    pub chips: Vec<Chip>,
    pub prompts: Vec<Prompt>,
    pub warning: Option<Caution>,
    /// Whether the conversation is about a client after this message.
    pub has_person: bool,
    /// How many values of each kind were swapped or masked, for `ai_egress`. Never the values.
    #[serde(skip)]
    pub counts: BTreeMap<&'static str, u32>,
}

impl Draft {
    /// The message as it goes to the model, with each chip's handle from `mint` in a token. `mint` gets the
    /// chip and returns the handle the user picked or accepted; an error stops the message.
    pub fn finish<E>(self, mut mint: impl FnMut(&Chip) -> Result<Handle, E>) -> Result<UserText, E> {
        let mut text = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Text(t) => text.push_str(t),
                Piece::Chip(at) => text.push_str(&format!("⟦{}⟧", mint(&self.chips[*at])?)),
            }
        }
        Ok(UserText::redacted(text))
    }

    /// The message with each chip shown as what the user typed in brackets, for the composer.
    pub fn preview(&self) -> String {
        self.pieces
            .iter()
            .map(|p| match p {
                Piece::Text(t) => t.clone(),
                Piece::Chip(at) => format!("⟦{}⟧", self.chips[*at].typed),
            })
            .collect()
    }
}

/// What a span of the message becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Chip { prefix: Prefix, records: Vec<String>, count: &'static str },
    Mask { with: String, count: &'static str },
}

/// A match in folded text.
#[derive(Debug, Clone)]
struct Span {
    start: usize,
    end: usize,
    /// Earlier rules win a tie.
    rank: u8,
    act: Act,
    /// The kind of vault value, for a match from the index.
    kind: Option<Kind>,
}

fn mask(with: &str, count: &'static str) -> Act {
    Act::Mask { with: with.to_owned(), count }
}

/// What the index's hits for one match become.
fn act_of(hits: &BTreeSet<Hit>) -> (Act, Kind) {
    let people: BTreeSet<&str> =
        hits.iter().filter(|h| h.kind.person()).filter_map(|h| h.record.as_deref()).collect();
    if !people.is_empty() {
        let kind = hits.iter().find(|h| h.kind.person()).map_or(Kind::Name, |h| h.kind);
        let records = people.into_iter().map(str::to_owned).collect();
        return (Act::Chip { prefix: Prefix::Person, records, count: "person" }, kind);
    }
    // The first by kind: people, then policies, then records.
    let first = hits.iter().next().expect("a match has a hit");
    let records = || -> Vec<String> {
        let all: BTreeSet<&str> =
            hits.iter().filter(|h| h.kind == first.kind).filter_map(|h| h.record.as_deref()).collect();
        all.into_iter().map(str::to_owned).collect()
    };
    let chip = |prefix, count| Act::Chip { prefix, records: records(), count };
    let act = match first.kind {
        // A person who isn't a customer, such as an attendee nobody linked.
        Kind::Name | Kind::Attendee => mask("[name]", "name"),
        Kind::Phone => mask("[phone]", "phone"),
        Kind::Email => mask("[email]", "email"),
        Kind::Address => mask("[address]", "address"),
        Kind::MemberId => mask("[id]", "number"),
        // A policy in Trash has no handle to swap in.
        Kind::PolicyNumber if records().is_empty() => mask("[id]", "number"),
        Kind::PolicyNumber => chip(Prefix::Policy, "policy"),
        Kind::Plan => chip(Prefix::Plan, "plan"),
        Kind::PlanType => chip(Prefix::PlanType, "plan_type"),
        Kind::ActivityType => chip(Prefix::ActivityType, "activity_type"),
        Kind::Carrier => chip(Prefix::CarrierLabel, "carrier"),
        Kind::Venue => chip(Prefix::Venue, "venue"),
        Kind::Event => chip(Prefix::Event, "event"),
        Kind::Folder => chip(Prefix::Folder, "folder"),
        Kind::Document => chip(Prefix::Document, "document"),
        // A task title or a device has no chip of its own.
        Kind::BatchTask => mask("[task]", "task"),
        Kind::Device => mask("[device]", "device"),
    };
    (act, first.kind)
}

/// Words that make a nearby run of digits a phone number or an ID (rule 4).
const NUMBER_WORDS: &[&str] = &[
    "phone",
    "cell",
    "mobile",
    "tel",
    "telephone",
    "fax",
    "number",
    "id",
    "member",
    "mbi",
    "ssn",
    "policy",
    "account",
    "acct",
    "card",
];

/// Health and Medicaid terms, as folded word sequences (rule 6).
static HEALTH: LazyLock<Vec<Vec<String>>> = LazyLock::new(|| {
    listed(include_str!("health_terms.txt"))
        .map(|t| words(&t).iter().map(|w| w.of(&t).to_owned()).collect())
        .collect()
});

/// Whether the folded words hold a health or Medicaid term. The last word may be plural.
fn health(text: &str, all: &[Word]) -> bool {
    let plain: Vec<&str> = all.iter().map(|w| w.of(text)).collect();
    HEALTH.iter().any(|term| {
        plain.windows(term.len()).any(|at| {
            let last = term.len() - 1;
            at[..last] == term[..last]
                && [term[last].clone(), format!("{}s", term[last]), format!("{}es", term[last])]
                    .contains(&at[last].to_owned())
        })
    })
}

/// A chip the user already made in the composer, such as `⟦p_k3f2ab⟧`, by its range in the typed text.
struct Token {
    start: usize,
    end: usize,
    person: bool,
}

/// The chips in the typed text. Only a well-formed handle counts: other text in brackets, such as
/// `⟦Mary Lopez⟧` or `⟦513-555-0199⟧`, goes through the rules like the rest of the message.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(open) = text[from..].find('⟦').map(|i| i + from) {
        let inside = open + '⟦'.len_utf8();
        let Some(close) = text[inside..].find('⟧').map(|i| i + inside) else { break };
        let Some(prefix) = Handle::shape(&text[inside..close]) else {
            from = inside;
            continue;
        };
        let person = matches!(prefix, Prefix::Person | Prefix::Policy | Prefix::Task | Prefix::Activity);
        out.push(Token { start: open, end: close + '⟧'.len_utf8(), person });
        from = close + '⟧'.len_utf8();
    }
    out
}

/// Applies the rules of spec §4.6 to one message.
pub fn run(text: &str, vault: &VaultIndex, free: &FreeTextIndex, chat: &Chat) -> Redaction {
    let blocked = |why: Why| Redaction::Blocked { why, copy: why.copy() };
    let made = tokens(text);
    if chat.public_only && made.iter().any(|t| t.person) {
        return blocked(Why::PublicOnly);
    }
    let f = fold(text);
    // Rule 1.
    if tripwire::identifier(&f.text).is_some() {
        return blocked(Why::Identifier);
    }
    // Rule 2b, on the text as typed.
    if free.holds(text) {
        return blocked(Why::Notes);
    }
    let all = words(&f.text);
    // Rule 2, with rule 4's masks for what the index doesn't hold.
    let mut spans = vec![];
    emails(&f.text, vault, &mut spans);
    ids(&f.text, &all, vault, &mut spans);
    phones(&f.text, vault, &mut spans);
    phrases(&f.text, &all, vault, &mut spans);
    addresses(&f.text, &all, &mut spans);
    numbers(&f.text, &all, &mut spans);
    let person_here = made.iter().any(|t| t.person)
        || spans.iter().any(|s| matches!(&s.act, Act::Chip { prefix: Prefix::Person | Prefix::Policy, .. }));
    let has_person = chat.has_person || person_here;
    // Rule 5.
    zips(&f.text, &all, &mut spans);
    dates(&f.text, &all, vault, has_person, &mut spans);
    if has_person {
        ages(&f.text, &all, &mut spans);
    }
    let spans = resolve(spans, &f, &made);
    if chat.public_only {
        let person = |s: &Span| s.kind.is_some_and(Kind::person) || s.kind == Some(Kind::PolicyNumber);
        let record = |s: &Span| {
            matches!(
                s.kind,
                Some(
                    Kind::Venue
                        | Kind::Event
                        | Kind::Folder
                        | Kind::Document
                        | Kind::BatchTask
                        | Kind::Device
                )
            )
        };
        if spans.iter().any(|s| person(s) || record(s)) {
            return blocked(Why::PublicOnly);
        }
    }
    // Rule 6.
    let health = health(&f.text, &all);
    if has_person && health {
        return blocked(Why::HealthWithPerson);
    }
    let warning = (!has_person && (health || text.chars().count() > LONG_PASTE))
        .then_some(Caution { copy: HEALTH_WARNING, buttons: WARNING_BUTTONS });
    // In a conversation for public plan data, catalog names stay as typed: it takes no chips.
    let spans: Vec<Span> = spans
        .into_iter()
        .filter(|s| !(chat.public_only && matches!(s.act, Act::Chip { prefix, .. } if prefix != Prefix::Zip)))
        .collect();
    let prompts = if chat.public_only { vec![] } else { prompts(text, &f, &all, vault, &spans, &made) };
    let mut draft =
        Draft { pieces: vec![], chips: vec![], prompts, warning, has_person, counts: BTreeMap::new() };
    let mut at = 0;
    for span in spans {
        let (start, end) = f.original(span.start, span.end);
        if start < at {
            continue;
        }
        draft.pieces.push(Piece::Text(text[at..start].to_owned()));
        let typed = text[start..end].to_owned();
        match span.act {
            Act::Chip { prefix, records, count } => {
                *draft.counts.entry(count).or_default() += 1;
                draft.pieces.push(Piece::Chip(draft.chips.len()));
                let copy = format!("{typed}, sent as ⟦{typed}⟧");
                draft.chips.push(Chip { typed, kind: prefix.text(), prefix, records, copy });
            }
            Act::Mask { with, count } => {
                *draft.counts.entry(count).or_default() += 1;
                draft.pieces.push(Piece::Text(with));
            }
        }
        at = end;
    }
    draft.pieces.push(Piece::Text(text[at..].to_owned()));
    Redaction::Ready(draft)
}

/// Keeps the first of overlapping matches, the longer at one start, and drops any inside a chip the user
/// made.
fn resolve(mut spans: Vec<Span>, f: &Folded, made: &[Token]) -> Vec<Span> {
    spans.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end), s.rank));
    let mut out: Vec<Span> = vec![];
    for span in spans {
        if out.last().is_some_and(|last| span.start < last.end) {
            continue;
        }
        let (start, end) = f.original(span.start, span.end);
        if made.iter().any(|t| start < t.end && t.start < end) {
            continue;
        }
        out.push(span);
    }
    out
}

/// Emails: a vault email becomes its person's chip; any other is masked.
fn emails(text: &str, vault: &VaultIndex, out: &mut Vec<Span>) {
    let local = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    let domain = |c: char| c.is_alphanumeric() || ".-".contains(c);
    for (at, _) in text.match_indices('@') {
        let start = text[..at].char_indices().rev().take_while(|(_, c)| local(*c)).last().map(|(i, _)| i);
        let end = text[at + 1..]
            .char_indices()
            .take_while(|(_, c)| domain(*c))
            .last()
            .map(|(i, c)| at + 1 + i + c.len_utf8());
        let (Some(start), Some(mut end)) = (start, end) else { continue };
        while text[..end].ends_with('.') {
            end -= 1;
        }
        if !text[at + 1..end].contains('.') {
            continue;
        }
        let (act, kind) = match vault.email_hits(&text[start..end]) {
            Some(hits) => {
                let (act, kind) = act_of(hits);
                (act, Some(kind))
            }
            None => (mask("[email]", "email"), None),
        };
        out.push(Span { start, end, rank: 0, act, kind });
    }
}

/// Member IDs and policy numbers from the vault, written with or without separators.
fn ids(text: &str, all: &[Word], vault: &VaultIndex, out: &mut Vec<Span>) {
    if vault.longest_id() == 0 {
        return;
    }
    for (joined_text, i, j) in windows(text, all, vault.longest_id()) {
        if let Some(hits) = vault.id_hits(&joined_text) {
            let (act, kind) = act_of(hits);
            out.push(Span { start: all[i].start, end: all[j].end, rank: 1, act, kind: Some(kind) });
        }
    }
}

/// The shapes a phone number's digit groups take: (513) 555-0101, 1 513 555 0101, 5135550101, 555-0101.
const PHONE_SHAPES: &[&[usize]] = &[&[1, 3, 3, 4], &[3, 3, 4], &[11], &[10], &[3, 4]];

/// Phones: a vault phone becomes its person's chip; any other is masked.
fn phones(text: &str, vault: &VaultIndex, out: &mut Vec<Span>) {
    let digits = runs(text, |c| c.is_ascii_digit());
    let alnum_at = |i: Option<char>| i.is_some_and(char::is_alphanumeric);
    for i in 0..digits.len() {
        for shape in PHONE_SHAPES {
            let Some(group) = digits.get(i..i + shape.len()) else { continue };
            let fits = group.iter().zip(shape.iter()).all(|(w, n)| w.end - w.start == *n)
                && group.windows(2).all(|p| joined(text, p[0], p[1]));
            let (first, last) = (group[0], group[group.len() - 1]);
            if !fits
                || alnum_at(text[..first.start].chars().next_back())
                || alnum_at(text[last.end..].chars().next())
                || (shape.len() == 1 && shape[0] == 11 && !first.of(text).starts_with('1'))
            {
                continue;
            }
            let all: String = group.iter().map(|w| w.of(text)).collect();
            let mut start = first.start;
            while text[..start].ends_with(['(', '+']) {
                start -= 1;
            }
            let (act, kind) = match ten_digits(&all).and_then(|d| vault.phone_hits(&d)) {
                Some(hits) => {
                    let (act, kind) = act_of(hits);
                    (act, Some(kind))
                }
                None => (mask("[phone]", "phone"), None),
            };
            out.push(Span { start, end: last.end, rank: 2, act, kind });
            break;
        }
    }
}

/// Names, addresses and record names from the vault, longest first.
fn phrases(text: &str, all: &[Word], vault: &VaultIndex, out: &mut Vec<Span>) {
    let canon = phrase_words(text, all);
    for i in 0..all.len() {
        for n in (1..=vault.longest().min(all.len() - i)).rev() {
            if let Some(hits) = vault.phrase_hits(&canon[i..i + n].join(" ")) {
                let (act, kind) = act_of(hits);
                out.push(Span {
                    start: all[i].start,
                    end: all[i + n - 1].end,
                    rank: 3,
                    act,
                    kind: Some(kind),
                });
                break;
            }
        }
    }
}

fn digits_only(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_ascii_digit())
}

/// Street addresses that aren't in the vault: a house number, a few words, then a street word.
fn addresses(text: &str, all: &[Word], out: &mut Vec<Span>) {
    let canon = phrase_words(text, all);
    for i in 0..all.len() {
        let number = all[i].of(text);
        if !digits_only(number) || number.len() > 6 {
            continue;
        }
        if let Some(j) = (i + 2..all.len().min(i + 7)).find(|j| STREET_WORDS.contains(&canon[*j])) {
            out.push(Span {
                start: all[i].start,
                end: all[j].end,
                rank: 4,
                act: mask("[address]", "address"),
                kind: None,
            });
        }
    }
}

/// Runs of 4 or more digits within three words of a phone or ID word.
fn numbers(text: &str, all: &[Word], out: &mut Vec<Span>) {
    for (i, w) in all.iter().enumerate() {
        let word = w.of(text);
        if !digits_only(word) || word.len() < 4 {
            continue;
        }
        let near = all[i.saturating_sub(3)..(i + 4).min(all.len())]
            .iter()
            .any(|n| NUMBER_WORDS.contains(&n.of(text)));
        if near {
            out.push(Span {
                start: w.start,
                end: w.end,
                rank: 5,
                act: mask("[number]", "number"),
                kind: None,
            });
        }
    }
}

/// Five-digit ZIPs, with a +4 when there is one. Each becomes a `z_` chip; the model never sees the digits.
fn zips(text: &str, all: &[Word], out: &mut Vec<Span>) {
    for (i, w) in all.iter().enumerate() {
        let word = w.of(text);
        if !digits_only(word) || word.len() != 5 {
            continue;
        }
        let mut end = w.end;
        if let Some(next) = all.get(i + 1)
            && &text[w.end..next.start] == "-"
            && digits_only(next.of(text))
            && next.end - next.start == 4
        {
            end = next.end;
        }
        let act = Act::Chip { prefix: Prefix::Zip, records: vec![word.to_owned()], count: "zip" };
        out.push(Span { start: w.start, end, rank: 6, act, kind: None });
    }
}

const MONTHS: &[&str] = &[
    "january",
    "jan",
    "february",
    "feb",
    "march",
    "mar",
    "april",
    "apr",
    "may",
    "june",
    "jun",
    "july",
    "jul",
    "august",
    "aug",
    "september",
    "sep",
    "sept",
    "october",
    "oct",
    "november",
    "nov",
    "december",
    "dec",
];

/// A day of the month as written: 3, 03, 3rd, 21st.
fn day_word(word: &str) -> bool {
    let number: String = word.chars().take_while(char::is_ascii_digit).collect();
    let rest = &word[number.len()..];
    ["", "st", "nd", "rd", "th"].contains(&rest) && number.parse::<u32>().is_ok_and(|d| (1..=31).contains(&d))
}

/// Dates. A vault birth date is masked in any conversation; in one about a client, every date is.
fn dates(text: &str, all: &[Word], vault: &VaultIndex, has_person: bool, out: &mut Vec<Span>) {
    let numbers = runs(text, |c| c.is_ascii_digit());
    for i in 0..numbers.len() {
        for n in [3, 2] {
            let Some(group) = numbers.get(i..i + n) else { continue };
            let seps_ok = group.windows(2).all(|p| ["-", "/", "."].contains(&&text[p[0].end..p[1].start]));
            if !seps_ok {
                continue;
            }
            let parts: Vec<&str> = group.iter().map(|w| w.of(text)).collect();
            let value = |s: &str| s.parse::<u32>().unwrap_or(0);
            let short = |s: &str| (1..=2).contains(&s.len());
            let month_day = |m: &str, d: &str| {
                short(m) && short(d) && (1..=12).contains(&value(m)) && (1..=31).contains(&value(d))
            };
            let date = match parts[..] {
                [y, m, d] => {
                    (y.len() == 4 && month_day(m, d)) || (month_day(y, m) && [2, 4].contains(&d.len()))
                }
                [m, d] => month_day(m, d) && &text[group[0].end..group[1].start] == "/",
                _ => false,
            };
            if !date {
                continue;
            }
            let digits: String = parts.concat();
            let theirs = vault.birth(&digits);
            if theirs || has_person {
                let (start, end) = (group[0].start, group[n - 1].end);
                out.push(Span { start, end, rank: 7, act: mask("[date]", "date"), kind: None });
            }
            break;
        }
    }
    if !has_person {
        return;
    }
    let plain: Vec<&str> = all.iter().map(|w| w.of(text)).collect();
    for i in 0..plain.len() {
        let year = |at: usize| plain.get(at).is_some_and(|w| w.len() == 4 && digits_only(w));
        let Some(next) = plain.get(i + 1) else { continue };
        // "March 3" or "3 March".
        let month_day = MONTHS.contains(&plain[i]) && day_word(next);
        if !month_day && !(day_word(plain[i]) && MONTHS.contains(next)) {
            continue;
        }
        let (first, mut last) = (i, i + 1);
        if year(last + 1) {
            last += 1;
        }
        out.push(Span {
            start: all[first].start,
            end: all[last].end,
            rank: 7,
            act: mask("[date]", "date"),
            kind: None,
        });
    }
}

/// An age band as the user reads it.
fn band_text(band: Band) -> &'static str {
    match band {
        Band::Under65 => "under 65",
        Band::From65To69 => "65-69",
        Band::From70To74 => "70-74",
        Band::From75To79 => "75-79",
        Band::From80To84 => "80-84",
        Band::From85To89 => "85-89",
        Band::From90 => "90+",
    }
}

fn band(age: u32) -> Band {
    match age {
        0..=64 => Band::Under65,
        65..=69 => Band::From65To69,
        70..=74 => Band::From70To74,
        75..=79 => Band::From75To79,
        80..=84 => Band::From80To84,
        85..=89 => Band::From85To89,
        _ => Band::From90,
    }
}

/// Age phrases, in a conversation about a client: "72 years old", "72-year-old", "aged 72", "turning 72".
fn ages(text: &str, all: &[Word], out: &mut Vec<Span>) {
    let plain: Vec<&str> = all.iter().map(|w| w.of(text)).collect();
    let age = |w: &str| {
        (digits_only(w) && w.len() <= 3).then(|| w.parse::<u32>().ok()).flatten().filter(|a| *a <= 120)
    };
    for i in 0..plain.len() {
        let found = if let Some(a) = age(plain[i]) {
            match plain.get(i + 1..) {
                Some([unit, "old", ..]) if ["years", "year", "yrs", "yr"].contains(unit) => {
                    Some((a, i, i + 2))
                }
                Some(["yo", ..]) => Some((a, i, i + 1)),
                _ => None,
            }
        } else if ["aged", "age", "turning", "turns", "turned"].contains(&plain[i]) {
            plain.get(i + 1).and_then(|w| age(w)).map(|a| (a, i, i + 1))
        } else {
            None
        };
        if let Some((a, first, last)) = found {
            let with = format!("[age {}]", band_text(band(a)));
            out.push(Span {
                start: all[first].start,
                end: all[last].end,
                rank: 8,
                act: mask(&with, "age"),
                kind: None,
            });
        }
    }
}

/// Rule 3: a lone word that is a client's first or last name and isn't a common word or a place.
fn prompts(
    text: &str,
    f: &Folded,
    all: &[Word],
    vault: &VaultIndex,
    spans: &[Span],
    made: &[Token],
) -> Vec<Prompt> {
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for w in all {
        let word = w.of(&f.text);
        if common(word) || spans.iter().any(|s| w.start < s.end && s.start < w.end) || !seen.insert(word) {
            continue;
        }
        let (start, end) = f.original(w.start, w.end);
        if made.iter().any(|t| start < t.end && t.start < end) {
            continue;
        }
        if let Some(people) = vault.name_word(word) {
            let typed = &text[start..end];
            out.push(Prompt {
                word: typed.to_owned(),
                candidates: people.iter().cloned().collect(),
                copy: format!("'{typed}' may be a client. Pick them to send a handle, or keep the word."),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests;
