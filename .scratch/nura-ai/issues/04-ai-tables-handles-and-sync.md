# AI tables, handles and their sync classes

Status: needs-triage
Blocked by: 02
Phase: 0
Spec: `spec.md` §4.5, §5.4

## Goal

Nura has the vault tables and synced settings the assistant needs, with sync classes set, and a handle map that mints, stores and resolves every handle kind per conversation.

## Scope

- One additive, idempotent migration in `vault/db.rs` for the §5.4 tables:
  - sync: `ai_conversation` (id, local title, created, updated, pinned, has_person), `ai_message` (conversation, role, canonical parts, cost, created), `ai_handle` (conversation, handle, kind, record ids or figure spec), `ai_chart` (handle, exact figures, `as_of`), `ai_release` (conversation or digest week, released cell keys and values), `ai_insight` (title, body in token form, refs, copies of referenced charts), `ai_digest` (week, findings, narration, narrated_by device id; two builds of one week merge field by field, later build wins), `ai_tpmo_count` (county_fips, organizations, plans, represents_all);
  - device-only: `ai_egress` and `ai_usage` (columns in ticket 11), `ai_mcp_client` (signer, display name, allowed, last used; Mac only).
- `ai_message` is insert-only while its conversation is live and is deleted with it.
- Register every table in `sync/classes.rs`. Add `ai.retention`, `ai.narrator_device`, `ai.insights`, `ai.release_config`, `agent.name`, `agent.phone`, `agent.email` and `agent.website` to the synced `setting` keys (`sync/classes.rs:268-274`). Other `ai.*` keys stay unlisted and device-only (`sync/classes.rs:410-414`).
- Add every new table to the egress map from ticket 01 as `Local`.
- `src-tauri/src/ai/handles.rs`:
  - `HandleMap::mint` and `resolve` for `p_`, `s_`, `ch_`, `e_`, `pl_`, `f_` and `src_`;
  - six random base32 characters after the prefix, unique within a conversation;
  - resolution checks conversation and kind; a handle from another conversation is a tool error;
  - `s_` stores frozen membership at creation; `ch_` stores frozen figures in `ai_chart`;
  - `f_` stores entity, period and unit for one figure in one tool result;
  - `src_` points into a local source registry;
  - rendering and actions re-check records and current permissions.
- Collision repair. When two devices mint the same handle before sync, keep the one with the lower create HLC and rename the other, the same way name collisions work in the iOS spec.
- Delete. Deleting a conversation trashes its messages, handles, charts and ledger rows in one `Batch`. Late rows for a trashed conversation follow the iOS spec's rule for live children of a trashed parent.
- Retention from the synced `ai.retention`: 90 days by default; 30, 90, 365 or never. Saved insights and digests stay until deleted.
- Add the §5.4 rows to `.scratch/ios-companion/spec.md` under "Sync class for each table".

## Acceptance criteria

- `sync::classes::tests::every_table_and_column_has_a_class` passes with the new tables and keys.
- `sync::coverage` passes. Any new command is run or in `NOT_RUN` with a reason.
- `ai::handles::tests`:
  - every minted handle matches `^(p|s|ch|e|pl|f|src)_[a-z2-7]{6}$`;
  - 100,000 mints in one conversation have no duplicates;
  - a handle from conversation A fails in conversation B, and a `ch_` passed where `s_` is expected fails;
  - an `s_` keeps its members after one of them changes status;
  - two devices minting the same handle end up with two distinct handles after sync repair.
- A chart opened on a second device shows the same figures from the synced `ai_chart` row.
- Deleting a conversation trashes its messages, handles, charts and `ai_release` rows in one batch.
- A conversation older than the retention setting is deleted. A saved insight that referred to one of its charts still shows the chart from its own copy.
- An `ai_message` update fails in a test.

## Test notes

- Synthetic vault fixtures. Run the migration twice and against a vault at the previous schema.
- Sync tests follow the `sync::tests` patterns from ios-companion ticket 03.

## Notes

- Files: `src-tauri/src/vault/db.rs`, `src-tauri/src/sync/classes.rs`, `src-tauri/src/ai/handles.rs`, `.scratch/ios-companion/spec.md`.
- `ai_tpmo_count` UI is in ticket 16. `ai_mcp_client` use is in ticket 21.

## Comments
