//! Runs every registered Tauri command against a fixture vault with sync on, and checks that every synced
//! column a command changed got a clock newer than any before the command, in a row marked dirty.
//!
//! The list of commands comes from `build.rs`, the same list the app registers, so a new command fails
//! this test until it is run here or listed in `NOT_RUN` with a reason.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    future::Future,
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Instant,
};

use rusqlite::{Connection, types::Value as Sql};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tauri::{Manager, test::MockRuntime};

use super::classes::{self, Class, Key, PURGED, register};
use crate::{
    ai::{self, insights, sent, transport},
    app::Shared,
    error::Result,
    records::{
        self, activities, activity_types, cms, commands, consent, counties, csv, customers, documents,
        events, linking, matching, merge, money, plan_types, plans, policies, protected, reports, settings,
        tasks, timeline, today, trash, visits,
    },
    reminders, row, scan,
    vault::{self, Vault, attempts::now, backup},
};

const REGISTERED: &[&str] = include!(concat!(env!("OUT_DIR"), "/commands.rs"));

/// Commands this test does not call, and why. Where one writes to the vault, the test calls the same
/// function the command calls, and checks that instead.
const NOT_RUN: &[(&str, &str)] = &[
    ("window_close", "needs a real window; no vault access"),
    ("window_close_heard", "no vault access"),
    ("sync_turn_on", "needs a build with the iCloud entitlement; transport_tests run `Link::turn_on`"),
    ("sync_pair_available", "reads the build's entitlement only"),
    (
        "sync_pair_offer",
        "needs iCloud for the rendezvous; pairing_tests run `Offer` on a fake one; no vault write",
    ),
    ("sync_pair_offer_poll", "needs iCloud for the rendezvous; no vault access"),
    ("sync_pair_offer_confirm", "needs iCloud; reads keys.json only, pairing_tests run `Offer::confirm`"),
    ("sync_pair_cancel", "needs iCloud for the rendezvous; no vault access"),
    ("sync_pair_scan", "opens the camera; no vault access"),
    ("sync_pair_paste", "reads the iOS clipboard; no vault access"),
    ("sync_pair_join", "needs iCloud and a device with no vault; pairing_tests run `Joining`"),
    ("sync_pair_join_poll", "needs iCloud for the rendezvous; no vault access"),
    (
        "sync_pair_join_finish",
        "needs iCloud and a device with no vault; pairing_tests run `join_finish`, which stamps nothing",
    ),
    (
        "sync_keys_reset",
        "needs iCloud for the re-key record; rekey_tests run `rekey::reset`, which stamps the re-sealed \
         values and file key wraps and changes no other value",
    ),
    ("sync_pair_again", "moves the whole vault aside; rekey_tests run `set_aside`; no synced write"),
    ("sync_recovery_on", "needs iCloud for the record; writes the device-only keyring"),
    ("sync_recovery_off", "needs iCloud for the record; writes the device-only keyring"),
    ("sync_recovery_restore", "needs iCloud and a device with no vault; rekey_tests run `recovery::restore`"),
    ("vault_lock", "takes a Wry AppHandle to close windows; the test locks the vault the same way"),
    ("vault_unlock_touch", "needs Touch ID; unlocks like vault_unlock_passphrase, which runs"),
    ("vault_enable_touch", "needs Touch ID; writes keys.json only"),
    ("vault_disable_touch", "needs Touch ID enrolled; writes keys.json only"),
    ("vault_reset_passphrase", "needs Touch ID; writes keys.json only"),
    ("settings_get", "takes a Wry AppHandle for the window theme; the test reads the same prefs"),
    ("settings_save", "takes a Wry AppHandle for the window theme; the test saves through settings::save"),
    (
        "document_pick",
        "opens a system panel; the test gets tokens from document_dropped, which shares the code",
    ),
    ("document_export_choose", "opens a system panel; reads only"),
    (
        "document_camera",
        "opens the iOS document camera; the test gets tokens from document_dropped, which shares the code",
    ),
    ("cms_files_pick", "opens a system panel; keeps a path in memory only"),
    ("backup_choose_folder", "opens a system panel; the test sets the folder through schedule::set_folder"),
    ("restore_choose", "opens a system panel; restore_choose_known, which runs, shares the code"),
    (
        "restore_run",
        "swaps in a whole database, so no trigger can see it; re-stamping after a swap is the spec's \
         'Backup and snapshot restore' step",
    ),
    ("replaced_return", "swaps in a whole database, as restore_run"),
    ("snapshot_restore", "swaps in a whole database, as restore_run"),
    ("protected_copy", "writes the system pasteboard; no vault write"),
    ("mailing_export", "opens a save panel; reads only"),
    ("export_list", "opens a save panel; reads only"),
    ("report_pdf", "opens a save panel; reads only"),
    ("retirement_pdf", "opens a save panel; reads only"),
    ("report_email", "opens the mail app's compose window; reads only"),
    ("report_email_fallback", "opens a save panel and a new email; reads only"),
    ("reminder_allow", "asks the system for notification permission; no vault write"),
    ("cms_download_check", "downloads from cms.gov; writes device-only CMS tables"),
    ("cms_download_accept", "downloads from cms.gov; writes device-only CMS tables"),
    ("scan_devices", "needs scanner hardware; no vault write"),
    ("scan_devices_close", "needs scanner hardware; no vault write"),
    ("scan_scanner_start", "needs scanner hardware; writes device-only scan tables"),
    ("scan_camera", "needs a camera; writes device-only scan tables"),
    ("ai_key_connect", "opens the system browser; keeps a verifier in Swift's memory only; no vault access"),
    (
        "ai_key_save",
        "asks openrouter.ai and writes this device's Keychain; ai::key::tests run `key::save` on a fake; no \
         vault write",
    ),
    ("ai_key_status", "asks openrouter.ai; reads the Keychain only; no vault access"),
    ("ai_key_remove", "deletes a Keychain item; no vault access"),
    (
        "ai_send",
        "starts a turn that asks openrouter.ai on its own thread; the test runs `agent::submit`, which stores \
         the message, and ai::agent::tests run the turn on a fake transport",
    ),
    (
        "ai_confirm",
        "carries a turn on to openrouter.ai on its own thread; the test runs `agent::decide`, which runs the \
         confirmed action and stores the answer; ai::tools::actions::tests run each action",
    ),
    (
        "ai_research",
        "sends a confirmed web search to openrouter.ai on its own thread; ai::agent::tests run `agent::search` \
         and `agent::research` on a fake transport, which store the search's cited results as the call's answer",
    ),
    ("ai_models", "asks openrouter.ai for the model and ZDR lists; no vault access"),
    (
        "insights_narrate",
        "asks openrouter.ai for the week's narration; ai::insights::narrate::tests run `narrate` on a fake \
         transport, which writes the digest row's narration and narrated_by",
    ),
];

const PHRASE: &str = "orchard teacup sunday";

type Rows = BTreeMap<(String, String), BTreeMap<String, Sql>>;

/// Every synced row, by table and row name.
fn dump(db: &Connection) -> Rows {
    let mut out = Rows::new();
    for table in classes::SYNCED {
        let mut query = db.prepare(&format!("SELECT * FROM {}", table.name)).unwrap();
        let names: Vec<String> = query.column_names().map(str::to_owned).collect();
        let mut rows = query.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let mut values = BTreeMap::new();
            for (index, name) in names.iter().enumerate() {
                values.insert(name.clone(), row.get::<_, Sql>(index).unwrap());
            }
            let text = |c: &str| match &values[c] {
                Sql::Text(t) => t.clone(),
                _ => String::new(),
            };
            let key = match table.key {
                Key::Column(c) => text(c),
                Key::Pair(a, b) => format!("{}/{}", text(a), text(b)),
            };
            if table.syncs_key(&key) {
                out.insert((table.name.to_owned(), key), values);
            }
        }
    }
    out
}

/// What a command changed that sync must send, as (table, row, clock name).
fn changes(before: &Rows, after: &Rows) -> Vec<(String, String, String)> {
    let mut out = vec![];
    for ((table, key), row) in after {
        let Some(class_of) = classes::table(table) else { continue };
        let old = before.get(&(table.clone(), key.clone()));
        let pinned = |r: &BTreeMap<String, Sql>| r.get("status_pinned") == Some(&Sql::Integer(1));
        for (column, value) in row {
            let differs = old.is_none_or(|o| o.get(column) != Some(value));
            let counts = match class_of.class(column) {
                Some(Class::Sync) => differs,
                Some(Class::Derived) => pinned(row) && (differs || old.is_some_and(|o| !pinned(o))),
                Some(Class::Device) | None => false,
            };
            if counts {
                out.push((table.clone(), key.clone(), register(column).to_owned()));
            }
        }
    }
    for (table, key) in before.keys().filter(|k| !after.contains_key(*k)) {
        out.push((table.clone(), key.clone(), PURGED.to_owned()));
    }
    out.sort();
    out.dedup();
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// Must succeed and change at least one synced column.
    Write,
    /// Must succeed.
    Ok,
    /// May fail. Used for device-only work that needs state the fixture lacks.
    Any,
}

struct Run {
    app: tauri::App<MockRuntime>,
    dir: tempfile::TempDir,
    ran: RefCell<BTreeSet<String>>,
    problems: RefCell<Vec<String>>,
    /// The last state seen while the vault was open, for commands that run while it is locked.
    last: RefCell<Option<Rows>>,
}

impl Run {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared {
            vault: Mutex::new(Vault::new(dir.path().join("vault")).unwrap()),
            activity: Mutex::new(Instant::now()),
            epoch: AtomicU64::new(0),
            window: AtomicU64::new(0),
        };
        let app = tauri::test::mock_app();
        app.manage(Arc::new(shared));
        Self { app, dir, ran: RefCell::default(), problems: RefCell::default(), last: RefCell::default() }
    }

    fn st(&self) -> tauri::State<'_, Arc<Shared>> {
        self.app.state::<Arc<Shared>>()
    }

    fn db<T>(&self, work: impl FnOnce(&mut Connection) -> T) -> T {
        let shared = Arc::clone(&self.st());
        let mut vault = shared.vault();
        work(vault.require_open_mut().unwrap())
    }

    /// The synced rows and the newest clock, when the vault is open.
    fn state(&self) -> Option<(Rows, String)> {
        let shared = Arc::clone(&self.st());
        let vault = shared.vault();
        let db = vault.require_open().ok()?;
        Some((dump(db), super::last_clock(db).unwrap()))
    }

    fn note(&self, name: &str) {
        self.ran.borrow_mut().insert(name.to_owned());
    }

    /// Runs one command and checks its stamps.
    fn call<T>(&self, name: &str, expect: Expect, work: impl Future<Output = Result<T>>) -> Result<T> {
        self.note(name);
        let before = self.state();
        let mark = before.as_ref().map(|(_, m)| m.clone());
        let before = before.map(|(rows, _)| rows).or_else(|| self.last.borrow().clone());
        let result = tauri::async_runtime::block_on(work);
        if expect != Expect::Any && result.is_err() {
            self.problems.borrow_mut().push(format!("{name} failed: {:?}", result.as_ref().err()));
        }
        let Some((after, _)) = self.state() else { return result };
        let (Some(before), Some(mark)) = (before, mark.or_else(|| Some(String::new()))) else {
            *self.last.borrow_mut() = Some(after);
            return result;
        };
        let found = changes(&before, &after);
        if expect == Expect::Write && found.is_empty() {
            self.problems.borrow_mut().push(format!("{name} changed no synced column"));
        }
        self.db(|db| {
            for (table, key, clock) in &found {
                let stamps = super::stamps(db, table, key).unwrap();
                let at =
                    stamps.as_ref().and_then(|s| s.clocks.get(clock)).and_then(Value::as_str).unwrap_or("");
                // A command that runs while locked is checked against the clock from before the lock.
                if at <= mark.as_str() || !stamps.as_ref().is_some_and(|s| s.dirty) {
                    self.problems
                        .borrow_mut()
                        .push(format!("{name}: {table}.{clock} changed without a newer clock"));
                }
            }
        });
        *self.last.borrow_mut() = Some(after);
        result
    }

    fn write<T>(&self, name: &str, work: impl Future<Output = Result<T>>) -> T {
        self.call(name, Expect::Write, work).unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    fn ok<T>(&self, name: &str, work: impl Future<Output = Result<T>>) -> T {
        self.call(name, Expect::Ok, work).unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    fn any<T>(&self, name: &str, work: impl Future<Output = Result<T>>) -> Option<T> {
        self.call(name, Expect::Any, work).ok()
    }

    /// For a command this test can't call: the same change made the way the command makes it.
    fn instead<T>(&self, name: &str, expect: Expect, work: impl FnOnce(&mut Connection) -> Result<T>) -> T {
        assert!(NOT_RUN.iter().any(|(n, _)| *n == name), "{name} can run itself");
        let result = self.call(name, expect, async { self.db(work) });
        self.ran.borrow_mut().remove(name);
        result.unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }
}

fn de<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn js<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

fn id(receipt: &records::Receipt) -> String {
    receipt.id.clone().unwrap()
}

fn text(value: &Value, path: &[&str]) -> String {
    let mut at = value;
    for step in path {
        at = match step.parse::<usize>() {
            Ok(n) => &at[n],
            Err(_) => &at[*step],
        };
    }
    at.as_str().unwrap_or_else(|| panic!("{path:?} in {value}")).to_owned()
}

#[test]
fn every_command_stamps_every_synced_column_it_changes() {
    let _reading = scan::tests::one_at_a_time();
    let run = Run::new();
    let st = || run.st();
    let year = 2027;

    // A new vault, with sync turned on as soon as it exists. Turning it on stamps every row.
    run.ok("vault_status", vault::commands::vault_status(st()));
    run.ok("vault_create", vault::commands::vault_create(st(), PHRASE.into()));
    run.db(super::enable).unwrap();
    let seeded = run.state().unwrap().0;
    let unstamped = run.db(|db| {
        changes(&Rows::new(), &seeded)
            .into_iter()
            .filter(|(t, k, c)| {
                let s = super::stamps(db, t, k).unwrap();
                !s.is_some_and(|s| s.dirty && s.clocks.contains_key(c))
            })
            .count()
    });
    assert_eq!(unstamped, 0, "turning sync on leaves rows without stamps");
    *run.last.borrow_mut() = Some(seeded);

    run.ok("sync_status", super::commands::sync_status(st()));
    run.ok("sync_restored", super::commands::sync_restored(st()));
    run.ok("sync_devices", super::commands::sync_devices(st()));
    run.ok("sync_recovery", super::commands::sync_recovery(st()));
    run.ok("sync_recovery_exists", super::commands::sync_recovery_exists(st()));
    run.ok("sync_documents_download_all", super::commands::sync_documents_download_all(st()));
    // No such device: the keyring is device-only, so this only checks that nothing synced is stamped.
    run.any("sync_device_remove", super::commands::sync_device_remove(st(), "0000000000000000".into()));
    run.ok("vault_ping", async {
        vault::commands::vault_ping(st());
        Ok(())
    });
    run.instead("settings_get", Expect::Ok, |db| settings::prefs(db, now()));
    run.instead("settings_save", Expect::Write, |db| {
        settings::save(db, &row! { "theme" => "dusk", "motion" => false, "idle_minutes" => 5 })
    });
    run.ok("reminder_status", reminders::reminder_status(st()));
    run.write("reminder_save", reminders::reminder_save(st(), de(json!({ "tasks": true, "task_lead": 15 }))));

    // Types.
    let plan_type = id(&run
        .write("plan_type_save", plan_types::plan_type_save(st(), None, row! { "name" => "Dental" }, None)));
    run.ok("plan_type_list", plan_types::plan_type_list(st()));
    let activity_type = id(&run.write(
        "activity_type_save",
        activity_types::activity_type_save(
            st(),
            None,
            row! { "name" => "Text", "icon" => "message", "color" => "peach" },
            None,
        ),
    ));
    run.write(
        "activity_type_active",
        activity_types::activity_type_active(st(), activity_type.clone(), false),
    );
    run.write(
        "activity_type_active",
        activity_types::activity_type_active(st(), activity_type.clone(), true),
    );
    run.ok("activity_type_list", activity_types::activity_type_list(st()));

    // Customers.
    let ann = id(&run.write(
        "customer_save",
        customers::customer_save(
            st(),
            None,
            row! { "name" => "Ann Lark", "zip" => "45040", "county_fips" => "39165", "birth_date" => "1955-03-02", "phone" => "555 555 0100", "email" => "ann@example.com" },
            None,
            Some(vec!["pt-advantage".into(), plan_type.clone()]),
            Some(row! { "permission" => "granted", "permission_channels" => "[\"call\",\"email\",\"mail\",\"text\"]", "permission_date" => "2026-01-02", "permission_source" => "Form" }),
        ),
    ));
    let bea = id(&run.write(
        "customer_save",
        customers::customer_save(
            st(),
            None,
            row! { "name" => "Ann Larke", "phone" => "555 555 0100" },
            None,
            None,
            None,
        ),
    ));
    run.write(
        "customer_save",
        customers::customer_save(
            st(),
            Some(ann.clone()),
            row! { "notes" => "Likes mornings" },
            None,
            None,
            None,
        ),
    );
    run.ok("customer_list", customers::customer_list(st()));
    run.ok("customer_get", customers::customer_get(st(), ann.clone()));
    run.ok("customer_plan_types", customers::customer_plan_types(st()));
    run.write("customer_pin", customers::customer_pin(st(), bea.clone(), true));
    run.write("customer_pin", customers::customer_pin(st(), bea.clone(), false));
    run.ok("customer_duplicates", merge::customer_duplicates(st(), None, row! { "name" => "Ann Lark" }));
    run.ok("zip_counties", counties::zip_counties(st(), "45040".into()));
    run.ok("county_list", counties::county_list(st()));
    run.write(
        "protected_save",
        protected::protected_save(st(), ann.clone(), protected::Field::Ssn, Some("123-45-6789".into())),
    );
    run.write(
        "protected_save",
        protected::protected_save(
            st(),
            bea.clone(),
            protected::Field::MedicareId,
            Some("1EG4-TE5-MK73".into()),
        ),
    );
    run.ok(
        "protected_matches",
        protected::protected_matches(st(), bea.clone(), protected::Field::Ssn, "123-45-6789".into()),
    );
    run.ok(
        "protected_reveal",
        protected::protected_reveal(st(), ann.clone(), protected::Field::Ssn, Some(PHRASE.into())),
    );
    run.write("consent_save", consent::consent_save(st(), bea.clone(), row! { "do_not_contact" => 1 }, None));
    run.ok("consent_history", consent::consent_history(st(), ann.clone()));
    run.ok(
        "consent_review",
        consent::consent_review(st(), vec![ann.clone(), bea.clone()], consent::Channel::Call, false),
    );
    run.ok("mailing_review", consent::mailing_review(st(), vec![ann.clone()]));
    // Blocked, so nothing opens.
    run.ok("contact_open", consent::contact_open(st(), bea.clone(), de(json!("call")), false));
    run.write(
        "proof_save",
        consent::proof_save(
            st(),
            ann.clone(),
            None,
            row! { "date" => "2026-01-03", "plan_type_ids" => "[\"pt-advantage\"]" },
        ),
    );
    let proof: String =
        run.db(|db| db.query_row("SELECT id FROM appointment_proof", [], |r| r.get(0)).unwrap());
    run.write("proof_delete", consent::proof_delete(st(), proof));
    let csv_text = "Name,Phone\nCora Vale,555 555 0101\nDell Moss,555 555 0102\n";
    run.ok("customer_csv_preview", csv::customer_csv_preview(st(), csv_text.into(), None));
    let mapping: std::collections::HashMap<String, usize> = de(json!({ "name": 0, "phone": 1 }));
    run.write("customer_csv_import", csv::customer_csv_import(st(), csv_text.into(), mapping, vec![]));

    // Plans and CMS data.
    let plan = id(&run.write(
        "plan_save",
        plans::plan_save(st(), None, row! { "name" => "Example Gold", "plan_type_id" => "pt-advantage", "carrier" => "Example Health", "plan_year" => year, "default_commission" => 60000, "premium" => 100, "cms_contract" => "H0001", "cms_plan" => "001", "cms_segment" => "000" }, None, true),
    ));
    run.ok("plan_list", plans::plan_list(st()));
    run.ok("plan_get", plans::plan_get(st(), plan.clone()));
    run.ok(
        "plan_duplicates",
        plans::plan_duplicates(st(), None, row! { "name" => "Example Gold", "carrier" => "Example Health" }),
    );
    let plans_csv = "plan_year,contract_id,plan_id,segment_id,plan_name,carrier,kind,monthly_premium\n\
        2027,H0001,001,000,Example Gold,Example Health,advantage,0\n2027,H0001,002,000,Example Silver,Example Health,advantage,25\n";
    let areas_csv = "contract_id,plan_id,segment_id,county_fips\nH0001,001,000,39165\nH0001,002,000,39165\n";
    let files = || -> cms::Files {
        de(
            json!({ "plans": { "name": "plans.csv", "text": plans_csv }, "areas": { "name": "areas.csv", "text": areas_csv } }),
        )
    };
    run.ok("cms_preview", cms::cms_preview(st(), files(), year));
    run.ok("cms_import", cms::cms_import(st(), files(), year, Some("202611".into())));
    run.db(|db| {
        db.execute_batch(
            "INSERT INTO cms_plan_detail VALUES (2027, 'H0001', '001', '000', 'HMO', NULL, NULL, 1, 1);
             INSERT INTO cms_plan_detail VALUES (2027, 'H0001', '002', '000', 'Local PPO', NULL, NULL, 1, 1);",
        )
    })
    .unwrap();
    let gold: (String, String, String) = ("H0001".into(), "001".into(), "000".into());
    let silver: (String, String, String) = ("H0001".into(), "002".into(), "000".into());
    run.ok("cms_datasets", matching::cms_datasets(st()));
    run.ok("cms_find", cms::cms_find(st(), year, Some(ann.clone()), "Example".into()));
    run.ok("cms_compare", cms::cms_compare(st(), year, gold.clone()));
    run.write("cms_apply", cms::cms_apply(st(), plan.clone(), year, gold.clone(), vec!["premium".into()], 1));
    run.ok("plan_matches", matching::plan_matches(st(), Some(ann.clone()), year));
    run.ok("compare_sale_plans", cms::compare::compare_sale_plans(st(), year, Some(ann.clone()), false));
    run.ok("compare_list", cms::compare::compare_list(st(), year, Some(ann.clone()), None, de(json!({}))));
    run.ok("compare_grid", cms::compare::compare_grid(st(), year, vec![gold.clone(), silver.clone()]));
    run.write("compare_sale_add", cms::compare::compare_sale_add(st(), year, silver.clone()));
    run.write(
        "compare_choose",
        cms::compare::compare_choose(st(), de(json!({ "year": year, "customer": ann, "county": "39165", "plan": gold, "compared": [gold, silver] }))),
    );
    run.any("cms_add", cms::cms_add(st(), year, silver.clone()));
    run.any("cms_add_many", cms::cms_add_many(st(), year, vec![gold.clone(), silver.clone()]));
    run.ok("cms_download_status", cms::download::cms_download_status(st()));
    run.ok("cms_download_turn", cms::download::cms_download_turn(st(), false));
    run.any("cms_download_dismiss", cms::download::cms_download_dismiss(st(), year));
    run.ok("cms_download_progress", cms::download::cms_download_progress());
    run.ok("cms_download_states", cms::download::cms_download_states(st(), vec!["39".into()]));
    run.any("cms_files_preview", cms::files::cms_files_preview(st(), year, "missing".into(), None));
    run.any("cms_files_import", cms::files::cms_files_import(st(), year, "missing".into(), None));
    run.ok("plan_copy_candidates", plans::plan_copy_candidates(st(), Some(year), year + 1));
    let copied = run.write("plan_copy", plans::plan_copy(st(), vec![plan.clone()], year + 1));

    // Policies.
    let policy = id(&run.write(
        "policy_save",
        policies::policy_save(
            st(),
            None,
            row! { "customer_id" => ann, "plan_id" => plan, "status" => "pending", "sale_date" => "2026-11-01", "effective_date" => "2027-01-01", "commission" => 60000, "policy_number" => "H10000001" },
            None,
        ),
    ));
    run.write(
        "policy_status",
        policies::policy_status(st(), policy.clone(), "active".into(), records::Row::new(), None),
    );
    run.write(
        "policy_residual",
        policies::policy_residual(st(), policy.clone(), "2027-06".into(), json!(1500)),
    );
    let residual: String = run.db(|db| {
        db.query_row("SELECT id FROM policy_residual WHERE from_month = '2027-06'", [], |r| r.get(0)).unwrap()
    });
    run.write("policy_residual_remove", policies::policy_residual_remove(st(), policy.clone(), residual));
    run.any("policy_confirm_amounts", policies::policy_confirm_amounts(st(), policy.clone()));
    run.ok("policy_list", policies::policy_list(st(), Some(ann.clone())));
    run.ok("policy_get", policies::policy_get(st(), policy.clone()));
    run.ok("policy_totals", money::policy_totals(st(), vec![policy.clone()]));
    // Linking a policy without a catalog plan to one, as a scan makes it.
    let loose = run
        .db(|db| {
            let batch = records::Batch::begin(db, "Scan")?;
            let printed = policies::Printed {
                carrier: "Example Health".into(),
                product: "Gold".into(),
                plan_type: "Medicare Advantage".into(),
                effective: Some(format!("{year}-01-01")),
                status: "active".into(),
                ..policies::Printed::default()
            };
            let id = policies::create_printed(&batch, &ann, &printed)?;
            batch.commit(None)?;
            Result::Ok(id)
        })
        .unwrap();
    run.ok("link_groups", linking::link_groups(st()));
    run.ok("link_suggest", linking::link_suggest(st(), de(json!({ "year": year, "carrier": "Example Health", "plan_type": "Medicare Advantage", "product": "Gold", "text": "" }))));
    run.write(
        "link_plans",
        linking::link_plans(st(), vec![de(json!({ "policies": [loose], "plan_id": plan }))]),
    );
    let marked = |table: &str, id: &str| {
        run.db(|db| db.execute(&format!("UPDATE {table} SET review = '[\"phone\"]' WHERE id = ?1"), [id]))
            .unwrap();
    };
    marked("policy", &policy);
    run.write("record_reviewed", commands::record_reviewed(st(), "policy".into(), policy.clone()));
    run.ok("record_links", commands::record_links(st(), "policy".into(), policy.clone()));
    run.ok("record_history", commands::record_history(st(), "policy".into(), policy.clone()));
    run.ok("plan_affected", plans::plan_affected(st(), plan.clone()));
    run.any("plan_reviewed", plans::plan_reviewed(st(), plan.clone()));
    run.write(
        "plan_retire",
        plans::plan_retire(
            st(),
            plan.clone(),
            row! { "retired_on" => "2027-12-31", "retired_reason" => "Withdrawn" },
            vec![],
            None,
            None,
        ),
    );
    run.write(
        "plan_follow_up",
        plans::plan_follow_up(st(), plan.clone(), vec![ann.clone()], Some("2027-02-01".into())),
    );
    run.write("plan_reactivate", plans::plan_reactivate(st(), plan.clone()));

    // Events.
    let event = id(&run.write(
        "event_save",
        events::event_save(st(), None, row! { "name" => "Medicare 101", "kind" => "seminar", "date" => "2026-12-10", "start_time" => "10:00" }, None),
    ));
    run.ok("event_list", events::event_list(st()));
    run.ok("event_get", events::event_get(st(), event.clone()));
    run.ok("event_day", events::event_day(st(), "2026-12-10".into(), None, None, None));
    let attendee = id(&run.write(
        "attendee_save",
        events::attendees::attendee_save(
            st(),
            event.clone(),
            None,
            row! { "name" => "Gus Penn", "phone" => "555 555 0103" },
            None,
            false,
        ),
    ));
    run.write("attendee_check_in", events::attendees::attendee_check_in(st(), attendee.clone(), Some(true)));
    run.write(
        "attendee_check_in_many",
        events::attendees::attendee_check_in_many(st(), vec![attendee.clone()], Some(false)),
    );
    run.ok("attendee_matches", events::attendees::attendee_matches(st(), attendee.clone()));
    run.write(
        "attendee_make_customer",
        events::attendees::attendee_make_customer(st(), attendee.clone(), None, true),
    );
    let walk_in = id(&run.write(
        "attendee_save",
        events::attendees::attendee_save(
            st(),
            event.clone(),
            None,
            row! { "name" => "Walk-in" },
            None,
            false,
        ),
    ));
    run.write("attendee_delete", events::attendees::attendee_delete(st(), walk_in));
    run.ok("event_policy_choices", events::results::event_policy_choices(st(), event.clone()));
    let link = id(&run.write(
        "event_policy_save",
        events::results::event_policy_save(
            st(),
            event.clone(),
            None,
            row! { "policy_id" => policy, "kind" => "direct", "is_primary" => 1 },
            None,
            false,
        ),
    ));
    run.write("event_policy_delete", events::results::event_policy_delete(st(), link));
    run.write(
        "event_policy_create",
        events::results::event_policy_create(
            st(),
            event.clone(),
            row! { "customer_id" => ann, "plan_id" => plan, "sale_date" => "2026-12-10", "effective_date" => "2027-01-01" },
            "direct".into(),
        ),
    );
    run.write(
        "event_outcome_save",
        events::results::event_outcome_save(
            st(),
            event.clone(),
            None,
            row! { "rating" => 4, "follow_up" => 1, "notes" => "Full room" },
            None,
            Some("2026-12-17".into()),
        ),
    );
    run.ok("event_delete_preview", events::event_delete_preview(st(), event.clone()));

    // Activities and tasks.
    let activity = id(&run.write(
        "activity_save",
        activities::activity_save(
            st(),
            None,
            row! { "type_id" => "at-call", "date" => "2026-12-01", "notes" => "Called", "customer_id" => ann },
            None,
            Some(row! { "title" => "Call back", "due_date" => "2026-12-08" }),
            None,
        ),
    ));
    run.ok("activity_list", activities::activity_list(st(), de(json!({ "text": "" }))));
    run.ok("activity_get", activities::activity_get(st(), activity.clone()));
    run.ok("activity_follow_ups", activities::activity_follow_ups(st(), activity.clone()));
    let task = id(&run.write(
        "task_save",
        tasks::task_save(
            st(),
            None,
            row! { "title" => "Send brochure", "due_date" => "2026-12-05", "customer_id" => ann },
            None,
        ),
    ));
    run.ok("task_list", tasks::task_list(st(), None));
    run.ok("task_get", tasks::task_get(st(), task.clone()));
    run.ok("task_links", tasks::task_links(st()));
    run.write("task_reschedule", tasks::task_reschedule(st(), vec![task.clone()], "2026-12-06".into()));
    run.write("task_set_state", tasks::task_set_state(st(), vec![task.clone()], "completed".into()));
    let group: tasks::Group = de(json!({
        "customers": [ann],
        "task": { "title": "Annual review", "due_date": "2026-12-20", "purpose": "service" },
    }));
    run.ok("task_group_preview", tasks::task_group_preview(st(), group.clone()));
    run.write("task_group_add", tasks::task_group_add(st(), group));
    run.ok("customer_related", timeline::customer_related(st(), ann.clone()));
    run.ok("customer_timeline", timeline::customer_timeline(st(), ann.clone()));
    run.ok("today_get", today::today_get(st()));
    let week = run.ok("insights_get", insights::insights_get(st()));
    run.write("insights_set", insights::insights_set(st(), false));
    run.write("insights_set", insights::insights_set(st(), true));
    run.ok("ai_turn", transport::ai_turn(st(), "no-turn".into()));
    run.ok("ai_enabled_set", ai::ai_enabled_set(st(), false));
    run.ok("ai_budget_get", ai::budget::ai_budget_get(st()));
    run.ok("ai_budget_set", ai::budget::ai_budget_set(st(), 7.5));
    run.ok("ai_sent_list", sent::ai_sent_list(st(), false, None));
    run.ok("ai_sent_answer", sent::ai_sent_answer(st(), "no-turn".into()));
    run.any("ai_sent_body", sent::ai_sent_body(st(), 1));
    run.ok("ai_sent_months_set", sent::ai_sent_months_set(st(), 13));
    run.ok("ai_sent_delete_all", sent::ai_sent_delete_all(st()));
    let message =
        ai::agent::Message { text: "How many clients turn 65 next month?".into(), ..Default::default() };
    let started = run.instead("ai_send", Expect::Write, |db| ai::agent::submit(db, &message).map(|(s, _)| s));
    let ai::agent::Submitted::Started { conversation: talk, .. } = started else { panic!("{started:?}") };
    run.ok("ai_pending", ai::agent::ai_pending(st(), talk.clone()));
    run.instead("ai_confirm", Expect::Ok, |db| ai::agent::decide(db, ai::tools::TOOLS, &talk, true));
    run.ok("ai_messages", ai::agent::ai_messages(st(), talk.clone()));
    run.ok(
        "ai_render_token",
        records::render_token::ai_render_token(st(), talk.clone(), "p_abcdef.phone".into(), None),
    );
    run.ok("ai_show", records::render_show::ai_show(st(), talk.clone(), "no-call".into(), None));
    run.ok("ai_show_set", records::render_token::ai_show_set(st(), talk.clone(), "s_abcdef".into()));
    run.ok("ai_show_chart", records::render_token::ai_show_chart(st(), talk.clone(), "ch_abcdef".into()));
    run.any("ai_insight_charts", records::render_token::ai_insight_charts(st(), "no-insight".into()));
    run.ok("ai_labels", records::render_token::ai_labels(st(), "customer".into(), vec![ann.clone()]));
    {
        use crate::ai::plan;
        let ask = || plan::SheetAsk { spec: plan::Spec::default(), asked: vec![] };
        run.ok("ai_plan_card", plan::ai_plan_card(st()));
        let sheet = run.ok("ai_plan_sheet", plan::ai_plan_sheet(st(), ask()));
        let keys = sheet.rows.iter().map(|r| r.key.clone()).collect();
        run.ok("ai_plan_apply", plan::ai_plan_apply(st(), ask(), keys));
        run.write("ai_plan_dismiss", plan::ai_plan_dismiss(st()));
        let mut settings = run.ok("ai_plan_settings", plan::ai_plan_settings(st()));
        settings.daily_cap = 6;
        run.write("ai_plan_settings_set", plan::ai_plan_settings_set(st(), settings));
    }
    {
        use crate::ai::compare;
        let public = run.write("ai_comparison_public", compare::ai_comparison_public(st()));
        // A comparison as `compare_plans_for` stores it, in a conversation about Ann.
        let cmp = run.db(|db| compare::tests::queued(db, &talk, &ann));
        run.ok("ai_comparison_card", compare::ai_comparison_card(st(), cmp.clone()));
        run.write("ai_comparison_county", compare::ai_comparison_county(st(), cmp.clone(), "39061".into()));
        run.write("ai_comparison_snp", compare::ai_comparison_snp(st(), cmp, true));
        assert!(!public.is_empty());
    }
    {
        use crate::ai::lint::{Channel, Purpose};
        use records::render_draft as drafts;
        run.ok("ai_draft_details", drafts::ai_draft_details(st()));
        let agent =
            drafts::Agent { name: "Pat Agent".into(), phone: "513-555-0142".into(), ..Default::default() };
        run.write("ai_draft_agent_set", drafts::ai_draft_agent_set(st(), agent));
        run.write("ai_tpmo_set", drafts::ai_tpmo_set(st(), "39061".into(), 3, 12, false));
        let request = drafts::Request {
            ids: vec![ann.clone()],
            channel: Channel::Letter,
            purpose: Purpose::Service,
            template: "Hi {first_name}.".into(),
            comparison: None,
        };
        run.ok("ai_draft_render", drafts::ai_draft_render(st(), request));
        run.any(
            "ai_draft_check",
            drafts::ai_draft_check(
                st(),
                ann.clone(),
                Channel::Letter,
                Purpose::Service,
                "Hi.".into(),
                None,
                None,
            ),
        );
        run.write("ai_tpmo_remove", drafts::ai_tpmo_remove(st(), "39061".into()));
    }
    run.ok("ai_prefs_get", ai::prefs::ai_prefs_get(st()));
    // Market news settings stay on this device. With the switch off, the check asks nothing.
    run.ok("market_news_status", ai::news::market_news_status(st()));
    run.ok("market_news_states", ai::news::market_news_states(st(), vec!["OH".into()]));
    run.ok("market_news_turn", ai::news::market_news_turn(st(), false));
    run.ok("market_news_check", ai::news::market_news_check(st()));
    // So does the web research switch.
    run.ok("web_research_status", ai::research::web_research_status(st()));
    run.ok("web_research_turn", ai::research::web_research_turn(st(), false));
    // So do the switch and the pairings of other AI apps (spec §9.2).
    run.ok("ai_mcp_status", ai::mcp::ai_mcp_status(st()));
    run.ok("ai_mcp_turn", ai::mcp::ai_mcp_turn(st(), false));
    run.ok("ai_mcp_forget", ai::mcp::ai_mcp_forget(st(), "TEAM1:com.example.chat".into()));
    run.ok("ai_model_set", ai::prefs::ai_model_set(st(), "deepseek/deepseek-v4.1-flash".into()));
    run.ok("ai_checklist_set", ai::prefs::ai_checklist_set(st(), vec!["zdr_only".into()]));
    run.write("ai_narrator_set", ai::prefs::ai_narrator_set(st(), "00000000000000ab".into()));
    run.write("ai_commission_set", ai::prefs::ai_commission_set(st(), false));
    run.write("ai_retention_set", ai::prefs::ai_retention_set(st(), "365".into()));
    run.write("ai_release_set", ai::prefs::ai_release_set(st(), ai::prefs::Release::Restricted, None));
    run.ok("ai_enabled_set", ai::ai_enabled_set(st(), true));
    let customer = ai::agent::ChipKind::Customer;
    let chipped = run.write(
        "ai_chip",
        ai::agent::ai_chip(st(), Some(talk.clone()), customer, ann.clone(), ai::agent::Via::Picker),
    );
    assert_eq!(chipped.conversation, talk);
    run.ok("ai_stop", ai::agent::ai_stop(talk.clone()));
    run.ok("ai_conversations", ai::agent::ai_conversations(st(), String::new()));
    run.write("ai_conversation_pin", ai::agent::ai_conversation_pin(st(), talk.clone(), true));
    run.write("ai_conversation_delete", records::assistant::ai_conversation_delete(st(), talk));
    let fresh =
        run.write("ai_chip", ai::agent::ai_chip(st(), None, customer, ann.clone(), ai::agent::Via::AskAbout));
    assert_ne!(fresh.handle, chipped.handle);
    run.write("ai_conversations_delete_all", records::assistant::ai_conversations_delete_all(st()));
    run.ok("ai_enabled_set", ai::ai_enabled_set(st(), false));
    let week = week.current.map(|w| w.week).unwrap_or_default();
    run.any("insights_members", insights::insights_members(st(), week, "turning_sixty_five".into()));
    run.ok("search", commands::search(st(), "Ann".into()));

    // Documents.
    let file = run.dir.path().join("letter.txt");
    std::fs::write(&file, "An invented letter.").unwrap();
    documents::dropped(Some(vec![file.clone()]));
    let picked = js(&run.ok("document_dropped", documents::document_dropped(st())));
    let token = text(&picked, &["0", "token"]);
    run.ok("document_prepare", documents::document_prepare(st(), token.clone()));
    let added = run.write(
        "document_add",
        documents::document_add(
            st(),
            de(json!([{ "token": token, "patch": { "name": "Letter" }, "keep": false }])),
            de(json!([{ "kind": "customer", "id": ann }])),
        ),
    );
    let document: String = run
        .db(|db| db.query_row("SELECT id FROM document WHERE deleted_at IS NULL", [], |r| r.get(0)).unwrap());
    let _ = added;
    run.ok("document_list", documents::document_list(st()));
    let shown = js(&run.ok("document_get", documents::document_get(st(), document.clone())));
    let first_version = text(&shown, &["versions", "0", "id"]);
    run.ok("document_read", async {
        documents::document_read(st(), first_version.clone()).await.map(|_| ())
    });
    run.ok("document_download_state", documents::document_download_state(st(), first_version.clone()));
    run.ok("document_download", documents::document_download(st(), first_version.clone()));
    std::fs::write(&file, "An invented letter, second draft.").unwrap();
    documents::dropped(Some(vec![file.clone()]));
    let again = text(&js(&run.ok("document_dropped", documents::document_dropped(st()))), &["0", "token"]);
    run.ok("document_prepare", documents::document_prepare(st(), again.clone()));
    run.write("document_replace", documents::document_replace(st(), document.clone(), again, None));
    run.write(
        "document_use_version",
        documents::document_use_version(st(), document.clone(), first_version, None),
    );
    documents::dropped(Some(vec![file.clone()]));
    let unused = text(&js(&run.ok("document_dropped", documents::document_dropped(st()))), &["0", "token"]);
    run.ok("document_discard", documents::document_discard(st(), vec![unused]));
    run.write(
        "document_save",
        documents::document_save(st(), document.clone(), row! { "description" => "From the county" }, None),
    );
    let folder =
        id(&run.write("folder_save", documents::folder_save(st(), None, row! { "name" => "Letters" }, None)));
    run.ok("folder_list", documents::folder_list(st()));
    run.write(
        "document_bulk",
        documents::document_bulk(st(), vec![document.clone()], row! { "folder_id" => folder }),
    );
    run.write(
        "document_link",
        documents::document_link(st(), vec![document.clone()], de(json!({ "kind": "task", "id": task }))),
    );
    let link: String = run
        .db(|db| db.query_row("SELECT id FROM document_link WHERE kind = 'task'", [], |r| r.get(0)).unwrap());
    run.write("document_unlink", documents::document_unlink(st(), link));
    run.ok("document_targets", documents::document_targets(st(), "Ann".into()));
    run.any("document_export_run", documents::document_export_run(st(), "missing".into(), "refuse".into()));
    run.ok("folder_delete_preview", documents::folder_delete_preview(st(), folder.clone()));
    run.write("folder_delete", documents::folder_delete(st(), folder, "up".into()));

    // Drafts, pins and views.
    run.write(
        "draft_save",
        commands::draft_save(st(), "views:customers".into(), Some("{\"sort\":\"name\"}".into())),
    );
    run.ok("draft_save", commands::draft_save(st(), "view:last".into(), Some("/customers".into())));
    run.ok("draft_load", commands::draft_load(st(), "views:customers".into()));
    run.write(
        "draft_delete_if",
        commands::draft_delete_if(st(), "views:customers".into(), "{\"sort\":\"name\"}".into()),
    );
    run.ok("visits_load", visits::visits_load(st(), "pins".into()));
    run.write(
        "visits_save",
        visits::visits_save(
            st(),
            "pins".into(),
            vec![json!({ "kind": "customer", "id": ann })],
            vec![],
            None,
        ),
    );

    // Reports.
    let request = || -> reports::Request {
        de(json!({ "report": "overview", "from": "2026-01-01", "to": "2026-12-31" }))
    };
    run.ok("report_run", reports::report_run(st(), request()));
    run.ok("export_columns", reports::export::export_columns(st(), de(json!("customers"))));
    run.ok(
        "report_email_dialog",
        reports::email::report_email_dialog(
            st(),
            de(json!({ "report": "overview", "from": "2026-01-01", "to": "2026-12-31" })),
        ),
    );

    // Merge, undo, Trash.
    let preview = js(&run.ok("merge_preview", merge::merge_preview(st(), ann.clone(), bea.clone())));
    let mut choices: std::collections::HashMap<String, String> = preview["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f.as_str().unwrap().to_owned(), "keep".to_owned()))
        .collect();
    choices.extend(
        [("permission", "keep"), ("ssn", "keep"), ("medicare_id", "other")]
            .map(|(a, b)| (a.into(), b.into())),
    );
    let (keep_version, other_version) = run.db(|db| {
        let v = |id: &str| records::live(db, "customer", id).unwrap()["version"].as_i64().unwrap();
        (v(&ann), v(&bea))
    });
    run.write(
        "customer_merge",
        merge::customer_merge(
            st(),
            ann.clone(),
            bea.clone(),
            choices,
            keep_version,
            other_version,
            Some(PHRASE.into()),
        ),
    );
    let edit = run.write(
        "customer_save",
        customers::customer_save(
            st(),
            Some(ann.clone()),
            row! { "phone" => "555 555 0199" },
            None,
            None,
            None,
        ),
    );
    run.write("record_undo", commands::record_undo(st(), edit.batch));
    marked("customer", &ann);
    run.write("record_reviewed", commands::record_reviewed(st(), "customer".into(), ann.clone()));
    run.write("task_delete", tasks::task_delete(st(), vec![task]));
    run.write("activity_delete", activities::activity_delete(st(), activity));
    run.write("document_delete", documents::document_delete(st(), vec![document]));
    let _ = plan_type;
    let unused = id(&run
        .write("plan_type_save", plan_types::plan_type_save(st(), None, row! { "name" => "Vision" }, None)));
    run.write("plan_type_delete", plan_types::plan_type_delete(st(), unused));
    run.write("activity_type_delete", activity_types::activity_type_delete(st(), activity_type));
    run.ok("customer_delete_preview", customers::customer_delete_preview(st(), ann.clone()));
    let deleted = run.write("customer_delete", customers::customer_delete(st(), ann.clone()));
    run.ok("trash_list", trash::trash_list(st()));
    run.write("trash_restore", trash::trash_restore(st(), deleted.batch));
    run.write("event_delete", events::event_delete(st(), event));
    run.write("policy_delete", policies::policy_delete(st(), policy));
    run.write("plan_delete", plans::plan_delete(st(), id(&copied)));
    let _ = plan;
    run.write("customer_delete", customers::customer_delete(st(), ann.clone()));
    let listed = js(&run.ok("trash_list", trash::trash_list(st())));
    let batches: Vec<String> = listed.as_array().unwrap().iter().map(|item| text(item, &["id"])).collect();
    run.write("trash_purge", trash::trash_purge(st(), batches, PHRASE.into()));

    // Scanning: read a printed list and add its people.
    run.ok("scan_status", scan::commands::scan_status(st()));
    run.ok("scan_start", scan::commands::scan_start(st(), true, None));
    let page = run.dir.path().join("printout.png");
    std::fs::write(&page, scan::tests::printout()).unwrap();
    documents::dropped(Some(vec![page.clone()]));
    let token = text(&js(&run.ok("document_dropped", documents::document_dropped(st()))), &["0", "token"]);
    run.ok("scan_add", scan::commands::scan_add(st(), token));
    let pages: Vec<String> = run.db(|db| {
        db.prepare("SELECT id FROM scan_page")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    });
    run.any("scan_page_image", async {
        scan::commands::scan_page_image(st(), pages[0].clone()).await.map(|_| ())
    });
    run.any("scan_page_move", scan::commands::scan_page_move(st(), pages[0].clone(), 0));
    // Four quarter turns leave the page as it was.
    for _ in 0..4 {
        run.any("scan_page_turn", scan::commands::scan_page_turn(st(), pages[0].clone()));
    }
    run.ok("scan_read", scan::commands::scan_read(st()));
    // An iPhone hands its pages to an iPad or Mac as one PDF document (owner decision 10).
    let sent = run.write("scan_send", scan::commands::scan_send(st(), "Printout from the iPhone".into()));
    let sent_version: String = run.db(|db| {
        db.query_row(
            "SELECT current_version_id FROM document WHERE id = ?1",
            [sent.id.as_deref().unwrap()],
            |r| r.get(0),
        )
        .unwrap()
    });
    run.ok("scan_progress", async { Ok(scan::commands::scan_progress()) });
    run.any("scan_lines", scan::commands::scan_lines(st(), pages[0].clone()));
    run.any("scan_mark", scan::commands::scan_mark(st(), pages[0].clone(), None));
    run.any("scan_columns", scan::commands::scan_columns(st(), vec![]));
    let status = js(&run.ok("scan_status", scan::commands::scan_status(st())));
    for group in status["groups"].as_array().unwrap() {
        let mapping: Vec<Option<String>> = de(group["mapping"].clone());
        run.ok("scan_match", scan::commands::scan_match(st(), text(group, &["signature"]), mapping, None));
    }
    let summaries = js(&run.ok("scan_records", scan::commands::scan_records(st())));
    let records: Vec<String> = summaries.as_array().unwrap().iter().map(|r| text(r, &["id"])).collect();
    let detail = js(&run.ok("scan_record", scan::commands::scan_record(st(), records[0].clone())));
    // How sure Vision is differs between macOS versions: macOS 15 leaves a field or two of each person
    // open. Settling the first person's open fields makes at least one person clear on every version.
    if summaries.as_array().unwrap().iter().all(|r| r["clear"] != true) {
        for read in detail["reads"].as_array().unwrap() {
            if read["settled"] != true {
                run.any(
                    "scan_settle",
                    scan::commands::scan_settle(st(), records[0].clone(), text(read, &["field"]), true),
                );
            }
        }
    }
    let summaries = js(&run.ok("scan_records", scan::commands::scan_records(st())));
    let clear = summaries.as_array().unwrap().iter().filter(|r| r["clear"] == true).count();
    assert!(clear > 0, "nothing read cleanly: {summaries}");
    let (first, second, third) = (records[0].clone(), records[1].clone(), records[2].clone());
    run.any("scan_differences", scan::commands::scan_differences(st(), first.clone(), bea.clone()));
    run.any(
        "scan_edit",
        scan::commands::scan_edit(st(), second.clone(), "birth_date".into(), Some("1951-01-30".into())),
    );
    run.any("scan_settle", scan::commands::scan_settle(st(), third.clone(), "phone".into(), true));
    run.any("scan_join", scan::commands::scan_join(st(), third.clone(), None));
    run.any("scan_policy", scan::commands::scan_policy(st(), third.clone(), None, vec![]));
    run.ok("scan_unread", scan::commands::scan_unread(st()));
    run.any("scan_unread_decide", scan::commands::scan_unread_decide(st(), "missing".into(), None));
    let now_clear = js(&run.ok("scan_records", scan::commands::scan_records(st())));
    let clear =
        now_clear.as_array().unwrap().iter().filter(|r| r["clear"] == true && r["state"] == "open").count();
    run.ok("scan_approve_clear", scan::commands::scan_approve_clear(st(), clear));
    run.any("scan_decide", scan::commands::scan_decide(st(), second, de(json!({ "state": "approved" }))));
    run.write("scan_finish", scan::commands::scan_finish(st(), "lead".into(), false, true));
    run.ok("scan_stop", async {
        scan::commands::scan_stop();
        Ok(())
    });
    run.ok("scan_start", scan::commands::scan_start(st(), true, Some("add".into())));
    // The iPad or Mac takes the sent pages back out of the PDF.
    let added = run.ok("scan_add_document", scan::commands::scan_add_document(st(), sent_version));
    assert_eq!((added.pages, added.problem), (1, None), "the sent PDF holds the page");
    run.any("scan_page_remove", scan::commands::scan_page_remove(st(), "missing".into()));
    run.ok("scan_discard", scan::commands::scan_discard(st()));

    // Filling in missing info: the same printout fills the ZIP that the customers it added don't have.
    run.ok("scan_start", scan::commands::scan_start(st(), true, Some("fill".into())));
    let status = js(&run.ok("scan_status", scan::commands::scan_status(st())));
    assert_eq!(status["mode"], "fill");
    documents::dropped(Some(vec![page]));
    let token = text(&js(&run.ok("document_dropped", documents::document_dropped(st()))), &["0", "token"]);
    run.ok("scan_add", scan::commands::scan_add(st(), token));
    run.ok("scan_read", scan::commands::scan_read(st()));
    let status = js(&run.ok("scan_status", scan::commands::scan_status(st())));
    for group in status["groups"].as_array().unwrap() {
        let mapping: Vec<Option<String>> = de(group["mapping"].clone());
        run.ok("scan_match", scan::commands::scan_match(st(), text(group, &["signature"]), mapping, None));
    }
    let mut plan = js(&run.ok("scan_fill_review", scan::commands::scan_fill_review(st())));
    let is_ready = |plan: &Value| plan["entries"].as_array().unwrap().iter().any(|e| e["kind"] == "ready");
    // As above: where Vision reads on the CPU, a second look can read a printed ZIP another way, which leaves the
    // fill open. Settling the open values that were read makes someone ready on every Mac.
    if !is_ready(&plan) {
        let summaries = js(&run.ok("scan_records", scan::commands::scan_records(st())));
        for id in summaries.as_array().unwrap().iter().map(|r| text(r, &["id"])) {
            let detail = js(&run.ok("scan_record", scan::commands::scan_record(st(), id.clone())));
            for read in detail["reads"].as_array().unwrap() {
                if read["settled"] != true && !read["value"].is_null() {
                    run.any(
                        "scan_settle",
                        scan::commands::scan_settle(st(), id.clone(), text(read, &["field"]), true),
                    );
                }
            }
        }
        plan = js(&run.ok("scan_fill_review", scan::commands::scan_fill_review(st())));
    }
    let ready = plan["entries"].as_array().unwrap().iter().find(|e| e["kind"] == "ready").cloned();
    let ready = ready.unwrap_or_else(|| panic!("nobody to fill: {plan}"));
    run.any(
        "scan_fill_decide",
        scan::commands::scan_fill_decide(
            st(),
            vec![scan::commands::Step {
                id: text(&ready, &["id"]),
                target: Some(text(&ready, &["customer", "id"])),
                state: "approved".into(),
                used: vec![],
                version: ready["version"].as_i64(),
            }],
        ),
    );
    let plan = js(&run.ok("scan_fill_review", scan::commands::scan_fill_review(st())));
    let count = plan["summary"]["customers"].as_u64().unwrap() as usize;
    assert!(count > 0, "{plan}");
    run.write("scan_fill_apply", scan::commands::scan_fill_apply(st(), count, false, true));

    // Backups, the passphrase, and the lock.
    let folder = run.dir.path().join("backups");
    std::fs::create_dir(&folder).unwrap();
    run.db(|db| backup::schedule::set_folder(db, &folder)).unwrap();
    run.ok(
        "backup_set_schedule",
        backup::commands::backup_set_schedule(st(), backup::schedule::Schedule::Weekly),
    );
    run.ok("backup_run", backup::commands::backup_run(st()));
    run.ok("backup_progress", async { Ok(backup::commands::backup_progress()) });
    let status = js(&run.ok("backup_status", backup::commands::backup_status(st())));
    let entry = text(&status, &["backups", "0", "id"]);
    run.ok("backup_check", backup::commands::backup_check(st(), entry.clone()));
    run.ok("restore_choose_known", backup::commands::restore_choose_known(st(), entry));
    run.ok("replaced_list", backup::commands::replaced_list(st()));
    run.any("replaced_delete", backup::commands::replaced_delete(st(), "missing".into(), PHRASE.into()));
    run.ok("snapshot_list", backup::commands::snapshot_list(st()));
    run.ok("storage_usage", backup::commands::storage_usage(st()));
    run.ok("passphrase_confirm", backup::commands::passphrase_confirm(st(), PHRASE.into()));
    run.ok(
        "vault_change_passphrase",
        vault::commands::vault_change_passphrase(st(), PHRASE.into(), "lantern pebble autumn".into()),
    );
    // What `crate::lock` does once the windows are covered.
    run.st().vault().lock();
    // An unlock applies the date rules, which can write.
    run.ok(
        "vault_unlock_passphrase",
        vault::commands::vault_unlock_passphrase(st(), "lantern pebble autumn".into()),
    );

    let problems = run.problems.borrow();
    assert!(problems.is_empty(), "{problems:#?}");
    let ran = run.ran.borrow();
    let skipped: BTreeSet<String> = NOT_RUN.iter().map(|(n, _)| (*n).to_owned()).collect();
    let registered: BTreeSet<String> = REGISTERED.iter().map(|n| (*n).to_owned()).collect();
    let missing: Vec<&String> =
        registered.iter().filter(|n| !ran.contains(*n) && !skipped.contains(*n)).collect();
    assert!(missing.is_empty(), "commands neither run nor listed in NOT_RUN: {missing:?}");
    let both: Vec<&String> = ran.intersection(&skipped).collect();
    assert!(both.is_empty(), "listed in NOT_RUN but run: {both:?}");
    let unknown: Vec<&String> = skipped.iter().filter(|n| !registered.contains(*n)).collect();
    assert!(unknown.is_empty(), "NOT_RUN names no such command: {unknown:?}");
}
