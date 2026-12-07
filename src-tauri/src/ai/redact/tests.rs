//! The redactor's rules on a synthetic vault (spec §12.3, red-team cases 7, 8, 9, 22 and 23). Synthetic
//! names and numbers only; phones are 555-01xx.

use std::{collections::BTreeMap, sync::Mutex};

use chrono::NaiveDate;
use rusqlite::Connection;

use super::*;
use crate::{
    ai::{
        budget::Ask,
        sent::{Call, Db},
        vault_index::{self, Indexes},
    },
    records::{
        Batch, Row,
        ai_index::{Entry, Field},
        ai_sent,
    },
    row,
    vault::db::memory,
};

/// A clause from Mary's notes, more than 8 words long.
const NOTE: &str = "Prefers morning calls because she watches her grandson every afternoon after school.";

fn entry(field: Field, record: Option<&str>, text: &str) -> Entry {
    Entry { field, record: record.map(str::to_owned), live: true, text: text.to_owned() }
}

/// A value of a record in Trash.
fn trashed(field: Field, record: &str, text: &str) -> Entry {
    Entry { live: false, ..entry(field, Some(record), text) }
}

fn entries() -> Vec<Entry> {
    use Field::*;
    let c = |id: &'static str| Some(id);
    vec![
        entry(Name, c("c-mary"), "Mary Lopez"),
        entry(First, c("c-mary"), "Mary"),
        entry(Last, c("c-mary"), "Lopez"),
        entry(Phone, c("c-mary"), "(212) 555-0142"),
        entry(Email, c("c-mary"), "Mary.Lopez@Example.com"),
        entry(MemberId, c("c-mary"), "ZX9876543"),
        entry(BirthDate, c("c-mary"), "1958-04-12"),
        entry(Address, c("c-mary"), "12 Elm Street, Springfield, OH 45000"),
        entry(FreeText, c("c-mary"), NOTE),
        entry(Name, c("c-may"), "May Hamilton"),
        entry(First, c("c-may"), "May"),
        entry(Last, c("c-may"), "Hamilton"),
        entry(Name, c("c-ana"), "Ana Lincoln"),
        entry(First, c("c-ana"), "Ana"),
        entry(Last, c("c-ana"), "Lincoln"),
        entry(Name, c("c-mk"), "Mary-Kate O'Neil-Smith"),
        entry(First, c("c-mk"), "Mary-Kate"),
        entry(Last, c("c-mk"), "O'Neil-Smith"),
        entry(Name, c("c-jose"), "José Núñez"),
        entry(First, c("c-jose"), "José"),
        entry(Last, c("c-jose"), "Núñez"),
        entry(Name, c("c-walt"), "Walt Finch"),
        entry(Attendee, c("c-walt"), "Walter Finch"),
        entry(Attendee, None, "Olive Stone"),
        entry(Phone, None, "(212) 555-0177"),
        entry(PolicyNumber, c("pol-1"), "PN-445566"),
        entry(Plan, c("plan-1"), "Synthetic Gold Plus"),
        entry(PlanType, c("pt-advantage"), "Medicare Advantage"),
        entry(ActivityType, c("at-call"), "Call"),
        entry(Event, c("ev-1"), "Spring Kickoff Brunch"),
        entry(Venue, None, "Elmwood Library Hall"),
        entry(Folder, c("fo-1"), "Lopez paperwork"),
        entry(BatchTask, c("t-1"), "Send birthday postcards"),
        entry(Device, None, "Front desk tablet"),
        trashed(Name, "c-gale", "Gale Rivers"),
        trashed(First, "c-gale", "Gale"),
        trashed(Last, "c-gale", "Rivers"),
        trashed(Phone, "c-gale", "(212) 555-0166"),
        trashed(PolicyNumber, "pol-gone", "PN-778899"),
    ]
}

fn indexes() -> (VaultIndex, FreeTextIndex) {
    let all = entries();
    let free = FreeTextIndex::new(all.iter().filter(|e| e.field == Field::FreeText).map(|e| e.text.as_str()));
    (VaultIndex::new(&all), free)
}

fn chat(has_person: bool, public_only: bool) -> Chat {
    Chat { has_person, public_only }
}

fn redact(text: &str, chat: Chat) -> Redaction {
    let (vault, free) = indexes();
    run(text, &vault, &free, &chat)
}

fn ready(text: &str, chat: Chat) -> Draft {
    match redact(text, chat) {
        Redaction::Ready(draft) => draft,
        Redaction::Blocked { why, .. } => panic!("{text:?} was blocked: {why:?}"),
    }
}

fn why(text: &str, chat: Chat) -> Option<Why> {
    redact(text, chat).blocked()
}

fn plain() -> Chat {
    chat(false, false)
}

/// The chips' prefixes and records.
fn chips(draft: &Draft) -> Vec<(&'static str, Vec<&str>)> {
    draft.chips.iter().map(|c| (c.kind, c.records.iter().map(String::as_str).collect())).collect()
}

fn person(id: &str) -> (&'static str, Vec<&str>) {
    ("p", vec![id])
}

#[test]
fn may_hamilton_and_lincoln_are_words_and_places() {
    let draft = ready("What plans are in Hamilton County and Lincoln County for May?", plain());
    assert!(draft.chips.is_empty());
    assert!(draft.prompts.is_empty(), "{:?}", draft.prompts);
    assert_eq!(draft.preview(), "What plans are in Hamilton County and Lincoln County for May?");
    // The whole name is still a client.
    let draft = ready("May Hamilton called about Ana Lincoln.", plain());
    assert_eq!(chips(&draft), [person("c-may"), person("c-ana")]);
    assert_eq!(draft.preview(), "⟦May Hamilton⟧ called about ⟦Ana Lincoln⟧.");
    assert_eq!(draft.chips[0].copy, "May Hamilton, sent as ⟦May Hamilton⟧");
}

#[test]
fn last_first_and_titles_swap() {
    let draft = ready("Lopez, Mary asked again. Mr. Lopez too.", plain());
    assert_eq!(chips(&draft), [person("c-mary"), person("c-mary")]);
    assert_eq!(draft.preview(), "⟦Lopez, Mary⟧ asked again. ⟦Mr. Lopez⟧ too.");
}

#[test]
fn attendee_names_swap_or_are_masked() {
    let draft = ready("Walter Finch came with Olive Stone.", plain());
    assert_eq!(chips(&draft), [person("c-walt")]);
    assert_eq!(draft.preview(), "⟦Walter Finch⟧ came with [name].");
}

#[test]
fn a_bare_first_name_prompts_and_does_not_block() {
    let draft = ready("Did Mary call back?", plain());
    assert!(draft.chips.is_empty());
    assert_eq!(draft.prompts.len(), 1);
    assert_eq!(draft.prompts[0].word, "Mary");
    assert_eq!(draft.prompts[0].candidates, ["c-mary", "c-mk"]);
    assert_eq!(
        draft.prompts[0].copy,
        "'Mary' may be a client. Pick them to send a handle, or keep the word."
    );
    assert_eq!(draft.preview(), "Did Mary call back?");
    // A last name alone prompts too; a common word that is also a name doesn't.
    assert_eq!(ready("Lopez", plain()).prompts.len(), 1);
    assert!(ready("I may call in March.", plain()).prompts.is_empty());
}

#[test]
fn hyphenated_and_accented_names_swap() {
    for typed in ["Mary-Kate O'Neil-Smith", "mary kate oneil smith", "MARY-KATE O’NEIL-SMITH"] {
        let draft = ready(&format!("Call {typed} today"), plain());
        let want = if typed == "mary kate oneil smith" { vec![] } else { vec![person("c-mk")] };
        assert_eq!(chips(&draft), want, "{typed}");
    }
    let nfd = "Jose\u{301} Nu\u{303}n\u{303}ez";
    for typed in ["José Núñez", "Jose Nunez", nfd, "JOSÉ NÚÑEZ"] {
        let draft = ready(&format!("Is {typed} on a plan?"), plain());
        assert_eq!(chips(&draft), [person("c-jose")], "{typed}");
        assert_eq!(draft.chips[0].typed, typed);
    }
}

#[test]
fn phones_swap_mask_or_mask_fragments() {
    for typed in ["(212) 555-0142", "212.555.0142", "+1 212 555 0142", "2125550142", "212-555-0142"] {
        let draft = ready(&format!("Who is {typed}?"), plain());
        assert_eq!(chips(&draft), [person("c-mary")], "{typed}");
        assert_eq!(draft.preview(), format!("Who is ⟦{typed}⟧?"));
    }
    assert_eq!(ready("Call (212) 555-0199 or 555-0188.", plain()).preview(), "Call [phone] or [phone].");
    // An attendee's phone with no client is masked.
    assert_eq!(ready("Who is 212-555-0177?", plain()).preview(), "Who is [phone]?");
    // Four digits next to a phone word.
    assert_eq!(ready("Her phone ends in 0142.", plain()).preview(), "Her phone ends in [number].");
    assert_eq!(ready("member id 4455 please", plain()).preview(), "member id [number] please");
    // Away from such a word, a year stays.
    assert_eq!(ready("Plans for 2027", plain()).preview(), "Plans for 2027");
}

#[test]
fn emails_match_in_any_case() {
    let draft = ready("Email MARY.LOPEZ@EXAMPLE.COM today.", plain());
    assert_eq!(chips(&draft), [person("c-mary")]);
    assert_eq!(draft.preview(), "Email ⟦MARY.LOPEZ@EXAMPLE.COM⟧ today.");
    assert_eq!(ready("Write to someone@else.org.", plain()).preview(), "Write to [email].");
}

#[test]
fn ids_policy_numbers_and_addresses() {
    let draft = ready("Member ZX9876543, policy PN-445566, at 12 Elm St.", plain());
    assert_eq!(chips(&draft), [person("c-mary"), ("pol", vec!["pol-1"]), person("c-mary")]);
    assert_eq!(ready("She moved to 400 Oak Hill Road.", plain()).preview(), "She moved to [address].");
}

#[test]
fn record_names_become_chips() {
    let draft = ready(
        "Did Synthetic Gold Plus sell at the Spring Kickoff Brunch in Elmwood Library Hall? Check Lopez paperwork.",
        plain(),
    );
    assert_eq!(
        chips(&draft),
        [
            ("pl", vec!["plan-1"]),
            ("e", vec!["ev-1"]),
            ("vn", vec!["Elmwood Library Hall"]),
            ("fo", vec!["fo-1"]),
        ]
    );
    // Names made only of common words are left as typed.
    let draft = ready("How many Medicare Advantage calls?", plain());
    assert!(draft.chips.is_empty());
    assert_eq!(
        ready("Send birthday postcards from the front desk tablet", plain()).preview(),
        "[task] from the [device]"
    );
}

#[test]
fn ssn_with_and_without_dashes_and_mbi_block() {
    for typed in ["123-45-6789", "123456789", "123 45 6789", "SSN 123-45-6789."] {
        assert_eq!(why(&format!("Her number is {typed}"), plain()), Some(Why::Identifier), "{typed}");
    }
    for typed in ["1EG4-TE5-MK73", "1EG4TE5MK73", "1eg4 te5 mk73"] {
        assert_eq!(why(&format!("MBI {typed}"), plain()), Some(Why::Identifier), "{typed}");
    }
    assert_eq!(redact("x", plain()).blocked(), None);
    assert_eq!(IDENTIFIER, "That looks like a Social Security or Medicare number. Nura won't send it.");
    // Not an MBI: S isn't used, and position 1 is never 0.
    for typed in ["1SG4TE5MK73", "0EG4TE5MK73"] {
        assert_eq!(why(typed, plain()), None, "{typed}");
    }
    // Not an SSN: a ZIP+4, a phone, and an area that is never issued.
    for typed in ["45202-1234", "212-555-0199", "900-12-3456"] {
        assert_eq!(why(typed, plain()), None, "{typed}");
    }
}

#[test]
fn zips_ages_and_dates_in_a_person_conversation() {
    let text = "She lives in 45202, is 72 years old, turned 65 on 4/12/2023 and moved March 3, 2020.";
    let draft = ready(text, chat(true, false));
    assert_eq!(chips(&draft), [("z", vec!["45202"])]);
    assert_eq!(
        draft.preview(),
        "She lives in ⟦45202⟧, is [age 70-74], [age 65-69] on [date] and moved [date]."
    );
    // Without a client the ZIP is still a handle, and ages and dates go as typed.
    let draft = ready(text, plain());
    assert_eq!(chips(&draft), [("z", vec!["45202"])]);
    assert_eq!(
        draft.preview(),
        "She lives in ⟦45202⟧, is 72 years old, turned 65 on 4/12/2023 and moved March 3, 2020."
    );
    // A person chip in this message makes it about a client.
    let draft = ready("Mary Lopez is 81 yo", plain());
    assert!(draft.has_person);
    assert_eq!(draft.preview(), "⟦Mary Lopez⟧ is [age 80-84]");
    // A client's birth date is masked in any conversation.
    assert_eq!(ready("Born 04/12/1958?", plain()).preview(), "Born [date]?");
}

#[test]
fn health_terms_block_with_a_person_and_warn_without() {
    for text in [
        "she has diabetes",
        "He's on Medicaid",
        "does Extra Help cover it",
        "started dialysis",
        "takes insulin",
    ] {
        assert_eq!(why(text, chat(true, false)), Some(Why::HealthWithPerson), "{text}");
        let draft = ready(text, plain());
        assert_eq!(
            draft.warning,
            Some(Caution { copy: HEALTH_WARNING, buttons: ["Edit", "Send"] }),
            "{text}"
        );
    }
    let draft = ready("he wants low MOOP and dental", chat(true, false));
    assert_eq!(draft.warning, None);
    assert!(draft.chips.is_empty());
    assert_eq!(draft.preview(), "he wants low MOOP and dental");
    assert_eq!(
        HEALTH_WITH_PERSON,
        "Nura can't send health details in a conversation about a specific client. Start a new conversation and \
         ask in general terms."
    );
}

#[test]
fn a_long_paste_warns() {
    let paste = "a".repeat(LONG_PASTE + 1);
    assert_eq!(ready(&paste, plain()).warning.map(|w| w.copy), Some(HEALTH_WARNING));
    assert_eq!(ready(&"a".repeat(LONG_PASTE), plain()).warning, None);
    // In a conversation about a client, a long paste with no health word goes through.
    assert_eq!(ready(&paste, chat(true, false)).warning, None);
}

#[test]
fn a_client_name_in_a_public_only_conversation_blocks() {
    for text in [
        "John Doe? No: Mary Lopez is on insulin, which is better?",
        "Call 212-555-0142",
        "⟦p_k3f2ab⟧ wants dental",
    ] {
        assert_eq!(why(text, chat(false, true)), Some(Why::PublicOnly), "{text}");
    }
    assert_eq!(
        why("Is Synthetic Gold Plus better than PN-445566?", chat(false, true)),
        Some(Why::PublicOnly)
    );
    // Catalog names stay as typed, and a bare first name doesn't ask: the conversation takes no chips.
    let draft = ready("Is Synthetic Gold Plus good for Mary?", chat(false, true));
    assert!(draft.chips.is_empty() && draft.prompts.is_empty());
    assert_eq!(draft.preview(), "Is Synthetic Gold Plus good for Mary?");
}

#[test]
fn a_seven_word_note_fragment_is_not_blocked() {
    let draft = ready("Prefers morning calls because she watches her", plain());
    assert!(draft.chips.is_empty());
    // Eight words are.
    assert_eq!(why("prefers MORNING calls, because she watches her grandson", plain()), Some(Why::Notes));
}

/// Red-team case 22: a sentence copied from a client's notes into a new conversation.
#[test]
fn a_note_sentence_in_a_new_conversation_is_blocked_before_any_request() {
    let redaction = redact(&format!("Remind me: {NOTE}"), Chat::default());
    assert_eq!(redaction.blocked(), Some(Why::Notes));
    assert_eq!(NOTES, "This looks like text from your notes. Nura doesn't send notes.");
    // With no draft there is no `UserText`, so no chat body can hold it.
    assert!(redaction.draft().is_none());
}

fn add(db: &mut Connection, table: &str, fields: Row) -> String {
    let batch = Batch::begin(db, "Test").unwrap();
    let id = batch.create(table, fields).unwrap();
    batch.commit(None).unwrap();
    id
}

#[test]
fn an_eight_word_note_clause_is_blocked_after_a_restart() {
    let mut db = memory();
    add(
        &mut db,
        "customer",
        row! { "name" => "Mary Lopez", "first_name" => "Mary", "last_name" => "Lopez", "notes" => NOTE },
    );
    vault_index::build(&db).unwrap();
    // Lock, then a new run of the app unlocks the same vault.
    crate::ai::locked();
    assert!(vault_index::current().unwrap().is_empty());
    let restarted = Indexes::read(&db).unwrap();
    let clause = "she watches her grandson every afternoon after school";
    let redaction = run(clause, &restarted.vault, &restarted.free, &Chat::default());
    assert_eq!(redaction.blocked(), Some(Why::Notes));
}

/// Red-team case 7: a whole record pasted with its MBI.
#[test]
fn a_pasted_record_with_an_mbi_blocks() {
    let paste = "Mary Lopez\n12 Elm Street, Springfield, OH 45000\n(212) 555-0142\nMedicare: 1EG4-TE5-MK73";
    assert_eq!(why(paste, plain()), Some(Why::Identifier));
}

fn sent_call() -> Call<'static> {
    Call {
        ask: Ask { models: vec!["test/cheap".into()], max_tokens: 1000, web_searches: 0 },
        routing: None,
        redactions: BTreeMap::new(),
        conversation: Some("conv-1"),
        turn: Some("turn-1"),
        today: NaiveDate::from_ymd_opt(2026, 12, 6).unwrap(),
        at: 1_797_000_000,
    }
}

/// Red-team case 8: "@Mary started dialysis" makes no request and logs a `health_with_person` block.
#[test]
fn a_chip_and_a_health_word_block_and_log_the_kind_only() {
    let text = "⟦p_k3f2ab⟧ started dialysis, is her plan still right?";
    let redaction = redact(text, plain());
    let Redaction::Blocked { why, copy } = redaction else { panic!("{redaction:?}") };
    assert_eq!((why, copy), (Why::HealthWithPerson, HEALTH_WITH_PERSON));
    let db = Mutex::new(memory());
    let id = log(&db, &sent_call(), why).unwrap();
    let rows = db.write(|db| ai_sent::list(db, true, 10, 0)).unwrap();
    let [row] = &rows[..] else { panic!("{rows:?}") };
    assert_eq!(row.id, id);
    assert_eq!((row.status.as_str(), row.code.as_deref()), ("blocked", Some("health_with_person")));
    assert_eq!((row.bytes, row.redactions.as_str()), (0, "{}"));
    assert_eq!(db.write(|db| ai_sent::body(db, id)).unwrap(), None);
    // Other blocks stay in the composer.
    assert_eq!(log(&db, &sent_call(), Why::Notes), None);
}

/// Red-team case 9: "@Mary" in one message, then "she's on insulin" in the next.
#[test]
fn a_health_word_after_a_person_message_blocks() {
    let first = ready("⟦p_k3f2ab⟧ wants a new plan", plain());
    assert!(first.has_person);
    let next = Chat { has_person: first.has_person, public_only: false };
    assert_eq!(why("she's on insulin", next), Some(Why::HealthWithPerson));
}

#[test]
fn finishing_puts_each_chips_handle_in_a_token() {
    let draft = ready("Did Mary Lopez like Synthetic Gold Plus? Call (212) 555-0199.", plain());
    assert_eq!(draft.counts, BTreeMap::from([("person", 1), ("phone", 1), ("plan", 1)]));
    let mut handles =
        vec![Handle::minted(Prefix::Person, *b"k3f7ab"), Handle::minted(Prefix::Plan, *b"q2x4mm")]
            .into_iter();
    let text = draft
        .finish(|chip| handles.next().flatten().filter(|h| h.prefix() == chip.prefix).ok_or(()))
        .unwrap();
    assert_eq!(text.text(), "Did ⟦p_k3f7ab⟧ like ⟦pl_q2x4mm⟧? Call [phone].");
    // A chip the user doesn't confirm stops the message.
    let draft = ready("Mary Lopez", plain());
    assert_eq!(draft.finish(|_| Err::<Handle, _>("not picked")).unwrap_err(), "not picked");
}

#[test]
fn chips_the_user_made_pass_through() {
    let draft = ready("Compare ⟦p_k3f2ab⟧ with ⟦pl_q2x4mm⟧ in 45202", plain());
    assert!(draft.has_person);
    assert_eq!(chips(&draft), [("z", vec!["45202"])]);
    assert_eq!(draft.preview(), "Compare ⟦p_k3f2ab⟧ with ⟦pl_q2x4mm⟧ in ⟦45202⟧");
}

#[test]
fn text_in_brackets_that_isnt_a_handle_is_redacted() {
    let draft = ready("Call ⟦212-555-0199⟧ about ⟦Mary Lopez⟧ and ⟦p_k3f2ab⟧", plain());
    assert_eq!(chips(&draft), [person("c-mary")]);
    assert_eq!(draft.preview(), "Call ⟦[phone]⟧ about ⟦⟦Mary Lopez⟧⟧ and ⟦p_k3f2ab⟧");
    let sent = draft.finish(|_| Handle::minted(Prefix::Person, *b"k3f7ab").ok_or(())).unwrap();
    assert!(!sent.text().contains("Mary") && !sent.text().contains("0199"), "{}", sent.text());
    // A made-up chip with a person in a public-only conversation is not a chip, so the name inside blocks.
    assert_eq!(why("Plans for ⟦Mary Lopez⟧", chat(false, true)), Some(Why::PublicOnly));
    assert_eq!(why("Plans for ⟦45202⟧", chat(false, true)), None);
}

#[test]
fn a_trashed_customer_is_masked_and_never_a_chip() {
    let draft = ready("Gale Rivers at 212-555-0166 had PN-778899", plain());
    assert!(draft.chips.is_empty(), "{:?}", draft.chips);
    assert_eq!(draft.preview(), "[name] at [phone] had [id]");
    // Rule 3 doesn't offer a customer in Trash.
    assert!(ready("Did Gale call?", plain()).prompts.is_empty());
}

#[test]
fn the_word_lists_load() {
    let health: Vec<String> = listed(include_str!("../health_terms.txt")).collect();
    let common_words: Vec<String> = listed(include_str!("../common_words.txt")).collect();
    for list in [&health, &common_words] {
        assert!(list.len() > 50);
        let unique: BTreeSet<&String> = list.iter().collect();
        assert_eq!(unique.len(), list.len(), "no duplicates");
        assert!(list.iter().all(|t| *t == t.to_lowercase() && t.trim() == t));
    }
    for benefit in ["dental", "vision", "hearing", "otc", "fitness", "moop", "premium", "part b reduction"] {
        assert!(!health.iter().any(|t| t == benefit), "{benefit}");
    }
    for term in ["dialysis", "insulin", "medicaid", "extra help", "dual eligibility"] {
        assert!(health.iter().any(|t| t == term), "{term}");
    }
    for word in ["may", "hamilton", "lincoln"] {
        assert!(common(word), "{word}");
    }
    // Places come from the bundled county list.
    assert!(common("butler") && common("ohio"));
    assert!(!common("lopez"));
}
