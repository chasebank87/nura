# Give every vault column an egress class

Status: needs-triage
Phase: 0
Spec: `spec.md` §4.2, §4.7; `tools.md` §9.1

## Goal

Every column in the fully migrated vault schema has one egress class, and the build fails when a column has none. New columns default to `Local`, so a new field can't leak by accident.

## Scope

- New module `src-tauri/src/ai/mod.rs` with the feature switch stub, and `src-tauri/src/ai/egress.rs`.
- An `Egress` enum with the six classes: `Reference`, `Dimension`, `Measure`, `Coarse`, `Operational`, `Local`. No column is `Operational` yet. Ticket 23 names the columns the status functions read.
- A column can allow more than one use, each with its coarsening. `customer.status` is `Dimension` and `Coarse`. `customer.zip` is `Local` as ZIP5 and `Dimension` as ZIP3. `customer.birth_date` is `Local` as a date and `Dimension` as an age band. `appointment_proof.date` is `Coarse` only as `valid`, `expiring_30_days` or `none`.
- Fill the map from the field table in §4.2. Every column not listed is `Local`. Points that changed in revision 2:
  - `policy.cms_id` is `Dimension` as `Dim::CmsPlan`, `Local` per person.
  - `policy.plan_name` is `Local`, full stop.
  - `cms_plan_detail.snp_type` joined to a policy is `Dimension` as `Dim::SnpType`, `Local` per person, and can't share a breakdown with an age band.
  - `policy.sale_date`, `effective_date` and `end_date` are `Dimension` as month and never `Coarse`.
  - `event_attendee.*` is `Local`, except `role` and `attended` as `Measure`.
- Points that changed in revision 4:
  - `event.capacity` is `Dimension` only as a band (`under_11 | 11_25 | 26_50 | over_50 | none`);
  - `customer.zip` typed by the user becomes a `z_` handle in the redactor (ticket 10). The class stays `Local` as ZIP5 and `Dimension` as ZIP3;
  - the `change.*`, `sync_*`, `setting.*` row is split: raw rows stay `Local` and unreachable, and ticket 23 marks the named status columns `Operational`.
- Unreachable groups: `protected.*` (including `last4` and `match_tag`), `protected_undo`, `document.*`, `document_version.*`, `folder.name`, `scan_*`, `draft.*`, `change.*`, `sync_*`, `setting.*`.
- `policy.allowance`, `allowance_on` and `allowance_undo` are `Local` and excluded from AI projections and wire types.
- The free-text columns (`notes`, `reason`, `source`, `description`, `title`, `location`, `unmatched_reason`, `coverage`, `retired_reason`, `document_url`) are `Local` wherever they appear.
- Money columns in §4.2 are `Measure` with a flag that the synced setting `ai.commission` (R3) turns off.
- `cms_*` tables are `Reference`.

## Acceptance criteria

- `ai::egress::tests::every_table_and_column_has_a_class` walks the schema after all migrations, the same way `sync/classes.rs:367-396` does, and fails on any column the map doesn't name. A table-level `Local` default counts as a class, so unreachable tables don't have to list each column.
- A test adds a throwaway column to an in-memory vault and asserts the walk reports it.
- `customer.name`, `first_name`, `last_name`, `phone`, `email`, `address`, `member_id`, `notes`, `current_coverage`, `permission_source`, `policy.policy_number` and `policy.plan_name` resolve to `Local` with no other use.
- `customer.county_fips` resolves to `Dimension` through one constant, so switching it to `Local` (Q1, or the restricted release config in §13) is one edit plus tests.
- `plan.name`, `event.name`, `task.title` and `activity.notes` are `Local`.
- `event.capacity` resolves to a band, never the raw number.
- No column maps to `Operational` until ticket 23. A test asserts the list is empty.
- No other module reads the map yet. `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` pass.

## Test notes

- Unit tests only, against the migrated in-memory vault from `vault/db.rs`.
- One table-driven test asserts the class of every column named in §4.2, so a review of the table and the code is one diff.

## Notes

- Files: `src-tauri/src/ai/mod.rs`, `src-tauri/src/ai/egress.rs`, `src-tauri/src/lib.rs` for `mod ai`.
- Pattern: `src-tauri/src/sync/classes.rs:367-396`, `:398-407`.
- The public cache tables live in a separate SQLite file (§5.4). They are `Reference`, but this walk covers the vault only. Ticket 17 adds a check for the cache file.
- `ai_*` tables arrive in ticket 04, which adds them to this map as `Local`.

## Comments
