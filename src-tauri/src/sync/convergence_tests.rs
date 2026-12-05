//! Convergence and crash safety (ticket 08).
//!
//! A property test drives 2 to 4 replicas with random commands: creates, edits, trash, restore, purge,
//! undo, type renames, folder moves, protected values and settings. They sync through a fake cloud that
//! drops, duplicates, reorders and delays records, and devices crash between a commit and its send,
//! between a send and its answer, between a fetch and its apply, and inside an apply. After each run every
//! replica syncs to quiet, and then:
//!
//! - every replica holds the same synced rows and clocks (`assert_same`), ignoring device-only tables
//!   and `version`;
//! - no foreign key or uniqueness rule is broken and the folder tree has no cycle;
//! - no edit is lost: for every register any replica ever held, the final clock is the newest one seen and
//!   the final value is the one written with it, or the row was purged and left a tombstone;
//! - no edit applies twice: one clock never carried two values, and applying the whole cloud again changes
//!   nothing on any replica.
//!
//! `NURA_SYNC_CASES`, `NURA_SYNC_SEED` and `NURA_SYNC_JOBS` change the case count, seed and process count
//! of the ignored long run.

use std::collections::BTreeMap;

use proptest::{
    prelude::*,
    test_runner::{Config, RngSeed, TestCaseError, TestRunner},
};
use rusqlite::{Connection, types::Value as Sql};

use super::{
    classes::{self, PURGED},
    fake_cloud::{Delivery, Fail, FakeCloud, Fate, Replica, shared_keys},
    hlc::Hlc,
    keys::Zone,
    merge_tests::{everything, synced},
    record,
    repair_tests::rules_hold,
    trash_tests::keys_hold,
};
use crate::{
    error::AppError,
    records::{self, activities, activity_types, customers, documents, policies, protected, settings},
    row,
    vault::seal::{Sealer, test_sealer},
};

/// Kinds of records the commands make and pick from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Customer,
    Policy,
    Type,
    Activity,
    Folder,
}

/// One step of a run. Device and record numbers are taken modulo what exists, so every list of steps is
/// valid, and a shrunk failure reads as a short script.
#[derive(Debug, Clone)]
enum Op {
    AddCustomer {
        on: usize,
    },
    EditCustomer {
        on: usize,
        customer: usize,
        field: usize,
        value: u8,
    },
    AddPolicy {
        on: usize,
        customer: usize,
        active: bool,
    },
    StartPolicy {
        on: usize,
        policy: usize,
    },
    AddType {
        on: usize,
        name: usize,
    },
    RenameType {
        on: usize,
        kind: usize,
        name: usize,
    },
    LogActivity {
        on: usize,
        kind: usize,
        customer: usize,
    },
    AddFolder {
        on: usize,
        parent: Option<usize>,
    },
    MoveFolder {
        on: usize,
        folder: usize,
        parent: Option<usize>,
    },
    Trash {
        on: usize,
        what: Kind,
        pick: usize,
    },
    Restore {
        on: usize,
        pick: usize,
    },
    Purge {
        on: usize,
        pick: usize,
        passphrase: bool,
    },
    Undo {
        on: usize,
        back: usize,
    },
    Protect {
        on: usize,
        customer: usize,
        value: Option<u8>,
    },
    /// Sets a customer's plan type interests to the built-in types in the bit mask.
    Interests {
        on: usize,
        customer: usize,
        types: u8,
    },
    Setting {
        on: usize,
        value: Option<u8>,
    },
    Push {
        on: usize,
        fates: Vec<Fate>,
    },
    Pull {
        on: usize,
        how: Delivery,
    },
    Restart {
        on: usize,
    },
}

const TYPE_NAMES: [&str; 3] = ["Webinar", "webinar", "Seminar"];
const THEMES: [&str; 3] = ["light", "dark", "system"];
const FIELDS: [&str; 3] = ["name", "phone", "notes"];
const PLAN_TYPES: [&str; 4] = ["pt-advantage", "pt-drug", "pt-ltc", "pt-supplement"];

fn fate() -> impl Strategy<Value = Fate> {
    prop_oneof![
        6 => Just(Fate::Deliver),
        2 => Just(Fate::Drop),
        1 => Just(Fate::LoseAck),
        1 => Just(Fate::Crash),
    ]
}

fn delivery() -> impl Strategy<Value = Delivery> {
    let fail = prop_oneof![
        6 => Just(Fail::None),
        1 => Just(Fail::Lost),
        1 => Just(Fail::BeforeApply),
        2 => (0usize..8).prop_map(Fail::InApply),
    ];
    let share = prop_oneof![2 => Just(None), 1 => any::<u8>().prop_map(Some)];
    let shuffle = prop_oneof![1 => Just(0u64), 1 => any::<u64>()];
    (share, shuffle, 0usize..4, fail).prop_map(|(share, shuffle, repeat, fail)| Delivery {
        share,
        shuffle,
        repeat,
        fail,
    })
}

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![
        Just(Kind::Customer),
        Just(Kind::Policy),
        Just(Kind::Type),
        Just(Kind::Activity),
        Just(Kind::Folder)
    ]
}

fn op() -> impl Strategy<Value = Op> {
    let on = 0usize..4;
    let pick = 0usize..8;
    prop_oneof![
        3 => on.clone().prop_map(|on| Op::AddCustomer { on }),
        3 => (on.clone(), pick.clone(), 0..FIELDS.len(), 0u8..4)
            .prop_map(|(on, customer, field, value)| Op::EditCustomer { on, customer, field, value }),
        2 => (on.clone(), pick.clone(), any::<bool>())
            .prop_map(|(on, customer, active)| Op::AddPolicy { on, customer, active }),
        1 => (on.clone(), pick.clone()).prop_map(|(on, policy)| Op::StartPolicy { on, policy }),
        2 => (on.clone(), 0..TYPE_NAMES.len()).prop_map(|(on, name)| Op::AddType { on, name }),
        1 => (on.clone(), pick.clone(), 0..TYPE_NAMES.len())
            .prop_map(|(on, kind, name)| Op::RenameType { on, kind, name }),
        2 => (on.clone(), pick.clone(), pick.clone())
            .prop_map(|(on, kind, customer)| Op::LogActivity { on, kind, customer }),
        2 => (on.clone(), proptest::option::of(pick.clone())).prop_map(|(on, parent)| Op::AddFolder { on, parent }),
        2 => (on.clone(), pick.clone(), proptest::option::of(pick.clone()))
            .prop_map(|(on, folder, parent)| Op::MoveFolder { on, folder, parent }),
        4 => (on.clone(), kind(), pick.clone()).prop_map(|(on, what, pick)| Op::Trash { on, what, pick }),
        2 => (on.clone(), pick.clone()).prop_map(|(on, pick)| Op::Restore { on, pick }),
        3 => (on.clone(), pick.clone(), any::<bool>())
            .prop_map(|(on, pick, passphrase)| Op::Purge { on, pick, passphrase }),
        1 => (on.clone(), 0usize..4).prop_map(|(on, back)| Op::Undo { on, back }),
        1 => (on.clone(), pick.clone(), proptest::option::of(0u8..4))
            .prop_map(|(on, customer, value)| Op::Protect { on, customer, value }),
        1 => (on.clone(), proptest::option::of(0u8..3)).prop_map(|(on, value)| Op::Setting { on, value }),
        2 => (on.clone(), pick.clone(), 0u8..16)
            .prop_map(|(on, customer, types)| Op::Interests { on, customer, types }),
        6 => (on.clone(), proptest::collection::vec(fate(), 0..4)).prop_map(|(on, fates)| Op::Push { on, fates }),
        6 => (on.clone(), delivery()).prop_map(|(on, how)| Op::Pull { on, how }),
        1 => on.prop_map(|on| Op::Restart { on }),
    ]
}

/// A run: how many devices, and what happens.
fn script() -> impl Strategy<Value = (usize, Vec<Op>)> {
    (2usize..=4, proptest::collection::vec(op(), 1..80))
}

/// A register: a row (`table/id`) and the clock name its columns go under.
type Register = (String, String);

/// The registers a device or the cloud holds: each with its clock and values.
type Registers = BTreeMap<Register, (String, Vec<Sql>)>;

/// Who holds a value: a replica by its number, or the cloud.
const CLOUD: usize = usize::MAX;

/// The newest write seen for one register, and who still holds it.
struct Newest {
    at: String,
    values: Vec<Sql>,
    holders: std::collections::BTreeSet<usize>,
}

/// The newest write seen for each register, and the clocks each holder last had.
#[derive(Default)]
struct Seen {
    newest: BTreeMap<Register, Newest>,
    last: BTreeMap<usize, Registers>,
}

/// The registers of every synced row, with their clocks and values.
fn registers(db: &Connection) -> Registers {
    let mut out = BTreeMap::new();
    for (row, (values, clocks)) in synced(db) {
        let Ok(clocks) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&clocks) else {
            continue;
        };
        for (name, at) in clocks {
            if name == PURGED {
                continue;
            }
            let columns: Vec<Sql> = values
                .iter()
                .filter(|(column, _)| classes::register(column) == name)
                .map(|(_, value)| value.clone())
                .collect();
            if columns.is_empty() {
                // A derived column while unpinned, or a column this check doesn't compare.
                continue;
            }
            out.insert((row.clone(), name), (at.as_str().unwrap_or_default().to_owned(), columns));
        }
    }
    out
}

/// The registers of every live record in the cloud, as `registers` reads them from a vault.
fn cloud_registers(replica: &Replica) -> Result<Registers, TestCaseError> {
    let zone = replica.keys.zone_name(Zone::Data);
    let mut out = BTreeMap::new();
    for (name, stored) in replica.cloud.changes_since(&zone, 0).0 {
        let record = record::open(&replica.keys, &zone, &name, &stored.bytes)
            .map_err(|e| TestCaseError::fail(format!("open: {e:?}")))?;
        let Some(spec) = classes::table(&record.table) else { continue };
        if record.tombstone.is_some() {
            continue;
        }
        let row = format!("{}/{}", record.table, record.id);
        for (name, at) in &record.clocks {
            let values: Vec<Sql> = record
                .values
                .iter()
                .filter(|(c, _)| spec.class(c) == Some(classes::Class::Sync) && classes::register(c) == name)
                .filter_map(|(_, v)| v.to_sql())
                .collect();
            if name != PURGED && !values.is_empty() {
                out.insert((row.clone(), name.clone()), (at.encode(), values));
            }
        }
    }
    Ok(out)
}

impl Seen {
    /// Takes in what one holder has now. One clock must never carry two different values, and a row a
    /// holder kept must never go back to an older clock. A holder that loses a row, by a purge, stops
    /// holding its values.
    fn look(&mut self, holder: usize, name: &str, now: Registers) -> Result<(), TestCaseError> {
        let before = self.last.remove(&holder).unwrap_or_default();
        let rows: std::collections::BTreeSet<&String> = now.keys().map(|(row, _)| row).collect();
        for (register, (at, values)) in &now {
            if let Some((was, _)) = before.get(register)
                && at < was
                && holder != CLOUD
            {
                return Err(TestCaseError::fail(format!(
                    "{} on {name} went back from clock {was} to {at} for {}",
                    register.0, register.1
                )));
            }
            match self.newest.get_mut(register) {
                Some(known) if known.at == *at && known.values != *values => {
                    return Err(TestCaseError::fail(format!(
                        "{} on {name} holds {values:?} under clock {at}, which another holder had as {:?}",
                        register.0, known.values
                    )));
                }
                Some(known) if known.at == *at => {
                    known.holders.insert(holder);
                }
                Some(known) if known.at > *at => {
                    known.holders.remove(&holder);
                }
                _ => {
                    let holders = std::collections::BTreeSet::from([holder]);
                    self.newest
                        .insert(register.clone(), Newest { at: at.clone(), values: values.clone(), holders });
                }
            }
        }
        // Rows this holder no longer has.
        for (register, known) in &mut self.newest {
            if !rows.contains(&register.0) {
                known.holders.remove(&holder);
            }
        }
        self.last.insert(holder, now);
        Ok(())
    }

    fn replica(&mut self, at: usize, replica: &Replica) -> Result<(), TestCaseError> {
        self.look(at, &replica.name, registers(&replica.db))?;
        self.look(CLOUD, "the cloud", cloud_registers(replica)?)
    }
}

/// One run's devices, what they made, and what was seen.
struct World {
    replicas: Vec<Replica>,
    sealer: Sealer,
    ids: BTreeMap<Kind, Vec<String>>,
    /// Batches each device made, newest last, for undo.
    batches: Vec<Vec<String>>,
    seen: Seen,
    made: usize,
}

impl World {
    fn new(devices: usize) -> Self {
        let cloud = FakeCloud::new();
        let identity = shared_keys();
        let names = ["Mac", "iPhone", "iPad", "Mac mini"];
        let mut replicas: Vec<Replica> =
            names.iter().take(devices).map(|n| Replica::new(n, &cloud, &identity)).collect();
        let all: Vec<(u64, String)> = replicas.iter().map(|r| (r.device(), r.name.clone())).collect();
        for replica in &mut replicas {
            replica.devices.extend(all.iter().cloned());
        }
        // The built-in types have the same ids on every device.
        let built_in: Vec<String> = replicas[0]
            .db
            .prepare("SELECT id FROM activity_type ORDER BY id")
            .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        Self {
            replicas,
            sealer: test_sealer().0,
            ids: BTreeMap::from([(Kind::Type, built_in)]),
            batches: vec![vec![]; devices],
            seen: Seen::default(),
            made: 0,
        }
    }

    /// The `n`-th record of a kind that the device holds live, counting in the order the records were made.
    fn pick(&self, on: usize, kind: Kind, n: usize) -> Option<String> {
        let db = &self.replicas[on].db;
        let sql = format!("SELECT count(*) FROM {} WHERE id = ?1 AND deleted_at IS NULL", table_of(kind));
        let held: Vec<&String> = self
            .ids
            .get(&kind)?
            .iter()
            .filter(|id| records::count(db, &sql, [id]).is_ok_and(|n| n > 0))
            .collect();
        (!held.is_empty()).then(|| held[n % held.len()].clone())
    }

    /// Batches in Trash on a device, in the order the records they hold were made.
    fn trash_batches(&self, on: usize) -> Vec<String> {
        let db = &self.replicas[on].db;
        let mut out: Vec<String> = vec![];
        for (kind, ids) in &self.ids {
            let table = table_of(*kind);
            for id in ids {
                let batch: Option<String> = db
                    .query_row(&format!("SELECT deleted_batch FROM {table} WHERE id = ?1"), [id], |r| {
                        r.get(0)
                    })
                    .ok()
                    .flatten();
                if let Some(batch) = batch
                    && !out.contains(&batch)
                {
                    out.push(batch);
                }
            }
        }
        out
    }

    fn next_name(&mut self) -> usize {
        self.made += 1;
        self.made
    }

    /// Runs one step. A refusal the app would show the user is fine; anything else fails the run.
    fn run(&mut self, step: &Op) -> Result<(), TestCaseError> {
        let devices = self.replicas.len();
        let on = match step {
            Op::AddCustomer { on }
            | Op::EditCustomer { on, .. }
            | Op::AddPolicy { on, .. }
            | Op::StartPolicy { on, .. }
            | Op::AddType { on, .. }
            | Op::RenameType { on, .. }
            | Op::LogActivity { on, .. }
            | Op::AddFolder { on, .. }
            | Op::MoveFolder { on, .. }
            | Op::Trash { on, .. }
            | Op::Restore { on, .. }
            | Op::Purge { on, .. }
            | Op::Undo { on, .. }
            | Op::Protect { on, .. }
            | Op::Interests { on, .. }
            | Op::Setting { on, .. }
            | Op::Push { on, .. }
            | Op::Pull { on, .. }
            | Op::Restart { on } => on % devices,
        };
        let done = self.act(on, step);
        match done {
            Ok(Some((kind, id, batch))) => {
                if let Some(kind) = kind {
                    self.ids.entry(kind).or_default().push(id);
                }
                if let Some(batch) = batch {
                    self.batches[on].push(batch);
                }
            }
            Ok(None) => {}
            Err(
                AppError::NotFound
                | AppError::Conflict
                | AppError::InUse { .. }
                | AppError::Duplicate { .. }
                | AppError::ParentInTrash
                | AppError::Invalid { .. },
            ) => {}
            Err(error) => {
                return Err(TestCaseError::fail(format!(
                    "{step:?} on {}: {error:?}",
                    self.replicas[on].name
                )));
            }
        }
        // A cycle in the folder tree would hang the next folder move, which walks up from the new parent.
        no_folder_cycle(&self.replicas[on].db)
            .map_err(|e| TestCaseError::fail(format!("after {step:?} on {}: {e}", self.replicas[on].name)))?;
        self.seen.replica(on, &self.replicas[on])
    }

    /// What a step made: its kind and id when it made a record, and its batch when undo can take it.
    #[allow(clippy::type_complexity)]
    fn act(
        &mut self,
        on: usize,
        step: &Op,
    ) -> crate::error::Result<Option<(Option<Kind>, String, Option<String>)>> {
        let made = |kind: Kind, receipt: records::Receipt| {
            Some((Some(kind), receipt.id.unwrap_or_default(), Some(receipt.batch)))
        };
        let edited = |receipt: records::Receipt| Some((None, String::new(), Some(receipt.batch)));
        let missing = crate::error::AppError::NotFound;
        Ok(match step {
            Op::AddCustomer { .. } => {
                let n = self.next_name();
                let db = &mut self.replicas[on].db;
                made(
                    Kind::Customer,
                    customers::save(db, None, row! { "name" => format!("Person {n}") }, None, None)?,
                )
            }
            Op::EditCustomer { customer, field, value, .. } => {
                let id = self.pick(on, Kind::Customer, *customer).ok_or(missing)?;
                let text = match FIELDS[*field] {
                    "name" => format!("Name {value}"),
                    "phone" => format!("555 010{value}"),
                    _ => format!("Note {value}"),
                };
                let patch = row! { FIELDS[*field] => text };
                edited(customers::save(&mut self.replicas[on].db, Some(id), patch, None, None)?)
            }
            Op::AddPolicy { customer, active, .. } => {
                let id = self.pick(on, Kind::Customer, *customer).ok_or(missing)?;
                let printed = policies::Printed {
                    carrier: "Acme".into(),
                    product: "Gold".into(),
                    plan_type: "MA".into(),
                    effective: Some("2026-01-01".into()),
                    status: if *active { "active" } else { "pending" }.into(),
                    ..policies::Printed::default()
                };
                let batch = records::Batch::begin(&mut self.replicas[on].db, "Add policy")?;
                let policy = policies::create_printed(&batch, &id, &printed)?;
                made(Kind::Policy, batch.commit(Some(policy))?)
            }
            Op::StartPolicy { policy, .. } => {
                let id = self.pick(on, Kind::Policy, *policy).ok_or(missing)?;
                let fields = row! { "effective_date" => "2026-01-01" };
                edited(policies::set_status(&mut self.replicas[on].db, &id, "active", fields, None)?)
            }
            Op::AddType { name, .. } => {
                let patch = row! { "name" => TYPE_NAMES[*name] };
                made(Kind::Type, activity_types::save(&mut self.replicas[on].db, None, patch, None)?)
            }
            Op::RenameType { kind, name, .. } => {
                let id = self.pick(on, Kind::Type, *kind).ok_or(missing)?;
                let patch = row! { "name" => TYPE_NAMES[*name] };
                edited(activity_types::save(&mut self.replicas[on].db, Some(id), patch, None)?)
            }
            Op::LogActivity { kind, customer, .. } => {
                let kind = self.pick(on, Kind::Type, *kind).ok_or(missing)?;
                let mut patch = row! { "type_id" => kind, "date" => "2026-12-01" };
                if let Some(customer) = self.pick(on, Kind::Customer, *customer) {
                    patch.insert("customer_id".into(), customer.into());
                }
                made(Kind::Activity, activities::save(&mut self.replicas[on].db, None, patch, None, None)?)
            }
            Op::AddFolder { parent, .. } => {
                let n = self.next_name();
                let mut patch = row! { "name" => format!("Folder {n}") };
                if let Some(parent) = parent.and_then(|p| self.pick(on, Kind::Folder, p)) {
                    patch.insert("parent_id".into(), parent.into());
                }
                made(Kind::Folder, documents::save_folder(&mut self.replicas[on].db, None, patch, None)?)
            }
            Op::MoveFolder { folder, parent, .. } => {
                let id = self.pick(on, Kind::Folder, *folder).ok_or(missing)?;
                let parent = parent.and_then(|p| self.pick(on, Kind::Folder, p));
                let patch = row! { "parent_id" => parent };
                edited(documents::save_folder(&mut self.replicas[on].db, Some(id), patch, None)?)
            }
            Op::Trash { what, pick, .. } => {
                let id = self.pick(on, *what, *pick).ok_or(missing)?;
                let db = &mut self.replicas[on].db;
                edited(match what {
                    Kind::Customer => customers::delete(db, &id)?,
                    Kind::Policy => policies::delete(db, &id)?,
                    Kind::Type => activity_types::delete(db, &id)?,
                    Kind::Activity => activities::delete(db, &id)?,
                    Kind::Folder => documents::delete_folder(db, &id, "up")?,
                })
            }
            Op::Restore { pick, .. } => {
                let batches = self.trash_batches(on);
                let batch = batches.get(pick % batches.len().max(1)).ok_or(missing)?.clone();
                edited(records::restore(&mut self.replicas[on].db, &batch)?.0)
            }
            Op::Purge { pick, passphrase, .. } => {
                let batches = self.trash_batches(on);
                let batch = batches.get(pick % batches.len().max(1)).ok_or(missing)?.clone();
                records::purge_as(&mut self.replicas[on].db, &batch, *passphrase)?;
                None
            }
            Op::Undo { back, .. } => {
                let mine = &self.batches[on];
                let batch = mine.len().checked_sub(1 + back).map(|at| mine[at].clone()).ok_or(missing)?;
                records::undo(&mut self.replicas[on].db, &batch)?;
                None
            }
            Op::Protect { customer, value, .. } => {
                let id = self.pick(on, Kind::Customer, *customer).ok_or(missing)?;
                let value = value.map(|v| format!("12345678{v}"));
                let db = &mut self.replicas[on].db;
                let batch = records::Batch::begin(db, "Edit customer")?;
                protected::put(&batch, &self.sealer, &id, protected::Field::Ssn, value.as_deref())?;
                edited(batch.commit(None)?)
            }
            Op::Interests { customer, types, .. } => {
                let id = self.pick(on, Kind::Customer, *customer).ok_or(missing)?;
                let chosen: Vec<String> = PLAN_TYPES
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| types & (1 << n) != 0)
                    .map(|(_, t)| (*t).to_owned())
                    .collect();
                edited(customers::save(
                    &mut self.replicas[on].db,
                    Some(id),
                    records::Row::new(),
                    None,
                    Some(chosen),
                )?)
            }
            Op::Setting { value, .. } => {
                let db = &self.replicas[on].db;
                match value {
                    Some(v) => settings::set(db, "theme", THEMES[usize::from(*v) % THEMES.len()])?,
                    None => settings::clear(db, "theme")?,
                }
                None
            }
            Op::Push { fates, .. } => {
                let mut sent = 0;
                let fate = |n: usize| if fates.is_empty() { Fate::Deliver } else { fates[n % fates.len()] };
                self.replicas[on].push_with(fate, &mut sent)?;
                None
            }
            Op::Pull { how, .. } => {
                let mut applied = super::apply::Applied::default();
                self.replicas[on].pull_with(*how, &mut applied)?;
                None
            }
            Op::Restart { .. } => {
                self.replicas[on].restart()?;
                None
            }
        })
    }

    /// Every device syncs, with nothing lost on the way, until nothing is left to send or fetch.
    fn quiet(&mut self) -> Result<(), TestCaseError> {
        for _ in 0..20 {
            for at in 0..self.replicas.len() {
                let replica = &mut self.replicas[at];
                let name = replica.name.clone();
                replica.pull().map_err(|e| TestCaseError::fail(format!("{name} pull: {e:?}")))?;
                replica.push().map_err(|e| TestCaseError::fail(format!("{name} push: {e:?}")))?;
                self.seen.replica(at, &self.replicas[at])?;
            }
            let mut settled = true;
            for replica in &self.replicas {
                let zone = replica.keys.zone_name(Zone::Data);
                let waiting = !replica.cloud.changes_since(&zone, replica.token).0.is_empty();
                let dirty =
                    !super::dirty(&replica.db).map_err(|e| TestCaseError::fail(format!("{e:?}")))?.is_empty();
                settled &= !waiting && !dirty;
            }
            if settled {
                return Ok(());
            }
        }
        Err(TestCaseError::fail("the devices did not reach quiet in 20 rounds"))
    }

    /// The checks after quiet.
    fn check(&mut self) -> Result<(), TestCaseError> {
        let first = &self.replicas[0];
        let expected = synced(&first.db);
        for replica in &self.replicas {
            let parked =
                records::count(&replica.db, "SELECT count(*) FROM sync_parked", []).unwrap_or(u64::MAX);
            prop_assert_eq!(parked, 0, "{} still has parked records", replica.name);
            let actual = synced(&replica.db);
            for key in expected.keys().chain(actual.keys()) {
                prop_assert_eq!(
                    expected.get(key),
                    actual.get(key),
                    "{} differs between {} and {}",
                    key,
                    first.name,
                    replica.name
                );
            }
            keys_hold(&replica.db);
            rules_hold(&replica.db);
            no_folder_cycle(&replica.db)?;
        }
        // No edit lost: the newest write seen for each register is the final one. The only way out is a
        // purge: a row purged before anyone else had its newest values takes them with it.
        let last = registers(&first.db);
        let rows = synced(&first.db);
        for (register, newest) in &self.seen.newest {
            if newest.holders.is_empty() {
                prop_assert!(
                    self.purged(&register.0, None),
                    "{} lost {} without a purge",
                    register.0,
                    register.1
                );
                continue;
            }
            if rows.contains_key(&register.0) {
                let found = last.get(register);
                prop_assert_eq!(
                    found,
                    Some(&(newest.at.clone(), newest.values.clone())),
                    "{} lost its newest write to {}",
                    register.0,
                    register.1
                );
            } else {
                prop_assert!(
                    self.purged(&register.0, Some(&newest.at)),
                    "{} is gone without a purge",
                    register.0
                );
            }
        }
        // A passphrase purge wins everywhere. A row there under the same id was made after it: an
        // automatic rule wrote it again (`records::automatic_id`).
        for replica in &self.replicas {
            let mut query = replica
                .db
                .prepare("SELECT tbl, row_id, purged FROM sync_tombstone WHERE passphrase = 1")
                .map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
            let stones: Vec<(String, String, String)> = query
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .and_then(Iterator::collect)
                .map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
            for (table, id, purged) in stones {
                let row = format!("{table}/{id}");
                if rows.contains_key(&row) {
                    let created = clock(&self.replicas[0], &table, &id, "created_at").map(|c| c.encode());
                    prop_assert!(
                        created.is_some_and(|c| c > purged),
                        "{row} came back after a passphrase purge"
                    );
                }
            }
        }
        // Nothing applies twice: the whole cloud applied again changes nothing anywhere.
        for replica in &mut self.replicas {
            let zone = replica.keys.zone_name(Zone::Data);
            let (changes, _) = replica.cloud.changes_since(&zone, 0);
            let mut again = vec![];
            for (name, stored) in changes {
                again.push(
                    record::open(&replica.keys, &zone, &name, &stored.bytes)
                        .map_err(|e| TestCaseError::fail(format!("{e:?}")))?,
                );
            }
            let before = everything(&replica.db);
            let applied = replica.apply(again).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
            prop_assert_eq!(
                (applied.changed, applied.purged, applied.parked),
                (0, 0, 0),
                "{} changed when the cloud was applied again",
                replica.name
            );
            let after = everything(&replica.db);
            if before != after {
                let gone: Vec<&String> = before.iter().filter(|r| !after.contains(r)).collect();
                let new: Vec<&String> = after.iter().filter(|r| !before.contains(r)).collect();
                return Err(TestCaseError::fail(format!(
                    "{} changed when the cloud was applied again: {gone:?} became {new:?}",
                    replica.name
                )));
            }
        }
        Ok(())
    }

    /// Whether a row that is gone everywhere was purged after the clock `at`: a record row leaves a
    /// tombstone, and another row a removal clock.
    fn purged(&self, row: &str, at: Option<&str>) -> bool {
        let Some((table, id)) = row.split_once('/') else { return false };
        self.replicas.iter().any(|replica| {
            let stone: Option<String> = replica
                .db
                .query_row(
                    "SELECT purged FROM sync_tombstone WHERE tbl = ?1 AND row_id = ?2",
                    [table, id],
                    |r| r.get(0),
                )
                .ok();
            let removed = super::stamps(&replica.db, table, id)
                .ok()
                .flatten()
                .and_then(|s| s.clocks.get(PURGED).and_then(|v| v.as_str()).map(str::to_owned));
            stone.is_some() || removed.is_some_and(|r| at.is_none_or(|at| r.as_str() > at))
        })
    }
}

fn table_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Customer => "customer",
        Kind::Policy => "policy",
        Kind::Type => "activity_type",
        Kind::Activity => "activity",
        Kind::Folder => "folder",
    }
}

fn no_folder_cycle(db: &Connection) -> Result<(), TestCaseError> {
    let parents: BTreeMap<String, Option<String>> = db
        .prepare("SELECT id, parent_id FROM folder")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
    for start in parents.keys() {
        let mut at = Some(start.clone());
        for _ in 0..=parents.len() {
            at = at.and_then(|f| parents.get(&f).cloned().flatten());
        }
        prop_assert!(at.is_none(), "folder {start} is in a cycle");
    }
    Ok(())
}

/// One whole run.
fn converges(devices: usize, steps: &[Op]) -> Result<(), TestCaseError> {
    converged(devices, steps).map(drop)
}

/// One whole run, and the devices at its end.
fn converged(devices: usize, steps: &[Op]) -> Result<World, TestCaseError> {
    let mut world = World::new(devices);
    for (at, replica) in world.replicas.iter().enumerate() {
        world.seen.replica(at, replica)?;
    }
    for step in steps {
        world.run(step)?;
    }
    world.quiet()?;
    world.check()?;
    Ok(world)
}

/// Runs `cases` scripts from `seed`. A failure names the seed, so `NURA_SYNC_SEED` can run it again.
fn run(cases: u32, seed: u64) {
    let config = Config {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        max_shrink_iters: 2_000,
        ..Config::default()
    };
    let mut runner = TestRunner::new(config);
    if let Err(failure) = runner.run(&script(), |(devices, steps)| converges(devices, &steps)) {
        panic!("seed {seed}: {failure}");
    }
}

fn env_number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

/// The CI run: fixed seeds, so a failure here fails the same way on every machine.
#[test]
fn replicas_converge_and_crashes_lose_and_repeat_nothing() {
    for seed in [0x5eed_0008, 0x5eed_0108] {
        run(CI_CASES, seed);
    }
}

/// Cases per CI seed. The whole CI run stays well under a minute in a debug build.
const CI_CASES: u32 = 48;

/// The long run, for a nightly job: `cargo test long_run -- --ignored`. Random seed unless
/// `NURA_SYNC_SEED` is set, 10,000 cases unless `NURA_SYNC_CASES` is.
///
/// The cases split across one process per core (`NURA_SYNC_JOBS` changes that), and job `n` runs from
/// seed + `n`. Processes, not threads: SQLite takes one lock for every allocation in a process, and
/// threads spend their time waiting on it. A failing job prints its own seed, and
/// `NURA_SYNC_SEED=<seed> NURA_SYNC_JOBS=1` runs it again.
#[test]
#[ignore = "long run; see the doc comment"]
fn long_run_replicas_converge_and_crashes_lose_and_repeat_nothing() {
    let cases = env_number("NURA_SYNC_CASES").and_then(|n| u32::try_from(n).ok()).unwrap_or(10_000);
    let seed = env_number("NURA_SYNC_SEED").unwrap_or_else(|| {
        let mut bytes = [0; 8];
        getrandom::getrandom(&mut bytes).expect("a random seed");
        u64::from_le_bytes(bytes)
    });
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let jobs = env_number("NURA_SYNC_JOBS")
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or_else(|| u32::try_from(cores).unwrap_or(1))
        .clamp(1, cases.max(1));
    if jobs == 1 || std::env::var_os(JOB).is_some() {
        run(cases, seed);
        return;
    }
    let me = std::env::current_exe().expect("the test binary");
    let name = concat!(module_path!(), "::long_run_replicas_converge_and_crashes_lose_and_repeat_nothing");
    // The module path starts with the crate name, which the test harness leaves out.
    let name = name.split_once("::").map_or(name, |(_, rest)| rest);
    let children: Vec<_> = (0..jobs)
        .map(|n| {
            let share = cases / jobs + u32::from(n < cases % jobs);
            std::process::Command::new(&me)
                .args([name, "--exact", "--ignored", "--test-threads=1"])
                .env(JOB, "1")
                .env("NURA_SYNC_CASES", share.to_string())
                .env("NURA_SYNC_SEED", seed.wrapping_add(u64::from(n)).to_string())
                .spawn()
                .expect("a job")
        })
        .collect();
    let failed =
        children.into_iter().map(|mut c| c.wait().is_ok_and(|s| s.success())).filter(|ok| !ok).count();
    assert_eq!(failed, 0, "{failed} of {jobs} jobs from seed {seed} failed; each printed its seed");
}

/// Set in a job the long run started, so that it runs its share instead of starting jobs of its own.
const JOB: &str = "NURA_SYNC_JOB";

// Regressions: each test below is a failure the suite found, cut down to the steps that matter.

/// The clock of a register on one replica.
fn clock(replica: &Replica, table: &str, id: &str, register: &str) -> Option<Hlc> {
    let stamps = super::stamps(&replica.db, table, id).ok()??;
    stamps.clocks.get(register).and_then(|v| v.as_str()).and_then(Hlc::parse)
}

fn pair() -> (Replica, Replica) {
    let world = World::new(2);
    let mut replicas = world.replicas.into_iter();
    match (replicas.next(), replicas.next()) {
        (Some(a), Some(b)) => (a, b),
        _ => unreachable!("two replicas"),
    }
}

/// The type name column is `NOCASE`, so the capture trigger saw "Webinar" to "webinar" as no change and
/// gave it no clock. The other device kept the old case, and both held one clock with two values.
#[test]
fn a_change_of_case_in_a_type_name_reaches_the_other_device() {
    let (mut a, mut b) = pair();
    let id = activity_types::save(&mut a.db, None, row! { "name" => "Webinar" }, None).unwrap().id.unwrap();
    super::fake_cloud::settle(&mut [&mut a, &mut b]);
    let before = clock(&a, "activity_type", &id, "name").unwrap();
    activity_types::save(&mut a.db, Some(id.clone()), row! { "name" => "webinar" }, None).unwrap();
    assert!(clock(&a, "activity_type", &id, "name").unwrap() > before);
    super::fake_cloud::settle(&mut [&mut a, &mut b]);
    let name = |r: &Replica| records::image(&r.db, "activity_type", &id).unwrap()["name"].clone();
    assert_eq!((name(&a), name(&b)), ("webinar".into(), "webinar".into()));
}

/// B parked A's activity because its customer hadn't come yet. A then purged the activity, and B fetched
/// the customer and the tombstone together. The tombstone dropped the parked copy, but that copy was
/// already queued in the same apply and was applied after it, so B kept an activity no other device had.
#[test]
fn a_parked_record_purged_in_the_same_apply_stays_gone() {
    let (mut a, mut b) = pair();
    let customer =
        customers::save(&mut a.db, None, row! { "name" => "Ann" }, None, None).unwrap().id.unwrap();
    let patch = row! { "type_id" => "at-call", "date" => "2026-12-01", "customer_id" => customer };
    let receipt = activities::save(&mut a.db, None, patch, None, None).unwrap();
    let activity = receipt.id.unwrap();
    assert_eq!(b.apply(vec![a.record("activity", &activity).unwrap()]).unwrap().parked, 1);
    let deleted = activities::delete(&mut a.db, &activity).unwrap().batch;
    records::purge_as(&mut a.db, &deleted, false).unwrap();
    let tombstone = a.record("activity", &activity).unwrap();
    assert!(tombstone.tombstone.is_some());
    let applied = b.apply(vec![a.record("customer", &customer).unwrap(), tombstone]).unwrap();
    assert_eq!(applied.parked, 0);
    assert_eq!(records::image(&b.db, "activity", &activity), Err(AppError::NotFound));
    let waiting =
        records::count(&b.db, "SELECT count(*) FROM sync_notice WHERE kind = 'waiting'", []).unwrap();
    assert_eq!(waiting, 0, "the purge clears the waiting notice");
}

/// Three devices: one renames the built-in Email type to "Webinar", another renames Consultation to
/// "Webinar", and the first logs an activity with Consultation. Each device had stamped the built-in types
/// with its own creation clock when sync was turned on, so two devices disagreed on which type was made
/// first. Each put a different type in Trash, and their redirects sent the activity back and forth forever.
#[test]
fn two_built_in_types_renamed_to_one_name_keep_one_and_settle() {
    let steps = [
        Op::RenameType { on: 0, kind: 2, name: 0 },
        Op::LogActivity { on: 0, kind: 1, customer: 0 },
        Op::RenameType { on: 1, kind: 1, name: 0 },
    ];
    converges(3, &steps).unwrap();
}

/// B renames a type, deletes it and its Trash expires before B ever sends. A deletes the same type, which
/// is a newer trash clock, so A's row wins over the expiry purge. A took every clock from B's tombstone,
/// though, and sent its own old name under the clock of B's rename. B then held the old name under the
/// clock under which it had held the new one.
///
/// Both orders: B's tombstone reaching A (A kept every clock of the tombstone), and A's row reaching B (B
/// kept the clocks its purged row had left).
#[test]
fn a_row_that_outlives_an_expiry_purge_takes_no_clock_without_its_value() {
    for (purging, other) in [(0, 1), (1, 0)] {
        let steps = [
            Op::RenameType { on: purging, kind: 4, name: 0 },
            Op::Trash { on: purging, what: Kind::Type, pick: 4 },
            Op::Purge { on: purging, pick: 0, passphrase: false },
            Op::Trash { on: other, what: Kind::Type, pick: 4 },
        ];
        converges(2, &steps).unwrap();
    }
}

/// D and B both delete the Meeting type, D restores it, and B's Trash expires after B sent its delete. The
/// Mac had B's delete, with its `updated_at`. D's restore wins over the expiry tombstone, and D sent its
/// row again, without B's `updated_at`. The Mac had nothing to send, so it kept a register no other device
/// had.
#[test]
fn a_device_holding_a_register_newer_than_a_record_sends_it_again() {
    let steps = [
        Op::Push { on: 0, fates: vec![] },
        Op::Trash { on: 3, what: Kind::Type, pick: 5 },
        Op::Trash { on: 1, what: Kind::Type, pick: 5 },
        Op::Restore { on: 3, pick: 0 },
        Op::Push { on: 1, fates: vec![] },
        Op::Push { on: 2, fates: vec![] },
        Op::Purge { on: 1, pick: 0, passphrase: false },
    ];
    for _ in 0..5 {
        converges(4, &steps).unwrap();
    }
}

/// A customer becomes a client, the policy that did it is undone and its batch purged with the passphrase,
/// and the same policy is added again. The status rule writes the same history row again, under the same
/// id (`records::automatic_id`). The iPhone had purged the first one and kept its passphrase tombstone, so
/// it refused the new row as the purged one coming back and sent the tombstone again, and the Mac purged
/// the new row too. The new row is made after the purge, so it is a new row, and every device keeps it.
#[test]
fn a_history_row_written_again_after_a_passphrase_purge_stays() {
    let sync = |on| [Op::Push { on, fates: vec![] }, Op::Pull { on: 1 - on, how: Delivery::default() }];
    let mut steps = vec![Op::AddCustomer { on: 0 }, Op::AddPolicy { on: 0, customer: 0, active: true }];
    steps.extend(sync(0));
    steps.push(Op::Undo { on: 0, back: 0 });
    steps.extend(sync(0));
    steps.push(Op::Purge { on: 0, pick: 0, passphrase: true });
    steps.extend(sync(0));
    steps.push(Op::AddPolicy { on: 0, customer: 0, active: true });
    let world = converged(2, &steps).unwrap();
    for replica in &world.replicas {
        let purged = "SELECT count(*) FROM sync_tombstone WHERE tbl = 'status_history' AND passphrase = 1";
        assert_eq!(
            records::count(&replica.db, purged, []).unwrap(),
            1,
            "{} purged the first row",
            replica.name
        );
        let back = "SELECT count(*) FROM status_history h JOIN sync_tombstone t
             ON t.tbl = 'status_history' AND t.row_id = h.id WHERE h.deleted_at IS NULL";
        assert_eq!(
            records::count(&replica.db, back, []).unwrap(),
            1,
            "{} keeps the new history row",
            replica.name
        );
    }
}

/// The case the long run found for the test above (seed 10140061719746), as it shrank: the iPhone writes
/// the history row again before it ever sends the purge.
#[test]
fn a_history_row_written_again_before_the_purge_is_sent_stays() {
    let steps = [
        Op::AddCustomer { on: 1 },
        Op::AddPolicy { on: 1, customer: 0, active: true },
        Op::Interests { on: 1, customer: 0, types: 0 },
        Op::Undo { on: 1, back: 1 },
        Op::Trash { on: 1, what: Kind::Type, pick: 0 },
        Op::Purge { on: 1, pick: 2, passphrase: true },
        Op::AddPolicy { on: 1, customer: 0, active: true },
    ];
    converges(2, &steps).unwrap();
}

/// The Mac adds a "Webinar" type and logs an activity with it. The iPhone renames the built-in Follow-up
/// type to "Webinar" and gets the Mac's type before the activity: Follow-up was made first, so it keeps
/// the name, the Mac's type goes to Trash, and the iPhone notes that its records move to Follow-up. Then
/// the Mac purges Follow-up. When the activity reached the iPhone, it was moved to a type that was gone,
/// so it waited for good there, while the Mac kept it. Found by the long run (seeds 75303663964457 and
/// 75303663964462, shrunk).
#[test]
fn a_record_of_a_type_whose_winner_was_purged_stays_with_its_type() {
    let steps = [
        Op::AddType { on: 0, name: 0 },
        Op::Push { on: 0, fates: vec![] },
        Op::LogActivity { on: 0, kind: 6, customer: 0 },
        Op::RenameType { on: 1, kind: 4, name: 0 },
        Op::Pull { on: 1, how: Delivery::default() },
        Op::Trash { on: 0, what: Kind::Type, pick: 4 },
        Op::Purge { on: 0, pick: 0, passphrase: false },
    ];
    let world = converged(2, &steps).unwrap();
    for replica in &world.replicas {
        let live = "SELECT count(*) FROM activity WHERE deleted_at IS NULL";
        assert_eq!(records::count(&replica.db, live, []).unwrap(), 1, "{} keeps the activity", replica.name);
    }
    let steps = [
        Op::AddType { on: 0, name: 0 },
        Op::Push { on: 0, fates: vec![] },
        Op::Trash { on: 1, what: Kind::Type, pick: 1 },
        Op::RenameType { on: 3, kind: 7, name: 0 },
        Op::Pull { on: 1, how: Delivery::default() },
        Op::Purge { on: 1, pick: 0, passphrase: false },
        Op::LogActivity { on: 1, kind: 5, customer: 0 },
        Op::Push { on: 3, fates: vec![] },
    ];
    converges(4, &steps).unwrap();
}

/// The Mac mini parks the iPhone's activity, whose type it purged. In one later fetch, the activity's
/// tombstone drops the parked copy, and a status history row whose customer was purged is parked and
/// takes the freed id in `sync_parked`. The activity's old queued copy then took that id as its own: it
/// deleted the status history row's parked copy, failed again, and put back a waiting notice for a
/// record that was gone. Found by the long run (seeds 76523059568586 and 76523059568590, shrunk).
#[test]
fn a_parked_record_dropped_by_a_purge_leaves_the_parked_id_to_its_new_owner() {
    let steps = [
        Op::AddCustomer { on: 0 },
        Op::Push { on: 0, fates: vec![Fate::Deliver, Fate::Drop] },
        Op::Trash { on: 3, what: Kind::Type, pick: 2 },
        Op::LogActivity { on: 1, kind: 2, customer: 0 },
        Op::Push { on: 1, fates: vec![Fate::Deliver] },
        Op::Pull { on: 1, how: Delivery::default() },
        Op::Purge { on: 3, pick: 0, passphrase: false },
        Op::Pull { on: 3, how: Delivery::default() },
        Op::Trash { on: 1, what: Kind::Customer, pick: 0 },
        Op::Purge { on: 1, pick: 0, passphrase: false },
        Op::Push { on: 3, fates: vec![] },
    ];
    let world = converged(4, &steps).unwrap();
    for replica in &world.replicas {
        let waiting = "SELECT count(*) FROM sync_notice WHERE kind = 'waiting'";
        assert_eq!(records::count(&replica.db, waiting, []).unwrap(), 0, "{}", replica.name);
    }
}

/// An undo put a folder back under its old parent, which had since moved below it. The folder tree then
/// had a loop, and the next folder move on that device walked it forever. Found by the long run (seed
/// 76523059568594, which hung until each step checked for a loop, and then shrank to this).
#[test]
fn an_undo_that_would_close_a_folder_loop_is_refused() {
    let steps = [
        Op::AddFolder { on: 1, parent: None },
        Op::AddFolder { on: 1, parent: Some(0) },
        Op::MoveFolder { on: 1, folder: 1, parent: None },
        Op::MoveFolder { on: 1, folder: 0, parent: Some(1) },
        Op::Undo { on: 1, back: 1 },
        Op::MoveFolder { on: 1, folder: 0, parent: Some(1) },
    ];
    converges(2, &steps).unwrap();
}

/// The golden records of every past format (ticket 04) apply here too, and give the same vault whether a
/// device gets them one at a time in either order or all in one fetch.
#[test]
fn golden_records_of_every_format_apply_the_same_in_any_order() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sync-fixtures");
    let mut formats = 0;
    for dir in std::fs::read_dir(root).unwrap() {
        let dir = dir.unwrap().path();
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let vault: [u8; 32] =
            hex::decode(manifest["vault_key"].as_str().unwrap()).unwrap().try_into().unwrap();
        let keys = super::keys::SyncKeys::derive(
            &crate::vault::crypto::Key::from_bytes(&vault),
            manifest["vault_id"].as_str().unwrap(),
            u32::try_from(manifest["generation"].as_u64().unwrap()).unwrap(),
        );
        let golden: Vec<record::Record> = manifest["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let bytes = std::fs::read(dir.join(entry["file"].as_str().unwrap())).unwrap();
                record::open(&keys, entry["zone"].as_str().unwrap(), entry["name"].as_str().unwrap(), &bytes)
                    .unwrap()
            })
            .collect();
        let world = World::new(3);
        let mut replicas = world.replicas;
        for record in golden.iter().cloned() {
            replicas[0].apply(vec![record]).unwrap();
        }
        for record in golden.iter().rev().cloned() {
            replicas[1].apply(vec![record]).unwrap();
        }
        replicas[2].apply(golden.clone()).unwrap();
        // The replicas never sync with each other here, so only the fixture's rows compare: each device
        // stamped its own built-in rows when sync was turned on.
        let rows: std::collections::BTreeSet<String> =
            golden.iter().map(|r| format!("{}/{}", r.table, r.id)).collect();
        let fixture_rows = |db: &Connection| {
            let mut all = synced(db);
            all.retain(|row, _| rows.contains(row));
            all
        };
        let expected = fixture_rows(&replicas[0].db);
        assert!(expected.contains_key("customer/c-fixture"), "the fixture applied");
        // Its folder names a parent outside the fixture, so the folder and the documents in it wait.
        let waiting = parked_rows(&replicas[0].db);
        for replica in &replicas {
            assert_eq!(fixture_rows(&replica.db), expected, "{} in {}", replica.name, dir.display());
            assert_eq!(parked_rows(&replica.db), waiting, "{} in {}", replica.name, dir.display());
            keys_hold(&replica.db);
        }
        formats += 1;
    }
    assert!(formats > 0);
}

/// The rows a device holds parked, sorted.
fn parked_rows(db: &Connection) -> Vec<(String, String, String)> {
    let mut rows: Vec<(String, String, String)> = db
        .prepare("SELECT tbl, row_id, reason FROM sync_parked")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap();
    rows.sort();
    rows
}

/// The Mac puts a type in Trash and its Trash expires before it sends anything. Meanwhile the iPhone,
/// which still has the type live, logs an activity with it. The expiry tombstone reached the iPhone and
/// replayed the purge there, and since an activity can't be without its type, the activity was purged
/// with it: a new record lost on every device, though a local purge of a type in use is refused. The
/// iPhone now keeps the type, as its local purge would, and sends it again over the tombstone.
#[test]
fn an_expiry_purge_of_a_type_keeps_it_for_an_activity_logged_offline_elsewhere() {
    // The activity reaches the Mac after the tombstone has left it, or before: then it waits there for
    // its type.
    let early = [Op::Push { on: 1, fates: vec![] }, Op::Pull { on: 0, how: Delivery::default() }];
    for (passphrase, activity_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut steps = vec![
            Op::Trash { on: 0, what: Kind::Type, pick: 0 },
            Op::Purge { on: 0, pick: 0, passphrase },
            Op::LogActivity { on: 1, kind: 0, customer: 0 },
        ];
        if activity_first {
            steps.extend(early.iter().cloned());
        }
        let world = converged(2, &steps).unwrap();
        for replica in &world.replicas {
            let activities = records::count(&replica.db, "SELECT count(*) FROM activity", []).unwrap();
            // A passphrase purge always wins, and takes what needs the row with it.
            let expected = u64::from(!passphrase);
            assert_eq!(activities, expected, "{} with passphrase {passphrase}", replica.name);
        }
    }
}
