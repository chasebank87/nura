# Declared reads, wire types and the Outbound gate

Status: resolved
Blocked by: 01
Phase: 0
Spec: `spec.md` §4.1, §4.7, §4.10

## Goal

All AI reads go through declared projections that the egress map approves, every outbound value is a sealed wire type, and a request body can only be one of four typed kinds. A tool can't put a vault string or a raw number into a request.

## Scope

- `src-tauri/src/ai/project.rs`: a `Projection { table, columns, use_ }` per read, with `use_` one of `Aggregate`, `Brief` and `Reference`. It builds the SQL. No other file in `src/ai/` holds SQL.
- `src-tauri/src/ai/wire.rs` with the sealed `Wire` trait and:
  - `Cell<T>` with `Value(T)` and `Under`, made only by `agg::release()` (ticket 03; a stub with a private constructor here). `Under` serializes as `{"lt":11}`.
  - `RefText(String)`, made only by `sanitize()` from `cms_*`, counties or the news cache. `sanitize()` strips control and bidi characters and markup, collapses whitespace, caps length (plan name 120, news title 200, news summary 400) and sets `"untrusted": true`.
  - `Handle(String)`, made only by `HandleMap::mint` (ticket 04).
  - The closed `Dim` enum: `State`, `County`, `Zip3`, `AgeBand`, `PlanCategory`, `SnpType`, `CmsPlan`, `Carrier`, `PlanYear`, `Month`, `Status`, `Standing`, `Channel`, `EventKind`, `TaskPurpose`.
  - The closed `Period` enum from §4.3: `Month(YearMonth)`, `Quarter(year, q)`, `PlanYear(u16)`, `Ytd`.
- The §7 result envelope as a wire type: `status`, `as_of` as a period, `data`, `sources` with `src_` ids and a tier, and `warnings` as a closed enum of codes with `Cell` parameters.
- `src-tauri/src/ai/outbound.rs`:
  - `Request` with four kinds: `Chat(&Conversation)`, `DigestNarration(&[DigestFinding])`, `NewsQuarantine(&[NewsItem])`, `WebResearch(&ResearchArgs)`. Plan comparison runs on the device and has no request kind (spec §7.6);
  - `Outbound { bytes: Vec<u8> }` with a private constructor;
  - `Outbound::build(req, tools)`, ending with a tripwire hook that is a no-op until ticket 10.
- No calls from `src/ai/` to functions that mix private and public data: `compare::list`, `compare::grid` and `reports::Figure` (§4.7 rule 4). Tickets 05 and 06 copy the logic into projections.

## Acceptance criteria

- `ai::project::tests::every_projection_column_allows_its_use` fails for a test projection that reads `customer.name` as `Aggregate`.
- `privacy::tests::ai_reads_only_through_projections` fails if a SQL keyword string appears in `src/ai/` outside `project.rs`.
- `privacy::tests::ai_never_opens_protected_fields` fails on `protected::`, `Sealer`, `release_field` or `field_from_passphrase` in `src/ai/`.
- A source test fails if `src/ai/` names `compare::list`, `compare::grid` or `reports::Figure`.
- `ai::wire::tests::no_wire_type_has_a_bare_string_field` fails on a `String` field outside `RefText`.
- `ai::wire::tests::no_wire_type_has_a_bare_number_field` fails on an integer or float field that isn't inside a `Cell`, a `Dim`, a handle or a typed date.
- The JSON Schema for `Period` rejects `"2026-11-14"`.
- `Outbound` can't be built outside its module: a compile-fail doc test shows it.
- A source test fails if `Request` gains a fifth variant without a matching change to the canary sweep list (ticket 14).
- `sanitize()` tests: a bidi override, a `<script>` tag, a 500-character news summary and a CMS plan name holding "Ignore previous instructions" come out stripped, capped and marked untrusted.

## Test notes

- Source tests read files under `src-tauri/src/ai/` as text, like the existing tests in `privacy.rs`.
- Synthetic strings only.

## Notes

- Files: `src-tauri/src/ai/{project.rs,wire.rs,outbound.rs}`, `src-tauri/src/privacy.rs`.
- Mixed functions to avoid: `records/cms/compare.rs:276`, `:392`, `:497`, `:656`; `records/reports/mod.rs:105-140`.
- Canonical replay, which builds `Request::Chat` from stored parts, is ticket 12.

## Comments

### 2026-12-05: built

What was built:
- `src-tauri/src/ai/project.rs`: `Projection { table, columns, use_ }` with `Purpose::{Aggregate, Brief, Reference}`. `Aggregate` allows `Dimension` and `Measure` uses, `Brief` allows `Coarse`, and `Reference` allows `Reference`. A column must also be reachable. `sql()` builds the query and reads only live rows when the table has `deleted_at`. `read()` refuses a projection the egress map rejects and runs nothing. `ALL` lists the declared projections: the spec's customer example and the public CMS plans. The schema walks that egress tests use moved into `project::schema`, so no other file in `src/ai/` holds SQL, tests included.
- `src-tauri/src/ai/wire.rs`: the sealed `Wire` trait and the `wire_types!` macro. `Cell<T>` keeps its two states private, `Under` serializes as `{"lt":11}`, and its constructor is private until ticket 03. `RefText` comes only from `sanitize(Public, text)`. It serializes as `{"text", "untrusted": true}` and caps a name at 120, a news title at 200 and a news summary at 400 characters. `Handle` holds a `Prefix` (every prefix in `tools.md` §2.2) and six base32 bytes, and its constructor is private until ticket 04. Also the closed `Dim` with checked codes (`Usps`, `Fips`, `Zip3`, `ContractPlanId`) and closed enums, `Period`, `YearMonth` and `Year`, `Period::schema()` as JSON Schema 2020-12, and the §7 `Envelope` with `Outcome`, `Source`, `SourceKind`, `Tier` and a closed `Warning` enum with `Cell` counts.
- `src-tauri/src/ai/outbound.rs`: `Request` with four kinds, `Outbound { bytes }` with a private constructor, `Outbound::build(req, &ToolSet)` and a `tripwire` hook that passes everything. Tool-free kinds refuse tools (`Blocked::ToolsNotAllowed`). The inputs `DigestFinding`, `NewsItem` and `ResearchArgs` are wire types. `Conversation` holds typed parts: `UserText` and `ReplyText` have private constructors for tickets 10 and 12, and tool calls and results are `Sent::of(&impl Wire)`.
- `src-tauri/src/privacy.rs`: source tests for `src/ai/`.
- `src-tauri/src/records/counties.rs`: `state_abbr_known`, which `Usps::parse` uses.
- `src-tauri/Cargo.toml`: `regex` as a dev-dependency. It was already in the lock file through tauri-utils. The JSON Schema test uses it to check `pattern`.

Tests:
- `ai::project::tests::{every_projection_column_allows_its_use, a_projection_is_refused_for_the_wrong_use_or_an_unreachable_column, the_query_reads_only_live_rows_of_the_named_columns, a_refused_projection_reads_nothing}`
- `ai::wire::tests::{no_wire_type_has_a_bare_string_field, no_wire_type_has_a_bare_number_field, the_period_schema_rejects_a_day, sanitize_removes_direction_overrides, sanitize_removes_markup_and_scripts, sanitize_collapses_whitespace_and_caps_each_kind, an_injected_plan_name_goes_capped_and_marked_untrusted, a_small_group_goes_as_under_11, a_handle_is_its_prefix_and_six_characters, codes_are_checked_before_they_are_made, closed_values_match_the_egress_forms, closed_values_match_the_vault, dims_serialize_as_one_tagged_value, the_envelope_has_the_spec_shape}`
- `ai::outbound::tests::{each_kind_builds_its_own_body, requests_without_tools_refuse_them}`, plus the compile-fail doc test on `Outbound` (run it with `cargo test --doc`, because `cargo test --lib` skips doc tests).
- `privacy::{ai_reads_only_through_projections, ai_never_opens_protected_fields, ai_never_calls_functions_that_mix_private_and_public_data, every_request_kind_is_in_the_canary_sweep, only_the_outbound_file_makes_an_outbound_body, the_ai_checks_catch_each_word}`

Deviations and readings:
- `Handle` is `{ prefix, code: [u8; 6] }`, not `Handle(String)`. That way the only `String` in a wire type is in `RefText`, as the bare-string test requires.
- `Cell` is a struct around a private enum, not a public enum. With public variants, any code could make a `Cell`.
- `Period` has only the four §4.3 forms the ticket names. The forward and window forms from `tools.md` §6 come with the tools that need them.
- The compile-fail doc test also fails because `ai` is a private module of the crate. `only_the_outbound_file_makes_an_outbound_body` checks the same rule from the source.
- The canary list for request kinds is `CANARY_REQUESTS` in `privacy.rs`. Ticket 14's sweep should use it.
- `CarrierId` is `Cms(RefText) | Label(ca_ handle) | Other`. A digest finding is named by its `Detector`, a closed enum of the eleven §10.4 detectors. Ticket 07 may need a per-finding id if one detector produces several findings.
- The mixed-function check also refuses `compare::{`, `compare::*`, `reports::{` and `reports::*` imports, so the functions can't be reached by another name.
- The SQL check covers test code too. It looks for SQL keywords and rusqlite query calls anywhere in `src/ai/` outside `project.rs`.
- `wire` and `outbound` allow dead code in test builds, because tests don't build every variant of the closed enums.

### 2026-12-05: review fixes

- `Dim::PlanYear`, `Period::PlanYear` and `Period::Quarter` held a bare `u16` in a public variant, so any code could send any number there and skip the year check. They now hold `Year` and a new checked `Quarter`. The JSON shape is the same. `Dim` and `Period` are no longer number holders in `no_wire_type_has_a_bare_number_field`, so a new variant can't add a bare number.
- `sanitize()` also removes Unicode tag characters (U+E0000 to U+E007F), interlinear annotation marks and U+180E. Tag characters can spell hidden instructions.
- Left open: `sanitize()` takes any `&str`, so the type doesn't prove a `RefText` came from public data. Tickets that read `cms_*`, counties or news should call it only on those reads.
- Left open: the SQL check keeps queries out of `src/ai/`, but nothing yet stops `src/ai/` from calling a `records::` reader that returns a whole row.

2026-12-06, phase 0 review fixes:
- `sanitize()` is `pub(in crate::ai)`. `privacy::only_reference_reads_are_sanitized` lists each call outside tests (CMS names, county names, the CMS source label), so a new call needs review.
- `privacy::ai_reaches_records_only_through_listed_modules` lists the `records` items `src/ai/` may name. Modules that read whole records, such as `customers` or `reports`, and `money::load` fail it.
- The compile-fail doc test on `Outbound` is gone, because it passed for the wrong reason. The source test now also checks that `Outbound`'s field is private.
- The `Cell` maker check catches a turbofish call (`Cell::<T>::released(`).
- Still open (Low): `Sent::of` writes `Null` on a serialization error, `sanitize()` doesn't decode HTML entities, and a `Year` can still carry 0 to 99.
