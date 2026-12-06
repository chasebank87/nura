# app_status and the Operational release rules

Status: needs-triage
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
