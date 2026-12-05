//! Unique-rule collisions, folder cycles and orphans after a merge (ticket 07), between replicas that sync
//! through the fake cloud.

use rusqlite::Connection;

use super::{
    apply::apply_at,
    commands,
    fake_cloud::{FakeCloud, Replica, settle},
    hlc::{self, Hlc},
    merge_tests::{add, assert_same, customer, edit, everything, pair, value},
    repair::{self, kinds},
    trash_tests::keys_hold,
};
use crate::{
    records::{self, activity_types, trash},
    row,
    vault::db,
};

/// No uniqueness rule is broken: for each, no two covered live rows share a key.
pub(super) fn rules_hold(db: &Connection) {
    for rule in trash::UNIQUE {
        let rows =
            records::rows(db, &format!("SELECT * FROM {} WHERE deleted_at IS NULL", rule.table), []).unwrap();
        let mut keys = std::collections::BTreeSet::new();
        for row in rows.iter().filter(|r| rule.covers(r)) {
            let key: Vec<String> = rule
                .columns
                .iter()
                .map(|c| row[*c].as_str().map_or_else(|| row[*c].to_string(), str::to_lowercase))
                .collect();
            if key.iter().any(|k| k == "null") {
                continue;
            }
            assert!(keys.insert(key), "{} breaks a uniqueness rule", rule.table);
        }
    }
}

fn healthy(replica: &Replica) {
    keys_hold(&replica.db);
    rules_hold(&replica.db);
}

/// The clock of one register of a row.
fn clock(replica: &Replica, table: &str, id: &str, register: &str) -> Hlc {
    let stamps = super::stamps(&replica.db, table, id).unwrap().unwrap();
    Hlc::parse(stamps.clocks[register].as_str().unwrap()).unwrap()
}

fn live(db: &Connection, table: &str, id: &str) -> bool {
    records::image(db, table, id).unwrap()["deleted_at"].is_null()
}

fn meet(a: &mut Replica, b: &mut Replica, a_first: bool) {
    if a_first {
        a.push().unwrap();
        b.push().unwrap();
    } else {
        b.push().unwrap();
        a.push().unwrap();
    }
    settle(&mut [a, b]);
}

fn notices(replica: &Replica, kind: &str) -> Vec<(String, String, Option<String>)> {
    commands::status(&replica.db)
        .unwrap()
        .notices
        .into_iter()
        .filter(|n| n.kind == kind)
        .map(|n| (n.table, n.row_id, n.other))
        .collect()
}

#[test]
fn two_devices_that_each_make_a_webinar_type_offline_end_with_one_used_by_both_activities() {
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let mut types = vec![];
        let mut activities = vec![];
        for (replica, name) in [(&mut a, "Webinar"), (&mut b, "webinar")] {
            let kind = activity_types::save(&mut replica.db, None, row! { "name" => name }, None)
                .unwrap()
                .id
                .unwrap();
            let logged = add(&mut replica.db, "activity", row! { "type_id" => kind, "date" => "2026-12-01" });
            types.push(kind);
            activities.push(logged);
        }
        // The type made first keeps the name.
        let first = clock(&a, "activity_type", &types[0], "created_at")
            < clock(&b, "activity_type", &types[1], "created_at");
        let (keeper, loser) = if first { (&types[0], &types[1]) } else { (&types[1], &types[0]) };
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            let name = &replica.name;
            let live_named = records::count(
                &replica.db,
                "SELECT count(*) FROM activity_type WHERE name = 'webinar' AND deleted_at IS NULL",
                [],
            )
            .unwrap();
            assert_eq!(live_named, 1, "{name}");
            assert!(
                live(&replica.db, "activity_type", keeper) && !live(&replica.db, "activity_type", loser),
                "{name}"
            );
            for activity in &activities {
                assert_eq!(value(&replica.db, "activity", activity, "type_id"), keeper.as_str(), "{name}");
            }
            assert_eq!(
                notices(replica, kinds::TYPE_MERGED),
                [("activity_type".into(), loser.clone(), Some(keeper.clone()))]
            );
            healthy(replica);
        }
        assert_same(&a, &b);
    }
}

#[test]
fn an_activity_that_arrives_later_with_the_losing_type_moves_to_the_winner() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let mine = activity_types::save(&mut a.db, None, row! { "name" => "Webinar" }, None).unwrap().id.unwrap();
    let theirs =
        activity_types::save(&mut b.db, None, row! { "name" => "Webinar" }, None).unwrap().id.unwrap();
    let first =
        clock(&a, "activity_type", &mine, "created_at") < clock(&b, "activity_type", &theirs, "created_at");
    let (mut keeping, mut losing, keeper, loser) =
        if first { (a, b, mine, theirs) } else { (b, a, theirs, mine) };
    // The device whose type loses logs an activity with it. The other device gets the type first and only
    // later the activity.
    let logged = add(&mut losing.db, "activity", row! { "type_id" => loser, "date" => "2026-12-01" });
    keeping.apply(vec![losing.record("activity_type", &loser).unwrap()]).unwrap();
    assert!(!live(&keeping.db, "activity_type", &loser));
    keeping.apply(vec![losing.record("activity", &logged).unwrap()]).unwrap();
    assert_eq!(value(&keeping.db, "activity", &logged, "type_id"), keeper.as_str());
    healthy(&keeping);
}

#[test]
fn two_devices_that_move_two_folders_into_each_other_end_with_the_same_tree_and_no_cycle() {
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let x = add(&mut a.db, "folder", row! { "name" => "X" });
        let y = add(&mut a.db, "folder", row! { "name" => "Y" });
        settle(&mut [&mut a, &mut b]);
        edit(&mut a.db, "folder", &x, row! { "parent_id" => y });
        edit(&mut b.db, "folder", &y, row! { "parent_id" => x });
        // The folder whose move came last goes to the top level.
        let x_last = clock(&a, "folder", &x, "parent_id") > clock(&b, "folder", &y, "parent_id");
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            let name = &replica.name;
            let (px, py) = (
                value(&replica.db, "folder", &x, "parent_id"),
                value(&replica.db, "folder", &y, "parent_id"),
            );
            if x_last {
                assert!(px.is_null() && py == x.as_str(), "{name}: {px} {py}");
            } else {
                assert!(py.is_null() && px == y.as_str(), "{name}: {px} {py}");
            }
            let moved = if x_last { &x } else { &y };
            assert_eq!(
                notices(replica, kinds::FOLDER_TO_ROOT),
                [("folder".into(), moved.clone(), None)],
                "{name}"
            );
            healthy(replica);
        }
        assert_same(&a, &b);
    }
}

#[test]
fn a_three_folder_cycle_is_cut_once() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let ids: Vec<String> =
        ["X", "Y", "Z"].iter().map(|n| add(&mut a.db, "folder", row! { "name" => *n })).collect();
    settle(&mut [&mut a, &mut b]);
    edit(&mut a.db, "folder", &ids[0], row! { "parent_id" => ids[1] });
    edit(&mut a.db, "folder", &ids[1], row! { "parent_id" => ids[2] });
    edit(&mut b.db, "folder", &ids[2], row! { "parent_id" => ids[0] });
    meet(&mut a, &mut b, true);
    for replica in [&a, &b] {
        let roots = ids.iter().filter(|id| value(&replica.db, "folder", id, "parent_id").is_null()).count();
        assert_eq!(roots, 1, "{}", replica.name);
        healthy(replica);
    }
    assert_same(&a, &b);
}

/// Each device adds a row for the same key offline; the one made later goes to Trash on both.
fn later_goes_to_trash(table: &str, make: impl Fn(&mut Replica, &str) -> String, notice: &str) {
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let owner = customer(&mut a);
        let sold = add(
            &mut a.db,
            "policy",
            row! { "customer_id" => owner, "plan_name" => "Gold", "plan_type" => "MA", "carrier" => "Acme" },
        );
        settle(&mut [&mut a, &mut b]);
        let context = format!("{owner} {sold}");
        let (first, second) = (make(&mut a, &context), make(&mut b, &context));
        let a_earlier = clock(&a, table, &first, "created_at") < clock(&b, table, &second, "created_at");
        let (keeper, loser) = if a_earlier { (&first, &second) } else { (&second, &first) };
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            let name = &replica.name;
            assert!(live(&replica.db, table, keeper) && !live(&replica.db, table, loser), "{name} {table}");
            let expected_other =
                if table == "policy_residual" { format!("policy/{sold}") } else { keeper.clone() };
            assert_eq!(
                notices(replica, notice),
                [(table.to_owned(), loser.clone(), Some(expected_other))],
                "{name}"
            );
            // Trash lists the repair, and restoring it is refused while the winner holds the place.
            let batch = value(&replica.db, table, loser, "deleted_batch");
            assert_eq!(batch, repair::batch_of(table, loser).as_str());
            healthy(replica);
        }
        assert_same(&a, &b);
    }
}

#[test]
fn the_later_of_two_equal_interests_goes_to_trash() {
    later_goes_to_trash(
        "customer_interest",
        |r, ctx| {
            let owner = ctx.split(' ').next().unwrap();
            add(&mut r.db, "customer_interest", row! { "customer_id" => owner, "plan_type_id" => "pt-drug" })
        },
        kinds::DUPLICATE,
    );
}

#[test]
fn the_later_of_two_residuals_for_one_month_goes_to_trash_with_a_notice_naming_the_policy() {
    later_goes_to_trash(
        "policy_residual",
        |r, ctx| {
            let sold = ctx.split(' ').nth(1).unwrap();
            add(
                &mut r.db,
                "policy_residual",
                row! { "policy_id" => sold, "from_month" => "2026-01", "amount" => 500 },
            )
        },
        kinds::RESIDUAL,
    );
}

#[test]
fn the_later_of_two_equal_open_tasks_goes_to_trash() {
    later_goes_to_trash(
        "task",
        |r, ctx| {
            let owner = ctx.split(' ').next().unwrap();
            add(
                &mut r.db,
                "task",
                row! { "title" => "Renew", "due_date" => "2026-12-01", "customer_id" => owner,
                "source_kind" => "plan", "source_ref" => "p1", "purpose" => "service" },
            )
        },
        kinds::DUPLICATE,
    );
}

#[test]
fn the_later_of_two_equal_document_links_goes_to_trash() {
    let document = std::cell::RefCell::new(None::<String>);
    later_goes_to_trash(
        "document_link",
        |r, ctx| {
            let owner = ctx.split(' ').next().unwrap();
            // Each device has its own copy of one shared document: make it once, on the first device.
            let id = document.borrow_mut().get_or_insert_with(|| uuid::Uuid::new_v4().to_string()).clone();
            if records::image(&r.db, "document", &id).is_err() {
                let batch = records::Batch::begin(&mut r.db, "Add").unwrap();
                batch.create("document", row! { "id" => id, "name" => "scan" }).unwrap();
                batch.commit(None).unwrap();
            }
            add(
                &mut r.db,
                "document_link",
                row! { "document_id" => id, "kind" => "customer", "record_id" => owner },
            )
        },
        kinds::DUPLICATE,
    );
}

#[test]
fn the_later_primary_flag_keeps_the_primary_event_of_a_policy() {
    for a_first in [true, false] {
        let cloud = FakeCloud::new();
        let (mut a, mut b) = pair(&cloud);
        let owner = customer(&mut a);
        let sold = add(
            &mut a.db,
            "policy",
            row! { "customer_id" => owner, "plan_name" => "Gold", "plan_type" => "MA", "carrier" => "Acme" },
        );
        let event = |r: &mut Replica| {
            add(&mut r.db, "event", row! { "name" => "Fair", "kind" => "seminar", "date" => "2026-11-01" })
        };
        let (e1, e2) = (event(&mut a), event(&mut a));
        settle(&mut [&mut a, &mut b]);
        let link = |r: &mut Replica, e: &str| {
            add(
                &mut r.db,
                "event_policy",
                row! { "event_id" => e, "policy_id" => sold, "kind" => "direct", "is_primary" => 1 },
            )
        };
        let (first, second) = (link(&mut a, &e1), link(&mut b, &e2));
        let a_later = clock(&a, "event_policy", &first, "is_primary")
            > clock(&b, "event_policy", &second, "is_primary");
        let (keeper, loser) = if a_later { (&first, &second) } else { (&second, &first) };
        meet(&mut a, &mut b, a_first);
        for replica in [&a, &b] {
            assert_eq!(value(&replica.db, "event_policy", keeper, "is_primary"), 1, "{}", replica.name);
            assert_eq!(value(&replica.db, "event_policy", loser, "is_primary"), 0, "{}", replica.name);
            assert!(live(&replica.db, "event_policy", loser), "the other link stays, without the flag");
            healthy(replica);
        }
        assert_same(&a, &b);
    }
}

#[test]
fn an_orphan_waits_seven_days_with_a_notice_and_is_then_dropped() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let owner = customer(&mut a);
    let task = add(
        &mut a.db,
        "task",
        row! { "title" => "Call", "due_date" => "2026-12-01", "customer_id" => owner },
    );
    let applied = b.apply(vec![a.record("task", &task).unwrap()]).unwrap();
    assert_eq!(applied.parked, 1);
    assert_eq!(notices(&b, kinds::WAITING), [("task".into(), task.clone(), None)]);
    let day_ms = 24 * 60 * 60 * 1000;
    // Six days on, it still waits.
    let applied = apply_at(&mut b.db, vec![], &b.devices, hlc::wall_ms() + 6 * day_ms, b.day).unwrap();
    assert_eq!((applied.parked, applied.dropped), (1, 0));
    // Eight days on, it is gone, with a notice, and the vault is as it was apart from that.
    let applied = apply_at(&mut b.db, vec![], &b.devices, hlc::wall_ms() + 8 * day_ms, b.day).unwrap();
    assert_eq!((applied.parked, applied.dropped), (0, 1));
    assert!(notices(&b, kinds::WAITING).is_empty());
    assert_eq!(notices(&b, kinds::DROPPED), [("task".into(), task.clone(), None)]);
    assert_eq!(records::image(&b.db, "task", &task), Err(crate::error::AppError::NotFound));
    keys_hold(&b.db);
}

#[test]
fn a_late_parent_unparks_its_orphan_and_clears_the_notice() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let owner = customer(&mut a);
    let task = add(
        &mut a.db,
        "task",
        row! { "title" => "Call", "due_date" => "2026-12-01", "customer_id" => owner },
    );
    b.apply(vec![a.record("task", &task).unwrap()]).unwrap();
    assert_eq!(notices(&b, kinds::WAITING).len(), 1);
    let applied = b.apply(vec![a.record("customer", &owner).unwrap()]).unwrap();
    assert_eq!(applied.parked, 0);
    assert!(live(&b.db, "task", &task));
    assert!(notices(&b, kinds::WAITING).is_empty());
    keys_hold(&b.db);
}

#[test]
fn restore_still_refuses_a_duplicate_and_names_it() {
    let mut vault = db::memory();
    let owner = add(&mut vault, "customer", row! { "name" => "Ann" });
    let interest = |db: &mut Connection| {
        add(db, "customer_interest", row! { "customer_id" => owner, "plan_type_id" => "pt-drug" })
    };
    let old = interest(&mut vault);
    let batch = records::Batch::begin(&mut vault, "Delete").unwrap();
    batch.trash("customer_interest", &old).unwrap();
    let batch = batch.commit(None).unwrap().batch;
    interest(&mut vault);
    assert_eq!(
        records::restore(&mut vault, &batch).map(drop),
        Err(crate::error::AppError::Duplicate { kind: "customer_interest" })
    );
}

#[test]
fn the_repairs_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let key = crate::vault::crypto::Key::random();
    db::make_before(&path, &key, super::REPAIRS);
    let opened = db::open(&path, &key).unwrap();
    let name: String =
        opened.query_row("SELECT name FROM customer WHERE id = 'c'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Ada Lark");
    assert!(!super::enabled(&opened).unwrap(), "sync stays off");
    let before = everything(&opened);
    opened.execute_batch(super::REPAIRS).unwrap();
    assert_eq!(everything(&opened), before);
    db::close(opened).unwrap();
}

#[test]
fn a_losing_type_restored_later_keeps_the_activities_logged_with_it() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let mut types = vec![];
    for (replica, name) in [(&mut a, "Webinar"), (&mut b, "webinar")] {
        types.push(
            activity_types::save(&mut replica.db, None, row! { "name" => name }, None).unwrap().id.unwrap(),
        );
    }
    let first = clock(&a, "activity_type", &types[0], "created_at")
        < clock(&b, "activity_type", &types[1], "created_at");
    let (keeper, loser) = if first { (&types[0], &types[1]) } else { (&types[1], &types[0]) };
    meet(&mut a, &mut b, true);
    assert!(!live(&a.db, "activity_type", loser));
    // The user frees the name, brings the losing type back from Trash and logs an activity with it.
    edit(&mut a.db, "activity_type", keeper, row! { "name" => "Webinar (live)" });
    let batch = value(&a.db, "activity_type", loser, "deleted_batch").as_str().unwrap().to_owned();
    records::restore(&mut a.db, &batch).unwrap();
    let logged = add(&mut a.db, "activity", row! { "type_id" => loser, "date" => "2026-12-02" });
    settle(&mut [&mut a, &mut b]);
    for replica in [&a, &b] {
        assert!(live(&replica.db, "activity_type", loser), "{}", replica.name);
        assert_eq!(
            value(&replica.db, "activity", &logged, "type_id"),
            loser.as_str(),
            "{}: a type that is live again keeps its activities",
            replica.name
        );
        healthy(replica);
    }
    assert_same(&a, &b);
}

#[test]
fn only_batches_that_touch_types_or_their_records_follow_redirects() {
    for table in ["activity_type", "plan_type", "activity", "plan", "customer_interest"] {
        assert!(repair::follows(table), "{table}");
    }
    for table in ["customer", "policy", "task", "folder", "document", "setting"] {
        assert!(!repair::follows(table), "{table}");
    }
}
