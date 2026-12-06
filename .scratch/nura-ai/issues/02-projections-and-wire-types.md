# Declared reads, wire types and the Outbound gate

Status: needs-triage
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
