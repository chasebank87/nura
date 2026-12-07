//! The tripwire on seeded leaks of each kind, written plain, JSON-escaped, in NFD, with zero-width
//! characters and spaced out. Synthetic names and numbers only; phones are 555-01xx.

use serde_json::json;
use unicode_normalization::UnicodeNormalization;

use super::*;
use crate::ai::{
    outbound::{Blocked, CallId, Conversation, Outbound, Part, Request, Sent, ToolSet},
    vault_index::{self, Indexes},
    wire::{Public, sanitize},
};
use crate::records::ai_index::{Entry, Field};

const NOTE: &str = "Prefers morning calls because she watches her grandson every afternoon after school.";

fn entries() -> Vec<Entry> {
    use Field::*;
    let e = |field, record: Option<&str>, text: &str| Entry {
        field,
        record: record.map(str::to_owned),
        live: true,
        text: text.to_owned(),
    };
    vec![
        e(Name, Some("c-mary"), "Mary Lopez"),
        e(First, Some("c-mary"), "Mary"),
        e(Last, Some("c-mary"), "Lopez"),
        e(Name, Some("c-jose"), "José Núñez"),
        e(Phone, Some("c-mary"), "(212) 555-0142"),
        e(Email, Some("c-mary"), "Mary.Lopez@Example.com"),
        e(MemberId, Some("c-mary"), "ZX9876543"),
        e(BirthDate, Some("c-mary"), "1958-04-12"),
        e(Address, Some("c-mary"), "12 Elm Street, Springfield, OH 45000"),
        e(PolicyNumber, Some("pol-1"), "PN-445566"),
        e(Event, Some("ev-1"), "Spring Kickoff Brunch"),
        e(Plan, Some("plan-1"), "Synthetic Gold Plus"),
        e(Carrier, None, "Synthetic Health"),
        e(FreeText, Some("c-mary"), NOTE),
    ]
}

fn indexes() -> (VaultIndex, FreeTextIndex) {
    let all = entries();
    let free = FreeTextIndex::new(all.iter().filter(|e| e.field == Field::FreeText).map(|e| e.text.as_str()));
    (VaultIndex::new(&all), free)
}

/// One leak of each kind, and what the tripwire reports for it.
const LEAKS: &[(&str, Match)] = &[
    ("Mary Lopez", Match::Name),
    ("Lopez, Mary", Match::Name),
    ("José Núñez", Match::Name),
    ("mary.lopez@example.com", Match::Email),
    ("(212) 555-0142", Match::Phone),
    ("1958-04-12", Match::BirthDate),
    ("04/12/1958", Match::BirthDate),
    ("12 Elm Street", Match::Address),
    ("ZX9876543", Match::MemberId),
    ("PN-445566", Match::PolicyNumber),
    ("Spring Kickoff Brunch", Match::RecordName),
    ("123-45-6789", Match::Ssn),
    ("1EG4-TE5-MK73", Match::Mbi),
    ("she watches her grandson every afternoon after school", Match::FreeText),
];

/// The variants each leak is written in, as JSON string literals.
fn variants(leak: &str) -> Vec<(&'static str, String)> {
    let literal = |text: &str| serde_json::to_string(text).unwrap();
    let escaped: String = leak.encode_utf16().map(|u| format!("\\u{u:04x}")).collect();
    let nfd: String = leak.nfd().collect();
    let zero_width: String = leak.chars().flat_map(|c| [c, '\u{200B}']).collect();
    // A letter at a time, or for free text, words split by runs of spaces and line breaks.
    let spaced: String = if leak.split(' ').count() >= 8 {
        leak.split(' ').collect::<Vec<_>>().join("  \n ")
    } else {
        leak.chars().filter(|c| *c != ' ').flat_map(|c| [c, ' ']).collect()
    };
    vec![
        ("plain", literal(leak)),
        ("escaped", format!("\"{escaped}\"")),
        ("nfd", literal(&nfd)),
        ("zero-width", literal(&zero_width)),
        ("spaced", literal(&spaced)),
        ("in a sentence", literal(&format!("Earlier you said {leak} was fine."))),
    ]
}

#[test]
fn every_kind_of_leak_blocks_in_every_variant() {
    let (vault, free) = indexes();
    for (leak, kind) in LEAKS {
        for (how, string) in variants(leak) {
            let body = format!(
                r#"{{"kind":"chat","conversation":{{"parts":[{{"part":"user","text":{string}}}]}}}}"#
            );
            assert_eq!(scan(body.as_bytes(), &vault, &free), Err(Scan::Hit(*kind)), "{leak} {how}: {body}");
        }
    }
}

#[test]
fn fullwidth_digits_and_a_leading_one_still_match() {
    let (vault, free) = indexes();
    for text in ["２１２５５５０１４２", "+1 212 555 0142", "tel:2125550142"] {
        assert_eq!(check(text, &vault, &free), Some(Match::Phone), "{text}");
    }
}

#[test]
fn keys_and_numbers_are_skipped() {
    let (vault, free) = indexes();
    let body = json!({ "Mary Lopez": 2125550142_u64, "n": 19580412, "list": [2125550142_u64] });
    assert_eq!(scan(&serde_json::to_vec(&body).unwrap(), &vault, &free), Ok(()));
}

#[test]
fn clean_text_and_catalog_names_pass() {
    let (vault, free) = indexes();
    for text in [
        "How many clients turn 65 next month?",
        "⟦p_k3f2ab⟧ wants low MOOP and dental",
        "Synthetic Gold Plus (HMO) from Synthetic Health",
        "Plans in Hamilton County for 2027 under $20",
        "Mary may call",
        "Prefers morning calls because she watches her",
        "H1234-001-0",
        "[phone] [email] [address] [date]",
    ] {
        assert_eq!(check(text, &vault, &free), None, "{text}");
    }
    assert_eq!(scan(b"not json", &vault, &free), Err(Scan::Unreadable));
}

#[test]
fn mbi_follows_the_cms_format() {
    assert!(mbi("1eg4te5mk73"));
    for wrong in ["0eg4te5mk73", "1sg4te5mk73", "10g4te5mk73", "1eg4te5mk7", "1eg4te5mk7a", "1eg43e5mk73"] {
        assert!(!mbi(wrong), "{wrong}");
    }
    // Position 3 and 6 may be letters or digits.
    assert!(mbi("1e94t95mk73"));
}

fn chat_with(part: Part) -> Conversation {
    let mut chat = Conversation::default();
    chat.push(part);
    chat
}

#[test]
fn a_note_shingle_in_a_tool_results_reftext_blocks_the_request() {
    let (vault, free) = indexes();
    vault_index::install(vault, free);
    let summary = sanitize(Public::NewsSummary, &format!("Local news: {NOTE}"));
    let chat = chat_with(Part::Result { id: CallId::new(), tool: "market_news", result: Sent::of(&summary) });
    let blocked = Outbound::build(Request::Chat(&chat), &ToolSet::default()).unwrap_err();
    assert_eq!(blocked, Blocked::Tripwire(Match::FreeText));
    assert_eq!(blocked.code(), "tripwire_free_text");
    // Seven words of it don't.
    let short = sanitize(Public::NewsSummary, "Prefers morning calls because she watches her");
    let chat = chat_with(Part::Result { id: CallId::new(), tool: "market_news", result: Sent::of(&short) });
    assert!(Outbound::build(Request::Chat(&chat), &ToolSet::default()).is_ok());
    crate::ai::locked();
}

#[test]
fn a_name_from_a_public_source_blocks_and_keeps_only_the_kind() {
    let (vault, free) = indexes();
    vault_index::install(vault, free);
    let name = sanitize(Public::Name, "Mary\u{200B} Lopez");
    let chat = chat_with(Part::Result { id: CallId::new(), tool: "plans_in_area", result: Sent::of(&name) });
    let blocked = Outbound::build(Request::Chat(&chat), &ToolSet::default()).unwrap_err();
    assert_eq!(blocked, Blocked::Tripwire(Match::Name));
    // What is stored is the fixed code, never the value.
    assert_eq!(blocked.code(), "tripwire_name");
    assert!(!format!("{blocked:?}").to_lowercase().contains("lopez"));
    crate::ai::locked();
}

#[test]
fn the_indexes_are_empty_after_lock() {
    let mut db = crate::vault::db::memory();
    let batch = crate::records::Batch::begin(&mut db, "Test").unwrap();
    batch.create("customer", crate::row! { "name" => "Mary Lopez", "notes" => NOTE }).unwrap();
    batch.commit(None).unwrap();
    let built = vault_index::build(&db).unwrap();
    assert!(!built.vault.is_empty() && !built.free.is_empty());
    assert!(vault_index::installed());
    crate::ai::locked();
    assert!(!vault_index::installed());
    let now: std::sync::Arc<Indexes> = vault_index::current().unwrap();
    assert!(now.vault.is_empty() && now.free.is_empty());
    // A body that held her name is let through once nothing is held, in tests only; the app refuses to
    // build any body without indexes (`Blocked::Unindexed`).
    assert_eq!(Blocked::Unindexed.code(), "unindexed");
}

#[test]
fn a_customer_in_trash_still_blocks() {
    let mut db = crate::vault::db::memory();
    let batch = crate::records::Batch::begin(&mut db, "Test").unwrap();
    let gale = batch.create("customer", crate::row! { "name" => "Gale Rivers", "notes" => NOTE }).unwrap();
    batch.commit(None).unwrap();
    let batch = crate::records::Batch::begin(&mut db, "Trash").unwrap();
    batch.trash("customer", &gale).unwrap();
    batch.commit(None).unwrap();
    let built = vault_index::build(&db).unwrap();
    assert_eq!(check("Gale Rivers", &built.vault, &built.free), Some(Match::Name));
    assert_eq!(check(NOTE, &built.vault, &built.free), Some(Match::FreeText));
    crate::ai::locked();
}

#[test]
fn refresh_builds_again_when_a_record_changes() {
    let mut db = crate::vault::db::memory();
    let first = vault_index::build(&db).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &vault_index::refresh(&db).unwrap()));
    let batch = crate::records::Batch::begin(&mut db, "Test").unwrap();
    batch.create("customer", crate::row! { "name" => "Mary Lopez" }).unwrap();
    batch.commit(None).unwrap();
    let again = vault_index::refresh(&db).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &again));
    assert_eq!(check("Mary Lopez", &again.vault, &again.free), Some(Match::Name));
    crate::ai::locked();
}
