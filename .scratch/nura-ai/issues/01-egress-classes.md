# Give every vault column an egress class

Status: resolved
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

### 2026-12-05

Built the egress class map and the assistant's off-by-default switch.

- `src-tauri/src/ai/mod.rs`: `ENABLED` (`ai.enabled`, device-only) and `enabled(db)`, which is true only for `"1"`.
- `src-tauri/src/ai/egress.rs`: `Egress` (six classes), `Form` (how a value is coarsened for a use), `Use`, and `TABLES`, with one entry per vault table. A projectable table names every column, so a new column fails the walk. An unreachable table is `Local` as a whole. `uses(table, column)` returns `LOCAL` for anything the map doesn't know. `reachable(table, column)` is false for unreachable tables and for `EXCLUDED` (`policy.allowance`, `allowance_on`). `COUNTY_FIPS` is the one constant for the county. `Form::Money` names `COMMISSION` (`ai.commission`) as its off switch. `NEVER_TOGETHER` keeps `SnpType` and `AgeBand` out of one breakdown.
- `src-tauri/src/lib.rs`: `mod ai`, with dead code allowed outside tests because nothing reads the map yet.

Tests in `ai::egress::tests`: `every_table_and_column_has_a_class`, `the_walk_reports_a_new_column_or_table`, `identifiers_and_free_text_are_local_only`, `every_free_text_column_is_local_wherever_it_appears`, `the_county_goes_through_one_constant`, `the_capacity_goes_only_as_a_band`, `no_column_is_operational_yet`, `unreachable_groups_and_the_allowance_stay_out_of_projections`, `money_is_a_measure_that_the_commission_switch_turns_off`, `the_snp_type_never_shares_a_breakdown_with_an_age_band`, `public_plan_data_is_reference`, `the_field_table_in_the_spec`. In `ai::tests`: `the_assistant_is_off_until_turned_on`, `the_switch_stays_on_this_device`.

Readings where the spec left a choice:

- `cms_*` tables name every column instead of a table-wide `Reference` default, so a new CMS column is `Local` until someone decides. `cms_dataset.source` (free-text rule), `files` (the user's file names) and `imported_at` are `Local`.
- `appointment_proof.date` is Coarse as `valid | expiring_30_days | none`; `plan_type_ids` is Coarse as plan categories (what the proof covers, `soa_covers` in `tools.md` §6.1).
- `customer_interest.plan_type_id` is Dimension as a plan category.
- `activity.date` and `task.due_date` go as months, like the other dates, since §4.2 gives no form for them.
- `event_outcome` counts (`attended`, `prospects`, `leads`, `clients`) are Measure; `rating` is Dimension and Measure; `kind`, `status`, `date` and `capacity` are Dimension only.
- `folder` is unreachable as a whole, not only `folder.name`. `document_link` holds only ids, so it stays reachable with every column `Local`.
- Fields that `tools.md` adds beyond the §4.2 table (status_set, plan_year, attribution and others) stay `Local` here. Ticket 02 can widen them when it declares the projections that need them.


### 2026-12-05 (review)

OCR review of the ticket commit. One High finding, now fixed:

- The `Coarse` uses of `policy.plan_type` and `appointment_proof.plan_type_ids` used `Form::Category`, whose values include `ltc`, and `policy.carrier` used the aggregate `Form::Carrier`. `tools.md` §5.6 says one person's description shows LTC as `other` and a carrier that sells only SNP plans as `other_carrier`. They now use `Form::PersonCategory` (no `ltc`) and `Form::PersonCarrier`. A new test, `one_persons_description_never_names_ltc_or_an_snp_only_carrier`, checks that no `Coarse` use takes an aggregate-only form.

Left for later tickets:

- `cms_plan_detail.snp_type` allows `Reference` as rows and `Dimension` as `SnpType`. The map can't tell a direct CMS read from one joined to a policy, so ticket 02's projections must not take the `Reference` use on a policy join.
- `appointment_proof.date` keeps the ticket's `valid | expiring_30_days | none`. `tools.md` §6.1 also lists `expired` and `date_unknown`. Ticket 02 should settle which set is right.

2026-12-06, phase 0 review fixes:
- `snp_type` beside a policy: book tools now read a policy's CMS plan through `project::HELD_PLANS`, an `Aggregate` read that takes `snp_type` only as a `Dimension`. The plan key and drug flag are read on the device. `CMS_DETAILS`, the `Reference` read, is left to the CMS tools, and `privacy::no_file_joins_a_reference_snp_type_to_the_book` fails if a file that reads the book names it. The digest reads plan types through `CMS_TYPES`, which has no `snp_type`.
- `Form::ProofState` now has the five values in `tools.md` §6.1: `valid | expiring_30_days | expired | date_unknown | none`. `insights::proof_state` computes them, using 12 months of validity.
- `Form::can_share_breakdown` has a doc comment.
