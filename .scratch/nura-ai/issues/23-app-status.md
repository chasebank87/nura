# app_status and the Operational release rules

Status: resolved
Blocked by: 01, 03, 22
Phase: 1
Spec: `spec.md` §4.2, §4.3, §7.1, §12.2; `tools.md` §3.5, §5.2, §6.16, §9

## Goal

Nura can answer questions about backup, sync, devices, security, reminders, storage, setup, scans and its own spend. No value it sends moves when one customer's record changes, so day-to-day differencing shows nothing about a person.

## Scope

- The `Operational` columns in `src-tauri/src/ai/egress.rs` (`tools.md` §9.1). Ticket 01 adds the class. This ticket names the columns the status functions read, and splits the `change.*`, `sync_*`, `setting.*` row: raw rows stay unreachable, and only the named columns are Operational.
- `app_status({topic})` in `src-tauri/src/ai/tools/app.rs`, per `tools.md` §9.2, phase 1, not on MCP:
  - setup sends `customers_added: bool`. `src/lib/today/setup.ts:40` needs only `f.customers > 0`. The customer count is display-only;
  - backup sends no customer or policy totals;
  - sync sends `has_stuck` and `has_unknown` as booleans. Queue sizes and the unknown count are display-only;
  - reminders: `scheduled_7_days` is display-only;
  - storage `document_files` and scan `people` are Cells on the Monday snapshot, and enter the ledger under the same key as the matching `find` or `book_breakdown` cell (`tools.md` §5.3 item 10).
- App-state kinds for `find` (`tools.md` §6.16): trash, backup, snapshot, replaced, sync_issue, egress, saved_view, recent.
- Change, Trash and sync issue classes from the lineage (`tools.md` §5.2). A set is agent-own only when its lineage pins the record kind to one that can never link to a customer, policy or attendee. Rust classes a Trash batch by the whole batch, not its main record.
- The `⟦app.topic.field⟧` namespace (`tools.md` §3.5) in `ai_render_token`. Device-only values render "Shown on the device that asked" on other devices.

## Acceptance criteria

- The egress walk fails when a projection reads `change.before`, `sync_parked.record` or a `setting` value that isn't on the Operational list.
- Adding one customer between two `app_status(setup)` calls, once the step is done, gives byte-identical model-visible output.
- Two `app_status(backup)` results a day apart differ only in Age fields. Neither holds a customer or policy count.
- A sync queue that grows from 3 to 4 pending rows because one customer changed gives byte-identical `app_status(sync)` output. `has_stuck` turns true only when a pending, waiting, too-large or damaged row exists.
- `app_status(reminders)` output holds no `scheduled_7_days`.
- `app_status(storage)` releases `document_files`, then `find(document, ...)` with a difference of 1 to 10 from it is suppressed by the ledger.
- `find(trash, kind: task, deleted: today)` then `rows()` returns the same `rows_need_person_scope` envelope for an empty set, a set of unlinked tasks only and a set with linked tasks.
- A Trash batch whose main record is an event but which also holds a task linked to a customer is person-bearing.
- `find(sync_issue, record_kind: plan)` returns rows. `find(sync_issue)` with no `record_kind` refuses rows.
- `⟦app.backup.last_verified⟧` renders on the asking device and "Shown on the device that asked" on another.
- Coverage rows #101, #183 to #198 and #214 to #217 in `tools.md` §11 answer with the fake model. Row #217 answers with `has_unknown` and a display token.

## Test notes

- Rust tests with a fixed clock and a synthetic vault. Differencing tests run the same call twice with one change in between and compare the bytes.

## Notes

- Files: `src-tauri/src/ai/egress.rs`, `src-tauri/src/ai/tools/app.rs`, `src-tauri/src/records/render_token.rs`.
- Sources: `schedule::status` (`vault/backup/schedule.rs:314`, with `Warning` and `Status` at `:293-312`), `sync/commands.rs:66-128`, `keyring::list` (`sync/keyring.rs:319`), `reminders.rs:47-255`, `scan/commands.rs:59-104`, as listed in `tools.md` §9.2.

## Comments

### 2026-12-06: built

What it does now:

- `egress.rs` splits the `change.*`, `sync_*`, `setting.*` row. `change`, `setting`, `sync_row`, `sync_meta`, `sync_parked`, `sync_skew`, `sync_notice`, `sync_restore` and `sync_unknown` are named tables. The columns the status functions read are a new `Operational` class, and instants are `Operational` as `Form::Age`. `change.before`, `change.after`, `sync_parked.record` and `sync_unknown.kept` are in `EXCLUDED`, so no projection can read them. A setting's value is Operational only for a key in `OPERATIONAL_SETTINGS`. `project.rs` adds `Purpose::Operational` and `SettingsRead`, and a read that names any other key fails the walk.
- `app_status({topic})` is in `src-tauri/src/ai/tools/app.rs` (phase 1, not on MCP). It has 11 topics, each with a closed output schema. Setup sends `customers_added` as a flag. Backup sends no customer or policy totals. Sync sends `has_stuck` and `has_unknown` as flags, plus issues by kind and record kind as Cells that hide 1 to 10. Reminders leaves out the daily time and how many reminders are scheduled. `storage.document_files` counts documents on the Monday copy under the ledger key of `find(document)`. `scan.people` goes through the ledger too. Sizes are rounded to two significant figures.
- Device-only facts (files on disk, Touch ID or Face ID, notification permission) come through a `Device` trait. A turn passes `Live`, made before it takes the vault, and tests pass `Fake`. `Ctx` now carries `now` and `device`.
- `find` takes the app-state kinds trash, backup, snapshot, replaced, sync_issue, egress, saved_view and recent, with the filters of §6.16. The class comes from the lineage. Trash is agent-own only when `kind` pins plan, event, plan_type or activity_type. A sync issue is agent-own only when `record_kind` pins plan, plan_type or activity_type. Recent is never agent-own. A person-bearing set's count is `withheld`, and `rows` refuses it with `rows_need_person_scope` before reading anything. A Trash batch's kind is the first kind in it that can link to a customer, so an event deleted together with a client's task counts as a task batch (`trash::held`, `app::batch_kind`).
- The renderer handles `⟦app.topic.field⟧`. The agent stamps the asking device on `app_status` and `data_freshness` results. The value renders on that device. Another device shows "Shown on the device that asked". A topic no call asked for shows "Nura can't show that". Token.svelte knows the new `elsewhere` kind.

Files: `src-tauri/src/ai/{egress,project,agg,agent,wire}.rs`, `ai/tools/{app,mod,find,rows,kinds,coarse}.rs`, `ai/tools/app/tests.rs`, `ai/agent/tests.rs`, `ai/tools/tests.rs`, `records/{render_token,trash,visits,settings,commands}.rs`, `reminders.rs`, `scan/mod.rs`, `sync/{commands,restore,unknown}.rs`, `vault/mod.rs`, `vault/backup/{commands,restore,schedule}.rs`, `privacy.rs`, `src/lib/ai/Token.svelte`.

Tests are in `ai::tools::app::tests`:

- Setup, sync and backup differencing: the same call twice with one change in between, comparing bytes or allowing only the Age to differ.
- Reminders without `scheduled_7_days`.
- Storage's `document_files`, then a medical `find(document)` count 5 away. It goes out in a fresh conversation and is withheld after the storage call.
- Trashed-task rows: one identical refusal for an empty set, unlinked tasks and a client's task.
- An event-and-client-task batch counts as person-bearing.
- `find(sync_issue, record_kind: plan)` gives rows, and an unpinned set is refused.
- `⟦app.backup.last_verified⟧` on the asking device and on another.
- Every topic fits its schema.
- Coverage rows #101, #183 to #198 and #214 to #217 run with the fake model. Row #217 renders `⟦app.sync.unknown⟧`.

Other tests: egress tests for the Operational columns and the unreachable raw rows, and a project walk test for the change images, the parked record and off-list settings. Full lib suite: 1117 passed, 9 ignored. clippy, fmt, `bun run check` and `bun test scripts` are clean.

Deviations and simplest readings:

- App-state kinds read live state on this device, not a start-of-day copy, because none of it is in the copies. That is also why every person-bearing app-state set is `withheld` rather than given a k-gated count.
- `find(change)` isn't built, since its coverage rows (#201 to #206) aren't in this ticket. The `change` columns are classed so it can use them.
- A sync issue's `record_kind: event` is not agent-own: a parked record's event kind can't be read, so a meeting can't be told apart.
- Trash `kind` takes every kind the batch holds into account. An event batch that holds attendees counts as `attendee`, so `find(trash, kind: event)` finds only events deleted with no person-bearing parts.
- `recent` holds customers only, so `show()` lists them, and its count is withheld. `saved_view` counts views by list and never sends labels.
- `passphrase.due` is a flag and `confirmed` an Age; the due date is `⟦app.passphrase.due_on⟧`. Snapshot and replaced expiries use a forward bucket (`Until`). Skew sends `over_day` in place of a raw `ahead`. Egress rows send `cost_cents` and no `tools` field.
- The app namespace has one token that §3.5 doesn't list, `⟦app.sync.unknown⟧`, which row #217 needs.
- `scan.people` has no matching `find` kind, so its ledger key is `app_status`/customers/`scan=people`.
- `bk_`, `sn_`, `rv_`, `eg_` and `tb_` token rendering isn't built. The model answers those rows through `rows()`.

### 2026-12-06: review fixes

An OCR review of `ed0fb9a` covered 27 of 27 reviewable files. It found no Critical or High issues. These were fixed:

- Medium: `Live` read folder sizes and asked macOS whether reminders are allowed only when a tool asked. That happened inside `run_tool`'s write batch, and `ns_notify_state` can wait up to 5 seconds, so the vault could stay held that long. `Device` now has `usage()` and `kept()`, both cached once per turn, and `warm(Needs)`. `run_tool` calls `warm` with `Needs::of(tool, args)` before it takes the vault.
- Medium: `ai_render_token` built `Live` on the async command thread, which locks the vault mutex and reads the keys. It now builds `Live` and warms it inside `blocking`, before the vault is taken.
- Low: `APP_SETTINGS` is now `egress::OPERATIONAL_SETTINGS`, so there is one list. `⟦app.passphrase.due_on⟧` uses `settings::CONFIRM_DAYS` in place of a copied 30.

Still open:

- `scan.people` reads the live scan and not the Monday copy. Scan tables aren't in the copies. The count is still ledger-keyed and hides 1 to 10.
