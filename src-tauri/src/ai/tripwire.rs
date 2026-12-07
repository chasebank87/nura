//! The last check on a finished request body (spec §4.8). It parses the JSON and walks every string value;
//! keys and numbers are fixed by the schema and skipped. Each string is folded (NFKC, case folding, zero-width
//! and bidi characters removed), then:
//!
//! - names, emails, addresses and record names are matched on the folded words, and on text spelled out a
//!   letter at a time;
//! - phones and birth dates on its digits, with separators ignored;
//! - member IDs and policy numbers on its letters and digits, with separators ignored;
//! - SSN and MBI on generic patterns, the only ones. There is no generic date pattern;
//! - its 8-word shingles against the vault's free text.
//!
//! Any hit blocks the request. Only the kind of match is kept, never the value. `Outbound::build` runs it
//! last, and phase 5 runs it on MCP results too.

use serde_json::Value;

use super::{
    outbound::Match,
    redact::FreeTextIndex,
    vault_index::{VaultIndex, Word, fold, phrase_words, runs, ten_digits, windows, words},
};

/// Letters an MBI never uses.
fn mbi_letter(c: char) -> bool {
    c.is_ascii_lowercase() && !"sloibz".contains(c)
}

/// The 11 characters of a Medicare Beneficiary Identifier, by the CMS format: positions 1, 4, 7, 10 and 11
/// are digits (1 is never 0), 2, 5, 8 and 9 are letters, and 3 and 6 are either. S, L, O, I, B and Z
/// aren't used. Folded text is lower case.
pub fn mbi(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    let digit = |c: char| c.is_ascii_digit();
    c.len() == 11
        && matches!(c[0], '1'..='9')
        && mbi_letter(c[1])
        && (mbi_letter(c[2]) || digit(c[2]))
        && digit(c[3])
        && mbi_letter(c[4])
        && (mbi_letter(c[5]) || digit(c[5]))
        && digit(c[6])
        && mbi_letter(c[7])
        && mbi_letter(c[8])
        && digit(c[9])
        && digit(c[10])
}

/// Nine digits that can be a Social Security number: area not 000, 666 or 900 to 999, group not 00,
/// serial not 0000.
fn ssn(digits: &str) -> bool {
    if digits.len() != 9 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let (area, group, serial) = (&digits[..3], &digits[3..5], &digits[5..]);
    area != "000" && area != "666" && !area.starts_with('9') && group != "00" && serial != "0000"
}

/// An SSN or MBI in folded text. An SSN is nine digits written as 123-45-6789, 123 45 6789, 123456789 or
/// a digit at a time; an MBI is 11 characters with or without separators.
pub fn identifier(text: &str) -> Option<Match> {
    let digits = runs(text, |c| c.is_ascii_digit());
    for (all, i, j) in windows(text, &digits, 9) {
        let lens: Vec<usize> = digits[i..=j].iter().map(|w| w.end - w.start).collect();
        let shaped = lens == [9] || lens == [3, 2, 4] || lens.iter().all(|n| *n == 1);
        let alone = (i == 0 || !super::vault_index::joined(text, digits[i - 1], digits[i]))
            && digits.get(j + 1).is_none_or(|next| !super::vault_index::joined(text, digits[j], *next));
        let bounded = !text[..digits[i].start].chars().next_back().is_some_and(char::is_alphanumeric)
            && !text[digits[j].end..].chars().next().is_some_and(char::is_alphanumeric);
        if all.len() == 9 && shaped && alone && bounded && ssn(&all) {
            return Some(Match::Ssn);
        }
    }
    let alnum = words(text);
    if windows(text, &alnum, 11).iter().any(|(all, _, _)| mbi(all)) {
        return Some(Match::Mbi);
    }
    None
}

/// Joins runs of single letters or digits, as in "M a r y L o p e z", into one run each.
fn spelled(text: &str, all: &[Word]) -> Vec<String> {
    let mut out = vec![];
    let mut run = String::new();
    let mut count = 0;
    for w in all {
        let word = w.of(text);
        if word.chars().count() == 1 {
            run.push_str(word);
            count += 1;
            continue;
        }
        if count >= 3 {
            out.push(std::mem::take(&mut run));
        }
        run.clear();
        count = 0;
    }
    if count >= 3 {
        out.push(run);
    }
    out
}

/// What one string value holds, if anything.
pub fn check(value: &str, vault: &VaultIndex, free: &FreeTextIndex) -> Option<Match> {
    let f = fold(value);
    let text = f.text.as_str();
    if let Some(found) = identifier(text) {
        return Some(found);
    }
    // Emails, with any spaces taken out.
    let squeezed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if vault.emails().any(|e| squeezed.contains(e)) {
        return Some(Match::Email);
    }
    let all = words(text);
    // Names, addresses and record names.
    let canon = phrase_words(text, &all);
    for i in 0..all.len() {
        for n in 1..=vault.longest().min(all.len() - i) {
            let hit = vault
                .phrase_hits(&canon[i..i + n].join(" "))
                .and_then(|hits| hits.iter().find_map(|h| h.kind.matched()));
            if hit.is_some() {
                return hit;
            }
        }
    }
    for run in spelled(text, &all) {
        if let Some(kind) = vault.compact_in(&run) {
            return kind.matched();
        }
    }
    // Phones and birth dates, on the digits.
    let digits = runs(text, |c| c.is_ascii_digit());
    for (all, _, _) in windows(text, &digits, 11) {
        if ten_digits(&all).is_some_and(|d| vault.phone_hits(&d).is_some()) {
            return Some(Match::Phone);
        }
        if vault.birth(&all) {
            return Some(Match::BirthDate);
        }
    }
    // Member IDs and policy numbers, on the letters and digits.
    for (all, _, _) in windows(text, &all, vault.longest_id()) {
        if let Some(hits) = vault.id_hits(&all) {
            return hits.iter().find_map(|h| h.kind.matched());
        }
    }
    free.holds(value).then_some(Match::FreeText)
}

fn walk(value: &Value, vault: &VaultIndex, free: &FreeTextIndex) -> Option<Match> {
    match value {
        Value::String(s) => check(s, vault, free),
        Value::Array(all) => all.iter().find_map(|v| walk(v, vault, free)),
        Value::Object(map) => map.values().find_map(|v| walk(v, vault, free)),
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    }
}

/// Scans a finished body. `Err` holds the kind of the first hit. A body that isn't JSON can't be walked, so
/// it is refused.
pub fn scan(bytes: &[u8], vault: &VaultIndex, free: &FreeTextIndex) -> Result<(), Scan> {
    let body: Value = serde_json::from_slice(bytes).map_err(|_| Scan::Unreadable)?;
    match walk(&body, vault, free) {
        Some(found) => Err(Scan::Hit(found)),
        None => Ok(()),
    }
}

/// Why a scan refused a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    Hit(Match),
    Unreadable,
}

#[cfg(test)]
mod tests;
