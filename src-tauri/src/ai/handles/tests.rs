//! The handle map, alone and between two devices that sync through the fake cloud. Synthetic records only.

use std::collections::BTreeSet;

use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::{
    records::{self, assistant::Role},
    sync::{
        self,
        fake_cloud::{FakeCloud, Replica, settle, shared_keys},
        hlc::Hlc,
    },
    vault::{attempts::now, db::memory},
};

fn add(db: &mut Connection, table: &str, row: Row) -> String {
    let batch = Batch::begin(db, "Add").unwrap();
    let id = batch.create(table, row).unwrap();
    batch.commit(None).unwrap();
    id
}

fn conversation(db: &mut Connection) -> HandleMap {
    let batch = Batch::begin(db, "Start").unwrap();
    let id = assistant::start(&batch, false).unwrap();
    batch.commit(None).unwrap();
    HandleMap::new(&id)
}

fn mint(db: &mut Connection, map: &HandleMap, by: Minter, prefix: Prefix, target: Target) -> Result<Handle> {
    let batch = Batch::begin(db, "Nura").unwrap();
    let minted = map.mint(&batch, by, prefix, target);
    batch.commit(None).unwrap();
    minted
}

fn has_person(db: &Connection, map: &HandleMap) -> bool {
    assistant::flags(db, &map.conversation).unwrap().has_person
}

fn set_of(kind: Prefix, members: &[&str]) -> Target {
    Target::Set(Set {
        member_kind: kind,
        members: members.iter().map(|m| (*m).to_owned()).collect(),
        lineage: vec!["status=lead".into()],
        sort: Some("name".into()),
        withheld: false,
        person_scoped: false,
        scope: None,
    })
}

fn figure() -> Target {
    Target::Figure(Figure {
        result: "call-1".into(),
        entity: "book".into(),
        period: "2026-11".into(),
        unit: "people".into(),
        spec: None,
    })
}

fn chart() -> Target {
    Target::Chart {
        figures: json!({"labels": ["Oct", "Nov"], "values": [12, 15]}),
        as_of: "2026-11-30".into(),
    }
}

/// One live record of each kind a record handle can point at.
struct Book {
    customer: String,
    policy: String,
    task: String,
    activity: String,
    plan: String,
    event: String,
    folder: String,
    document: String,
}

fn book(db: &mut Connection) -> Book {
    let customer = add(db, "customer", row! { "name" => "Synthetic Person" });
    let plan = add(
        db,
        "plan",
        row! { "name" => "Plan A", "plan_type_id" => "pt-advantage", "carrier" => "Carrier A" },
    );
    let policy = add(
        db,
        "policy",
        row! { "customer_id" => customer, "plan_name" => "Plan A", "plan_type" => "ma", "carrier" => "Carrier A" },
    );
    let task = add(
        db,
        "task",
        row! { "title" => "Call back", "due_date" => "2026-12-07", "customer_id" => customer },
    );
    let activity = add(db, "activity", row! { "type_id" => "at-call", "date" => "2026-12-01" });
    let event =
        add(db, "event", row! { "name" => "Fall seminar", "kind" => "seminar", "date" => "2026-10-01" });
    let folder = add(db, "folder", row! { "name" => "Forms" });
    let document = add(db, "document", row! { "name" => "Enrollment" });
    Book { customer, policy, task, activity, plan, event, folder, document }
}

#[test]
fn every_minted_handle_matches_the_pattern() {
    let pattern = regex::Regex::new(
        "^(p|pol|t|a|pl|pt|at|ca|e|vn|fo|d|tg|z|s|ch|f|src|pr|cmp|tb|bk|sn|rv|dev|eg|cr)_[a-z2-7]{6}$",
    )
    .unwrap();
    let mut db = memory();
    let b = book(&mut db);
    let map = conversation(&mut db);
    let record = |id: &str| Target::Record(id.to_owned());
    let value = |v: &str| Target::Value(v.to_owned());
    let cases = vec![
        (Minter::Chip, Prefix::Person, record(&b.customer)),
        (Minter::AskAbout, Prefix::Policy, record(&b.policy)),
        (Minter::AskAbout, Prefix::Task, record(&b.task)),
        (Minter::Chip, Prefix::Activity, record(&b.activity)),
        (Minter::Tool, Prefix::Plan, record(&b.plan)),
        (Minter::Tool, Prefix::PlanType, record("pt-advantage")),
        (Minter::Chip, Prefix::ActivityType, record("at-call")),
        (Minter::Tool, Prefix::CarrierLabel, value("Carrier A")),
        (Minter::Tool, Prefix::Event, record(&b.event)),
        (Minter::Tool, Prefix::Venue, value("library")),
        (Minter::Chip, Prefix::Folder, record(&b.folder)),
        (Minter::Redactor, Prefix::Document, record(&b.document)),
        (Minter::Tool, Prefix::TaskGroup, value("event|e1|follow_up")),
        (Minter::Redactor, Prefix::Zip, value("12345")),
        (Minter::Tool, Prefix::Set, set_of(Prefix::Person, &[&b.customer])),
        (Minter::Tool, Prefix::Chart, chart()),
        (Minter::Tool, Prefix::Figure, figure()),
        (Minter::Tool, Prefix::Source, Target::Source("cms:landscape:2026".into())),
        (Minter::Tool, Prefix::Proposal, Target::Proposal(json!({"horizon": 7, "focus": [], "cap": 20}))),
        (Minter::Tool, Prefix::Comparison, Target::Comparison("cmp-row".into())),
        (Minter::Tool, Prefix::TrashBatch, record("batch-1")),
        (Minter::Tool, Prefix::Backup, record("backup-1")),
        (Minter::Tool, Prefix::Snapshot, record("snapshot-1")),
        (Minter::Tool, Prefix::ReplacedVault, record("replaced-1")),
        (Minter::Tool, Prefix::Device, record("device-1")),
        (Minter::Tool, Prefix::Egress, record("egress-1")),
        (Minter::Tool, Prefix::ReleaseReview, record("review-1")),
    ];
    let kinds: BTreeSet<&str> = cases.iter().map(|(_, p, _)| p.text()).collect();
    assert_eq!(kinds, Prefix::ALL.iter().map(|p| p.text()).collect(), "every prefix is minted");
    for (by, prefix, target) in cases {
        let handle = mint(&mut db, &map, by, prefix, target.clone()).unwrap();
        let text = handle.to_string();
        assert!(pattern.is_match(&text), "{text}");
        let entry = map.resolve(&db, &text, prefix).unwrap();
        assert_eq!((entry.handle, entry.origin, entry.target), (handle, by.origin(), target), "{text}");
    }
}

#[test]
fn a_tool_cannot_mint_a_person_and_the_chip_mints_one_as_the_users() {
    let mut db = memory();
    let b = book(&mut db);
    let map = conversation(&mut db);
    for prefix in
        [Prefix::Person, Prefix::Policy, Prefix::Task, Prefix::Activity, Prefix::Folder, Prefix::Document]
    {
        let id = match prefix {
            Prefix::Person => &b.customer,
            Prefix::Policy => &b.policy,
            Prefix::Task => &b.task,
            Prefix::Activity => &b.activity,
            Prefix::Folder => &b.folder,
            _ => &b.document,
        };
        assert_eq!(
            mint(&mut db, &map, Minter::Tool, prefix, Target::Record(id.clone())),
            Err(HandleError::UserOnly),
            "{prefix:?}"
        );
    }
    assert_eq!(
        mint(&mut db, &map, Minter::Tool, Prefix::Zip, Target::Value("12345".into())),
        Err(HandleError::UserOnly)
    );
    assert_eq!(
        mint(&mut db, &map, Minter::Chip, Prefix::Zip, Target::Value("12345".into())),
        Err(HandleError::ToolOnly)
    );
    assert_eq!(
        mint(&mut db, &map, Minter::Chip, Prefix::Set, set_of(Prefix::Person, &[])),
        Err(HandleError::ToolOnly)
    );
    assert!(!has_person(&db, &map), "a refused mint changes nothing");
    let chip = mint(&mut db, &map, Minter::Chip, Prefix::Person, Target::Record(b.customer.clone())).unwrap();
    let entry = map.resolve(&db, &chip.to_string(), Prefix::Person).unwrap();
    assert_eq!(entry.origin, Origin::User);
    assert_eq!(
        assistant::handle(&db, &map.conversation, &chip.to_string()).unwrap().unwrap()["origin"],
        "user"
    );
}

#[test]
fn a_users_policy_or_meeting_with_a_customer_sets_has_person_and_a_set_of_one_never_does() {
    let mut db = memory();
    let b = book(&mut db);
    let set = conversation(&mut db);
    mint(&mut db, &set, Minter::Tool, Prefix::Set, set_of(Prefix::Person, &[&b.customer])).unwrap();
    assert!(!has_person(&db, &set), "a set of one person");

    let policy = conversation(&mut db);
    mint(&mut db, &policy, Minter::AskAbout, Prefix::Policy, Target::Record(b.policy.clone())).unwrap();
    assert!(has_person(&db, &policy), "a user-introduced policy");

    let meeting = add(
        &mut db,
        "event",
        row! { "name" => "Kitchen table", "kind" => "meeting", "date" => "2026-12-02" },
    );
    let alone = conversation(&mut db);
    mint(&mut db, &alone, Minter::Chip, Prefix::Event, Target::Record(meeting.clone())).unwrap();
    assert!(!has_person(&db, &alone), "a meeting with no customer");
    let seminar = conversation(&mut db);
    add(
        &mut db,
        "event_attendee",
        row! { "event_id" => b.event, "customer_id" => b.customer, "name" => "Synthetic Person" },
    );
    mint(&mut db, &seminar, Minter::Chip, Prefix::Event, Target::Record(b.event.clone())).unwrap();
    assert!(!has_person(&db, &seminar), "a seminar is the agent's own event");

    add(
        &mut db,
        "event_attendee",
        row! { "event_id" => meeting, "customer_id" => b.customer, "name" => "Synthetic Person" },
    );
    let with = conversation(&mut db);
    let tools = mint(&mut db, &with, Minter::Tool, Prefix::Event, Target::Record(meeting.clone())).unwrap();
    assert!(!has_person(&db, &with), "a tool's handle of the meeting");
    let users = mint(&mut db, &with, Minter::Chip, Prefix::Event, Target::Record(meeting)).unwrap();
    assert!(has_person(&db, &with), "a user-introduced meeting linked to a customer");
    // The user's meeting is a person scope (`tools.md` §5.3 item 7a); the tool's handle of it isn't, and
    // neither is the agent's own seminar.
    let seminar_handle =
        mint(&mut db, &seminar, Minter::Chip, Prefix::Event, Target::Record(b.event.clone())).unwrap();
    let scope = |map: &HandleMap, h: Handle| {
        let entry = map.resolve(&db, &h.to_string(), Prefix::Event).unwrap();
        map.person_scope(&db, &entry).unwrap()
    };
    assert!(scope(&with, users));
    assert!(!scope(&with, tools));
    assert!(!scope(&seminar, seminar_handle));

    let sale =
        add(&mut db, "event", row! { "name" => "Signing", "kind" => "meeting", "date" => "2026-12-03" });
    add(&mut db, "event_policy", row! { "event_id" => sale, "policy_id" => b.policy, "kind" => "direct" });
    let sold = conversation(&mut db);
    mint(&mut db, &sold, Minter::Chip, Prefix::Event, Target::Record(sale)).unwrap();
    assert!(has_person(&db, &sold), "a meeting linked to a customer through their policy");

    let call =
        add(&mut db, "event", row! { "name" => "Follow-up", "kind" => "meeting", "date" => "2026-12-04" });
    add(
        &mut db,
        "activity",
        row! { "type_id" => "at-call", "date" => "2026-12-04", "event_id" => call, "policy_id" => b.policy },
    );
    let logged = conversation(&mut db);
    mint(&mut db, &logged, Minter::Chip, Prefix::Event, Target::Record(call)).unwrap();
    assert!(has_person(&db, &logged), "a meeting an activity links to a policy");

    let document = conversation(&mut db);
    mint(&mut db, &document, Minter::Chip, Prefix::Document, Target::Record(b.document.clone())).unwrap();
    assert!(!has_person(&db, &document));
    add(
        &mut db,
        "document_link",
        row! { "document_id" => b.document, "kind" => "customer", "record_id" => b.customer },
    );
    mint(&mut db, &document, Minter::Chip, Prefix::Document, Target::Record(b.document)).unwrap();
    assert!(has_person(&db, &document), "a document linked to a customer");
}

#[test]
fn a_hundred_thousand_mints_in_one_conversation_have_no_duplicates() {
    let mut db = memory();
    let map = conversation(&mut db);
    let batch = Batch::begin(&mut db, "Nura").unwrap();
    let mut seen = BTreeSet::new();
    for _ in 0..100_000 {
        seen.insert(map.mint(&batch, Minter::Tool, Prefix::Figure, figure()).unwrap().to_string());
    }
    batch.commit(None).unwrap();
    assert_eq!(seen.len(), 100_000);
}

#[test]
fn a_taken_code_is_drawn_again() {
    let mut db = memory();
    let map = conversation(&mut db);
    let batch = Batch::begin(&mut db, "Nura").unwrap();
    let mut codes = [*b"aaaaaa", *b"aaaaaa", *b"bbbbbb"].into_iter();
    let first =
        map.mint_as(&batch, Minter::Tool, Prefix::Figure, figure(), || Ok(codes.next().unwrap())).unwrap();
    let second =
        map.mint_as(&batch, Minter::Tool, Prefix::Figure, figure(), || Ok(codes.next().unwrap())).unwrap();
    assert_eq!((first.to_string(), second.to_string()), ("f_aaaaaa".to_owned(), "f_bbbbbb".to_owned()));
    let stuck = map.mint_as(&batch, Minter::Tool, Prefix::Figure, figure(), || Ok(*b"aaaaaa"));
    assert_eq!(stuck, Err(HandleError::Vault(AppError::Storage)), "the draws are bounded");
}

#[test]
fn a_handle_from_another_conversation_or_of_another_kind_is_a_tool_error() {
    let mut db = memory();
    let (a, b) = (conversation(&mut db), conversation(&mut db));
    let set = mint(&mut db, &a, Minter::Tool, Prefix::Set, set_of(Prefix::Person, &[])).unwrap().to_string();
    let drawn = mint(&mut db, &a, Minter::Tool, Prefix::Chart, chart()).unwrap().to_string();
    assert!(a.resolve(&db, &set, Prefix::Set).is_ok());
    assert_eq!(b.resolve(&db, &set, Prefix::Set), Err(HandleError::UnknownHandle));
    assert_eq!(a.resolve(&db, &drawn, Prefix::Set), Err(HandleError::WrongKind));
    for text in ["s_abc", "s_ABCDEF", "x_abcdef", "sabcdef", "s_abcdef"] {
        assert_eq!(a.resolve(&db, text, Prefix::Set), Err(HandleError::UnknownHandle), "{text}");
    }
    let serialized = serde_json::to_string(&HandleError::WrongKind).unwrap();
    assert_eq!(serialized, r#"{"code":"wrong_kind"}"#);
}

#[test]
fn a_set_keeps_its_members_after_one_changes_status() {
    let mut db = memory();
    let people: Vec<String> =
        (0..3).map(|n| add(&mut db, "customer", row! { "name" => format!("Synthetic {n}") })).collect();
    let map = conversation(&mut db);
    let members: Vec<&str> = people.iter().map(String::as_str).collect();
    let set =
        mint(&mut db, &map, Minter::Tool, Prefix::Set, set_of(Prefix::Person, &members)).unwrap().to_string();
    let batch = Batch::begin(&mut db, "Edit customer").unwrap();
    batch.update("customer", &people[1], &row! { "status" => "client" }, None).unwrap();
    batch.commit(None).unwrap();
    let Target::Set(found) = map.resolve(&db, &set, Prefix::Set).unwrap().target else { panic!("a set") };
    assert_eq!(found.members, people);
    assert_eq!((found.lineage, found.sort), (vec!["status=lead".to_owned()], Some("name".to_owned())));
}

#[test]
fn rendering_rechecks_the_records_a_handle_points_at() {
    let mut db = memory();
    let b = book(&mut db);
    let map = conversation(&mut db);
    let person =
        mint(&mut db, &map, Minter::Chip, Prefix::Person, Target::Record(b.customer.clone())).unwrap();
    let other = add(&mut db, "customer", row! { "name" => "Synthetic Other" });
    let set = mint(&mut db, &map, Minter::Tool, Prefix::Set, set_of(Prefix::Person, &[&b.customer, &other]))
        .unwrap();
    let batch = Batch::begin(&mut db, "Delete customer").unwrap();
    batch.trash("customer", &b.customer).unwrap();
    batch.commit(None).unwrap();
    let entry = map.resolve(&db, &person.to_string(), Prefix::Person).unwrap();
    assert_eq!(map.recheck(&db, &entry), Err(HandleError::Unavailable));
    let entry = map.resolve(&db, &set.to_string(), Prefix::Set).unwrap();
    assert_eq!(map.recheck(&db, &entry).unwrap(), vec![other]);
    assert_eq!(
        mint(&mut db, &map, Minter::Chip, Prefix::Person, Target::Record(b.customer)),
        Err(HandleError::Unavailable),
        "a chip for a record in Trash"
    );
}

#[test]
fn a_public_only_conversation_takes_no_chips_or_person_handles() {
    let mut db = memory();
    let b = book(&mut db);
    let batch = Batch::begin(&mut db, "Start").unwrap();
    let map = HandleMap::new(&assistant::start(&batch, true).unwrap());
    batch.commit(None).unwrap();
    assert_eq!(
        mint(&mut db, &map, Minter::Chip, Prefix::Person, Target::Record(b.customer)),
        Err(HandleError::PublicOnly)
    );
    assert_eq!(
        mint(&mut db, &map, Minter::Chip, Prefix::Plan, Target::Record(b.plan)),
        Err(HandleError::PublicOnly)
    );
    assert!(mint(&mut db, &map, Minter::Redactor, Prefix::Zip, Target::Value("12345".into())).is_ok());
    assert!(mint(&mut db, &map, Minter::Tool, Prefix::Figure, figure()).is_ok());
}

#[test]
fn a_figure_and_a_chart_are_stored_frozen() {
    let mut db = memory();
    let map = conversation(&mut db);
    let drawn = mint(&mut db, &map, Minter::Tool, Prefix::Chart, chart()).unwrap();
    let figured = mint(&mut db, &map, Minter::Tool, Prefix::Figure, figure()).unwrap();
    assert_eq!(map.resolve(&db, &drawn.to_string(), Prefix::Chart).unwrap().target, chart());
    assert_eq!(map.resolve(&db, &figured.to_string(), Prefix::Figure).unwrap().target, figure());
}

#[test]
fn deleting_a_conversation_trashes_its_messages_handles_charts_and_ledger_in_one_batch() {
    let mut db = memory();
    let map = conversation(&mut db);
    let keep = conversation(&mut db);
    let batch = Batch::begin(&mut db, "Nura").unwrap();
    let said = assistant::add_message(&batch, &map.conversation, Role::User, &json!([{"text": "hi"}]), None)
        .unwrap();
    let drawn = map.mint(&batch, Minter::Tool, Prefix::Chart, chart()).unwrap();
    let cell =
        assistant::release(&batch, assistant::Ledger::Conversation(&map.conversation), "k", &json!(12))
            .unwrap();
    let week = assistant::release(&batch, assistant::Ledger::Digest("2026-W48"), "k", &json!(12)).unwrap();
    let kept = keep.mint(&batch, Minter::Tool, Prefix::Figure, figure()).unwrap();
    batch.commit(None).unwrap();
    let handle = map.resolve(&db, &drawn.to_string(), Prefix::Chart).unwrap().id;
    let chart_row = chart_row(&db, &handle);
    let receipt = assistant::delete_conversation(&mut db, &map.conversation).unwrap();
    for (table, id) in [
        ("ai_conversation", map.conversation.as_str()),
        ("ai_message", &said),
        ("ai_handle", &handle),
        ("ai_chart", &chart_row),
        ("ai_release", &cell),
    ] {
        assert_eq!(
            records::image(&db, table, id).unwrap()["deleted_batch"],
            receipt.batch.as_str(),
            "{table}"
        );
    }
    assert!(
        records::image(&db, "ai_release", &week).unwrap()["deleted_at"].is_null(),
        "the digest keeps its ledger"
    );
    assert!(keep.resolve(&db, &kept.to_string(), Prefix::Figure).is_ok());
    assert_eq!(map.resolve(&db, &drawn.to_string(), Prefix::Chart), Err(HandleError::UnknownHandle));
}

/// The `ai_chart` row of a chart handle, through the delete's own path.
fn chart_row(db: &Connection, handle: &str) -> String {
    records::ids(db, "ai_chart", "handle_id", handle).unwrap().remove(0)
}

#[test]
fn an_old_conversation_goes_and_a_saved_insight_keeps_its_chart() {
    let mut db = memory();
    let map = conversation(&mut db);
    let drawn = mint(&mut db, &map, Minter::Tool, Prefix::Chart, chart()).unwrap();
    let Target::Chart { figures, as_of } =
        map.resolve(&db, &drawn.to_string(), Prefix::Chart).unwrap().target
    else {
        panic!("a chart")
    };
    let copy = json!([{"figures": figures, "as_of": as_of}]);
    let insight =
        assistant::save_insight(&mut db, "Leads", "More leads in November", &json!([]), &copy).unwrap();
    let later = now() as i64 + 91 * 86_400;
    assert_eq!(assistant::expire(&mut db, later).unwrap(), 1);
    assert_eq!(map.resolve(&db, &drawn.to_string(), Prefix::Chart), Err(HandleError::UnknownHandle));
    assert!(!assistant::is_live(&db, "ai_conversation", &map.conversation).unwrap());
    // Trash empties too, and the insight still has its own copy.
    records::trash::purge_expired(&mut db, later + 31 * 86_400).unwrap();
    assert_eq!(records::image(&db, "ai_conversation", &map.conversation), Err(AppError::NotFound));
    assert_eq!(assistant::insight_charts(&db, &insight.id.unwrap()).unwrap(), copy);
}

// Two devices.

fn pair() -> (Replica, Replica) {
    let cloud = FakeCloud::new();
    let identity = shared_keys();
    let mut a = Replica::new("Mac", &cloud, &identity);
    let mut b = Replica::new("iPhone", &cloud, &identity);
    a.meet(&[&b]);
    b.meet(&[&a]);
    (a, b)
}

/// Every handle of a conversation, live or not, as (row id, name, live).
fn handles(db: &Connection, conversation: &str) -> BTreeSet<(String, String, bool)> {
    records::ids_any(db, "ai_handle", "conversation_id", conversation)
        .unwrap()
        .into_iter()
        .map(|id| {
            let row = records::image(db, "ai_handle", &id).unwrap();
            (id, row["handle"].as_str().unwrap().to_owned(), row["deleted_at"].is_null())
        })
        .collect()
}

fn created(replica: &Replica, id: &str) -> Hlc {
    let stamps = sync::stamps(&replica.db, "ai_handle", id).unwrap().unwrap();
    Hlc::parse(stamps.clocks["created_at"].as_str().unwrap()).unwrap()
}

#[test]
fn two_devices_minting_the_same_handle_end_with_two_after_sync() {
    let (mut a, mut b) = pair();
    let map = conversation(&mut a.db);
    settle(&mut [&mut a, &mut b]);
    let mut ids = vec![];
    for replica in [&mut a, &mut b] {
        let batch = Batch::begin(&mut replica.db, "Nura").unwrap();
        let handle = map.mint_as(&batch, Minter::Tool, Prefix::Figure, figure(), || Ok(*b"k3f7ab")).unwrap();
        batch.commit(None).unwrap();
        assert_eq!(handle.to_string(), "f_k3f7ab");
        ids.push(map.resolve(&replica.db, "f_k3f7ab", Prefix::Figure).unwrap().id);
    }
    let first = if created(&a, &ids[0]) < created(&b, &ids[1]) { &ids[0] } else { &ids[1] };
    settle(&mut [&mut a, &mut b]);
    let (on_a, on_b) = (handles(&a.db, &map.conversation), handles(&b.db, &map.conversation));
    assert_eq!(on_a, on_b);
    let names: BTreeSet<&str> = on_a.iter().filter(|h| h.2).map(|h| h.1.as_str()).collect();
    assert_eq!(names.len(), 2, "{on_a:?}");
    assert!(on_a.contains(&(first.clone(), "f_k3f7ab".to_owned(), true)), "the first one keeps its name");
    let second = ids.iter().find(|id| *id != first).unwrap();
    for replica in [&a, &b] {
        // Each device's messages used the old name for its own handle, so it resolves to neither.
        let contested = map.resolve(&replica.db, "f_k3f7ab", Prefix::Figure);
        assert!(matches!(contested, Err(HandleError::UnknownHandle)), "{}", replica.name);
        for name in names.iter().filter(|n| **n != "f_k3f7ab") {
            let entry = map.resolve(&replica.db, name, Prefix::Figure).unwrap();
            assert_eq!(&entry.id, second, "{} {name}", replica.name);
        }
        let former = records::image(&replica.db, "ai_handle", second).unwrap()["former"].clone();
        assert_eq!(former, "f_k3f7ab", "{}", replica.name);
        assert!(sync::dirty(&replica.db).unwrap().is_empty(), "{}", replica.name);
    }
}

#[test]
fn a_chart_opened_on_a_second_device_shows_the_same_figures() {
    let (mut a, mut b) = pair();
    let map = conversation(&mut a.db);
    let drawn = mint(&mut a.db, &map, Minter::Tool, Prefix::Chart, chart()).unwrap().to_string();
    settle(&mut [&mut a, &mut b]);
    let on_b = map.resolve(&b.db, &drawn, Prefix::Chart).unwrap();
    assert_eq!(on_b.target, chart());
    assert_eq!(on_b, map.resolve(&a.db, &drawn, Prefix::Chart).unwrap());
}

#[test]
fn a_message_that_arrives_for_a_deleted_conversation_joins_it_in_trash() {
    let (mut a, mut b) = pair();
    let map = conversation(&mut a.db);
    settle(&mut [&mut a, &mut b]);
    let deleted = assistant::delete_conversation(&mut a.db, &map.conversation).unwrap();
    // Offline, the phone adds to the conversation before it hears of the delete.
    let batch = Batch::begin(&mut b.db, "Nura").unwrap();
    let late =
        assistant::add_message(&batch, &map.conversation, Role::User, &json!([{"text": "and?"}]), None)
            .unwrap();
    let handle = map.mint(&batch, Minter::Tool, Prefix::Figure, figure()).unwrap();
    batch.commit(None).unwrap();
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        let message = records::image(&replica.db, "ai_message", &late).unwrap();
        assert_eq!(message["deleted_batch"], deleted.batch.as_str(), "{}", replica.name);
        assert_eq!(
            map.resolve(&replica.db, &handle.to_string(), Prefix::Figure),
            Err(HandleError::UnknownHandle)
        );
    }
}

#[test]
fn deleting_a_conversation_on_one_device_deletes_it_everywhere() {
    let (mut a, mut b) = pair();
    let map = conversation(&mut a.db);
    let figured = mint(&mut a.db, &map, Minter::Tool, Prefix::Figure, figure()).unwrap().to_string();
    settle(&mut [&mut a, &mut b]);
    assert!(map.resolve(&b.db, &figured, Prefix::Figure).is_ok());
    assistant::delete_conversation(&mut a.db, &map.conversation).unwrap();
    settle(&mut [&mut a, &mut b]);
    assert_eq!(map.resolve(&b.db, &figured, Prefix::Figure), Err(HandleError::UnknownHandle));
    assert_eq!(assistant::flags(&b.db, &map.conversation), Err(AppError::NotFound));
}

#[test]
fn two_builds_of_one_weeks_digest_merge_into_one_row() {
    let (mut a, mut b) = pair();
    let id = assistant::digest_id("2026-W48");
    assert_eq!(id, assistant::digest_id("2026-W48"));
    assert_ne!(id, assistant::digest_id("2026-W49"));
    for (replica, narration) in [(&mut a, "from the Mac"), (&mut b, "from the phone")] {
        add(
            &mut replica.db,
            "ai_digest",
            row! { "id" => id, "week" => "2026-W48", "narration" => narration },
        );
    }
    settle(&mut [&mut a, &mut b]);
    let narration = |db: &Connection| records::image(db, "ai_digest", &id).unwrap()["narration"].clone();
    assert_eq!(narration(&a.db), narration(&b.db));
    assert!([Value::from("from the Mac"), Value::from("from the phone")].contains(&narration(&a.db)));
}
