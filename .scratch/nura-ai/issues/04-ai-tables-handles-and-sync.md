# AI tables, handles and their sync classes

Status: resolved
Blocked by: 02
Phase: 0
Spec: `spec.md` §4.5, §5.4; `tools.md` §2

## Goal

Nura has the vault tables and synced settings the assistant needs, with sync classes set, and a handle map that mints, stores and resolves every handle kind per conversation.

## Scope

- One additive, idempotent migration in `vault/db.rs` for the §5.4 tables:
  - sync: `ai_conversation` (id, local title, created, updated, pinned, has_person, public_only, snapshot_id, week_cut, day_cut, pinned watermark), `ai_message` (conversation, role, canonical parts, cost, created), `ai_handle` (conversation, handle, kind, record ids or figure spec, plus the `tools.md` §2.1 columns: origin, lineage, member_kind, sort, withheld, person_scoped, scope, spec), `ai_chart` (handle, exact figures, `as_of`), `ai_release` (conversation or digest week, released cell keys and values), `ai_insight` (title, body as plain text with no tokens, refs, copies of referenced charts), `ai_digest` (week, findings, narration, narrated_by device id; two builds of one week merge field by field, later build wins), `ai_tpmo_count` (county_fips, organizations, plans, represents_all). `ai_plan` and `ai_comparison` are added by tickets 24 and 25;
  - device-only: `ai_egress` and `ai_usage` (columns in ticket 11), `ai_snapshot` (ticket 03), `ai_mcp_client` (signer, display name, allowed, last used; Mac only).
- `ai_message` is insert-only while its conversation is live and is deleted with it.
- Register every table in `sync/classes.rs`. Add `ai.retention`, `ai.narrator_device`, `ai.insights`, `ai.release_config`, `ai.commission`, `agent.name`, `agent.phone`, `agent.email` and `agent.website` to the synced `setting` keys (`sync/classes.rs:268-274`). Ticket 24 adds `ai.plan`, `ai.plan_daily_cap`, `ai.plan_days` and `ai.playbook.*`. Other `ai.*` keys stay unlisted and device-only (`sync/classes.rs:410-414`).
- Add every new table to the egress map from ticket 01 as `Local`.
- `src-tauri/src/ai/handles.rs`:
  - `HandleMap::mint` and `resolve` for every prefix in `tools.md` §2.2: `p_`, `pol_`, `t_`, `a_`, `pl_`, `pt_`, `at_`, `ca_`, `e_`, `vn_`, `fo_`, `d_`, `tg_`, `z_`, `s_`, `ch_`, `f_`, `src_`, `pr_`, `cmp_`, `tb_`, `bk_`, `sn_`, `rv_`, `dev_`, `eg_` and `cr_`;
  - the `origin` rule: `p_`, `pol_`, `t_`, `a_`, `fo_`, `d_` and `z_` mint only with `origin: user`, from the composer chip, "Ask Nura about this" or the redactor. A tool call that tries to mint one fails;
  - `has_person` set when any handle resolves to exactly one customer, including a user-introduced `e_` of kind `meeting` linked to a customer, never from a set's size;
  - six random base32 characters after the prefix, unique within a conversation;
  - resolution checks conversation and kind; a handle from another conversation is a tool error;
  - `s_` stores frozen membership at creation; `ch_` stores frozen figures in `ai_chart`;
  - `f_` stores entity, period and unit for one figure in one tool result;
  - `src_` points into a local source registry;
  - rendering and actions re-check records and current permissions.
- Collision repair. When two devices mint the same handle before sync, keep the one with the lower create HLC and rename the other, the same way name collisions work in the iOS spec.
- Delete. Deleting a conversation trashes its messages, handles, charts and ledger rows in one `Batch`, and the `ai_comparison` rows once ticket 25 adds them. Late rows for a trashed conversation follow the iOS spec's rule for live children of a trashed parent.
- Retention from the synced `ai.retention`: 90 days by default; 30, 90, 365 or never. Saved insights and digests stay until deleted.
- Add the §5.4 rows to `.scratch/ios-companion/spec.md` under "Sync class for each table".

## Acceptance criteria

- `sync::classes::tests::every_table_and_column_has_a_class` passes with the new tables and keys.
- `sync::coverage` passes. Any new command is run or in `NOT_RUN` with a reason.
- `ai::handles::tests`:
  - every minted handle matches `^(p|pol|t|a|pl|pt|at|ca|e|vn|fo|d|tg|z|s|ch|f|src|pr|cmp|tb|bk|sn|rv|dev|eg|cr)_[a-z2-7]{6}$`;
  - a tool that tries to mint a `p_` gets an error, and the composer chip path mints one with `origin: user`;
  - a user-introduced `pol_` sets `has_person`; so does a user-introduced meeting `e_` linked to a customer; an `s_` of one person doesn't;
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

### 2026-12-05: built

What was built:
- `src-tauri/src/vault/db.rs`: `AI_TABLES`, one additive migration with `IF NOT EXISTS` throughout. The eight synced tables are record tables (`id`, `version`, `created_at`, `updated_at`, `deleted_at`, `deleted_batch`), so Batch, undo, Trash, purge and sync handle them like any record. A `BEFORE UPDATE` trigger refuses any change to an `ai_message` row apart from the trash columns. `ai_handle` has a partial unique index on (conversation, handle) for live rows. The device-only tables are `ai_egress`, `ai_usage`, `ai_snapshot` and `ai_mcp_client`.
- `src-tauri/src/records/assistant.rs`: the SQL for the assistant's rows, because `src/ai/` may hold none. It covers starting a conversation, its flags, `has_person`, insert-only messages, storing and finding handles, charts, the release ledger (per conversation or per digest week), saved insights (plain text only), the live checks rendering needs, `delete_conversation` (one Batch), retention (`ai.retention`, `expire`) and `digest_id`. Retention runs at each unlock in `Vault::clean_up`.
- `src-tauri/src/ai/handles.rs`: `HandleMap` with `mint`, `resolve` and `recheck`. `Minter` (chip, "Ask Nura about this", redactor, tool) gives the origin. `Target` covers records, local values, frozen sets, charts (figures in `ai_chart`), figures, sources, proposals and comparisons. Codes are six base32 characters from the system random source, drawn again when taken.
- `src-tauri/src/ai/wire.rs`: `Prefix::ALL` and `Prefix::from_text`. `Handle::minted` is now `pub(super)`, and the new `Handle::parse` is too.
- `src-tauri/src/records/trash.rs`: owner links for messages, handles, charts and ledger rows, so a late row for a trashed conversation joins its batch. There is a new uniqueness rule, `Unique::Handle`.
- `src-tauri/src/sync/repair.rs` and `apply.rs`: a new `Loss::Rename`. When two live handles share a name, the row with the lower create HLC keeps it. The other gets a name derived from its row id, so every device picks the same one.
- `src-tauri/src/sync/classes.rs`: the eight tables, the four device-only ones, and the nine synced setting keys. `src-tauri/src/ai/egress.rs`: every new table is `Local`. `.scratch/ios-companion/spec.md`: rows added under "Sync class for each table".
- `records::log` and the handle lookup now use cached statements. A plain index on (conversation, handle) keeps a mint from scanning the table.

Tests:
- `ai::handles::tests::{every_minted_handle_matches_the_pattern, a_tool_cannot_mint_a_person_and_the_chip_mints_one_as_the_users, a_users_policy_or_meeting_with_a_customer_sets_has_person_and_a_set_of_one_never_does, a_hundred_thousand_mints_in_one_conversation_have_no_duplicates, a_taken_code_is_drawn_again, a_handle_from_another_conversation_or_of_another_kind_is_a_tool_error, a_set_keeps_its_members_after_one_changes_status, rendering_rechecks_the_records_a_handle_points_at, a_public_only_conversation_takes_no_chips_or_person_handles, a_figure_and_a_chart_are_stored_frozen, deleting_a_conversation_trashes_its_messages_handles_charts_and_ledger_in_one_batch, an_old_conversation_goes_and_a_saved_insight_keeps_its_chart, two_devices_minting_the_same_handle_end_with_two_after_sync, a_chart_opened_on_a_second_device_shows_the_same_figures, a_message_that_arrives_for_a_deleted_conversation_joins_it_in_trash, deleting_a_conversation_on_one_device_deletes_it_everywhere, two_builds_of_one_weeks_digest_merge_into_one_row}`
- `records::assistant::tests::{a_message_never_changes_but_goes_to_trash_with_its_conversation, a_message_needs_a_live_conversation, retention_reads_the_synced_setting_and_defaults_to_90_days, retention_counts_from_the_last_message_and_never_keeps_everything, an_insight_is_plain_text, every_base32_character_can_come_out}`
- `sync::classes::tests::the_assistants_vault_wide_settings_sync_and_its_device_switches_stay`, plus `every_table_and_column_has_a_class` with the new tables.
- `vault::db::tests::the_assistant_tables_are_additive_and_idempotent_on_a_vault_from_the_previous_schema` runs the migration on a vault at the previous schema, then twice more.
- `sync::format_tests` has a fixture row for each new table. Whole lib suite: 780 passed, 8 ignored. Clippy and fmt are clean.

Deviations and readings:
- Two columns go beyond §5.4. `ai_handle.spec` holds a local value (`ca_` label, `vn_` venue, `z_` ZIP, `tg_` group key) and a `src_` registry key, as well as the `pr_` spec and `cmp_` row id that `tools.md` §2.1 names. `ai_handle.records` holds the record ids. Uniqueness is on the full handle text (`p_x` and `s_x` can share a code).
- `ai_egress` has only `id`, `device_id` and `at`, and ticket 11 adds its other columns. `ai_usage` (month, device id, cost, requests) and `ai_snapshot` (cut, cut kind, watermark, projections) follow §5.4. Ticket 03 may add to `ai_snapshot`.
- A user-introduced `t_` or `a_` sets `has_person` even without a customer link. The rule is `tools.md` §2.1 read literally, and it errs toward privacy. A meeting counts as linked to a customer through an attendee, activity or task. A document counts through a `customer` or `policy` link.
- In a `public_only` conversation, every user mint except a redactor `z_` is refused.
- Origin is enforced both ways. `p_`, `pol_`, `t_`, `a_`, `fo_`, `d_` and `z_` are user-only (`z_` from the redactor only). `s_`, `ch_`, `f_`, `src_`, `pr_`, `cmp_`, `tg_` and the app-state kinds are tool-only.
- "Current permissions" in `recheck` means the record is still live. Contact rules belong to the action tickets.
- A rename repair changes only the losing row. Messages the losing device wrote before sync still show the old name, which now resolves to the winner. A collision needs two devices to draw the same 6 characters in the same conversation before sync, and messages are insert-only, so they aren't rewritten.
- A trashed conversation doesn't appear in the Trash list, which has no conversation kind. The 30-day purge still removes it.
- The golden fixtures of format 1 stay unchanged. `AFTER_FORMAT_1` lists the new tables, which a format 1 build reads as rows of an unknown table.


### 2026-12-05: review fixes

An OCR review of the ticket's commit found one High issue. A meeting linked to a customer only through a sold policy (`event_policy`), or through an activity or task that names a policy, didn't set `has_person`. `tools.md` §2.1 and the person-bearing row in §5 count those links, so the conversation stayed out of person mode. `records::assistant::meeting_with_customer` now counts them, and the `has_person` test covers both.

Left open (Medium): after a rename repair, messages that the losing device wrote before sync still show the old name, and it now resolves to the winning handle. This is the reading noted above. It needs the same 6 characters drawn in one conversation on two devices before sync.

2026-12-06, phase 0 review fix: the rename repair keeps the losing handle's old name in a new synced column, `ai_handle.former`. A name that any handle of the conversation lists as `former` resolves to no handle, because earlier messages use it for two different rows. A lookup gets `unknown_handle`, never the wrong record. Also added `every_prefix_is_listed_once` for `Prefix::ALL`.
