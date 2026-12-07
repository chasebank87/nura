# Nura AI egress inventory: vault fields by table

Scope: the vault schema (`src-tauri/src/records/schema.sql`), every later migration that adds columns (`src-tauri/src/vault/db.rs:25-54`), and the record modules. All paths below are relative to `/Users/chase/.t3/worktrees/nura/nura-ai-spec-a1e923a0580aa7ea/src-tauri/src/`.

## 0. Findings that change the spec

1. **There is precedent for a per-column map that tests check.** `sync/classes.rs:1-2` gives every table and column a sync class (`Sync` / `Device` / `Derived`), and a test checks that list against the real schema, so a new column fails the build until someone classifies it. An `egress::classes` module built the same way (table → column → `EgressClass`) would make the AI privacy rule enforceable in the same way. `DEVICE_ONLY` is at `sync/classes.rs:282-317`.
2. **The network ban is enforced by a test, and it will fail on purpose.** `privacy.rs:44-48` allows exactly one network file (`swift/shared/CmsDownload.swift`) and one host (`www.cms.gov`). The test `nothing_connects_but_the_cms_download_and_sync` (`privacy.rs:124`) and the crate checks `no_http_or_tls_crate_is_in_the_tree` and `a_macos_build_has_no_http_or_tls_client` (`privacy.rs:236`, `:263`) will fail any OpenRouter client. The spec has to amend these tests deliberately, for example by adding a second allowed file and host (`openrouter.ai`) and requiring that every request body passes through the egress filter. `page_loads_nothing_remote` (`privacy.rs:278`) also blocks webview fetches, so the LLM call has to live in Swift or Rust, not in the Svelte UI.
3. **The schema has no column for gender, health conditions, medications, doctors, income, LIS/Extra Help or Medicaid.** That kind of data can only appear in:
   - free text: `customer.notes`, `customer.current_coverage`, `activity.notes`, `task.title`/`task.notes`, `policy.notes`, event, attendee and outcome notes, document names, descriptions and categories
   - document file contents
   - `policy.allowance`
   - by inference from a person's plan: a D-SNP implies Medicaid or dual eligibility, a C-SNP implies a chronic condition, and an LTC interest is suggestive

   Free text therefore carries most of the health and financial risk.
4. **No "turning 65" or age logic exists in Rust.** A search for `65`, `turning`, `birthday` and `age` in `records/` and `reminders.rs` found nothing. Age and T65 would be new derived values computed from `customer.birth_date`. Unverified: whether the Svelte frontend computes age; I did not search `src/`.
5. **Two kinds of health and ID data are already kept out of views:**
   - `protected` (SSN, MBI) is encrypted with the field key and never appears in a change image, a list or a search (`schema.sql:54`).
   - `policy.allowance` and `allowance_on` are stripped from every image (`records/mod.rs:514-517`), and the module comment says they are kept out of lists, search and reminders (`allowance.rs:1-2`). Note that they are stored in plaintext inside SQLCipher, not separately sealed.
6. **`policy.snapshot_is_current` is always written as 0** (`plans.rs:486`). No other writer was found; it looks vestigial (unverified).

## 1. Proposed classes

| Class | AI egress rule (proposal) |
|---|---|
| `public-identifier` | May go to the LLM per record only when the user asked about that person. Email: keep local by default (contact data the LLM rarely needs). |
| `quasi-identifier` | Never per record. Send only as aggregates or buckets (age band, county counts with k ≥ a threshold). |
| `sensitive-health` | Never. |
| `financial` | Agent-business money (commission, residual, event costs) as aggregates only. Customer financial status (Medicaid, LIS) never exists as a column; see §0.3. |
| `regulated-id` | Never, including `last4` and `match_tag`. |
| `free-text` | Never. It can hold health data and prompt-injection text, and the local side cannot fully classify it. |
| `operational` | Allowed. Per-record values are allowed when keyed by a local handle and not joined to a person (see the linkage note in §4). |
| `public-reference` *(new class)* | CMS public files and county/ZIP tables. Always allowed. |

Every record table carries the same bookkeeping columns: `id TEXT` (UUID), `version INTEGER`, `created_at`, `updated_at` and `deleted_at` (INTEGER, UTC seconds), and `deleted_batch TEXT` (`schema.sql:1-2`, `records/mod.rs:614-616`).
- Class: operational.
- Recommendation: don't send raw UUIDs. Map them to per-session opaque handles so the model never sees stable vault IDs.

Injection-capable means user-entered or scanned free text that would be dangerous if it ever reached the model; these fields are marked with ⚠.

## 2. Field inventory

### customer: `schema.sql:26-37`; `first_name`/`last_name` from `customers.rs:232-233`; `member_id` from `customers.rs:245`

| column | type | meaning | class | notes |
|---|---|---|---|---|
| name | TEXT NN | full name; always `first_name` + `last_name` joined (`customers.rs:166-167`, `settle_names` at `:205`) | public-identifier | ≤200 chars (`customers.rs:40`) |
| first_name / last_name | TEXT | name parts | public-identifier | ≤100 each |
| email | TEXT | email | public-identifier (default: keep local) | format-checked (`customers.rs:85-93`) |
| phone | TEXT | phone | public-identifier | 7-15 digits (`customers.rs:94-98`) |
| address | TEXT | street address, free form | public-identifier ⚠ | ≤500 chars of free text, so it can carry injection |
| zip | TEXT | ZIP or ZIP+4 | public-identifier | validated (`customers.rs:55-61`) |
| county_fips | TEXT | 5-digit county FIPS | quasi-identifier | validated against the county list (`customers.rs:72-77`). Each county is public-reference on its own. |
| birth_date | TEXT | YYYY-MM-DD | quasi-identifier | not in the future (`customers.rs:78-82`). Source for derived age and T65 (none exist today). |
| member_id | TEXT | carrier member ID, e.g. H12345678; not a policy number (`customers.rs:30`) | regulated-id | SSN/MBI-shaped values are refused (`customers.rs:62-71`). Health plan beneficiary number. |
| current_coverage | TEXT | free description of existing coverage | free-text + sensitive-health/financial ⚠ | ≤500. Can say "Medicaid", "VA", "Extra Help" and the like. |
| notes | TEXT | agent notes | free-text ⚠ | ≤20,000 |
| join_date | TEXT | date the person became a customer | operational | |
| status | TEXT | lead / prospect / client / inactive | operational, **derived** | automatic rule in `customers.rs:451-484`: in force → client; lost coverage while a client → inactive; unless pinned |
| status_pinned | INTEGER | user overrides the automatic status | operational | |
| was_client | INTEGER | ever had coverage in force | operational, **derived** (`customers.rs:476-478`) | |
| had_in_force | INTEGER | coverage in force at the last evaluation | operational, **derived** (`customers.rs:465`) | |
| do_not_contact | INTEGER | DNC flag | operational (compliance) | must gate any outreach the AI suggests |
| permission | TEXT | PTC: unknown / granted / denied / unverified | operational (compliance) | |
| permission_refused | INTEGER | refused flag | operational | |
| permission_date | TEXT | date of PTC | operational | |
| permission_source | TEXT | how PTC was obtained, e.g. "Phone call" | free-text ⚠ | ≤200 (`consent.rs:212`) |
| permission_channels | TEXT JSON | `["call","text","email","mail"]` subset (`consent.rs:37-59`) | operational | |
| review | TEXT JSON | field names still to check, plus `permission`, `commission_unverified`, `residual_unverified` (`commands.rs:185-187`, `money.rs:18-19`) | operational | |

Sync classes: `status`, `was_client` and `had_in_force` are `Derived` (`sync/classes.rs:83-86`).

### customer_interest: `schema.sql:39-42`

| column | type | meaning | class |
|---|---|---|---|
| customer_id | TEXT FK | person | operational (link) |
| plan_type_id | TEXT FK | interested plan type (MA, Supplement, PDP, LTC, or custom) | operational, but per person it is sensitive by linkage (an LTC interest is health-suggestive) |

### status_history: `schema.sql:44-48`

| column | type | meaning | class |
|---|---|---|---|
| customer_id | TEXT FK | person | operational |
| old_status / new_status | TEXT | status transition | operational |
| entered_at | INTEGER | when | operational |
| reason | TEXT | "Set by hand", "Unpinned", or automatic (`customers.rs:304`, `:531`) | free-text (mostly system-generated) |
| automatic | INTEGER | written by the rule | operational |
| policy_id | TEXT | policy that triggered it | operational |

Used by the funnel report (`reports/funnel.rs:1`).

### consent_history: `consent.rs:21-27`

Columns `customer_id`, `permission`, `refused`, `channels` (JSON), `date`, `source` ⚠ (free-text), `do_not_contact`, `entered_at`. Earlier PTC answers. Class: operational, except `source`, which is free-text.

### appointment_proof (Scope of Appointment): `schema.sql:50-53`

| column | type | meaning | class |
|---|---|---|---|
| customer_id | TEXT FK | person | operational |
| date | TEXT | SOA date | operational |
| plan_type_ids | TEXT JSON | plan types covered by the SOA | operational |
| document_id | TEXT | linked signed SOA document | operational (link); the document content is sensitive |

### protected (sealed): `schema.sql:54-58`; undo table `protected.rs:18-22`

| column | type | meaning | class | protection |
|---|---|---|---|---|
| customer_id | TEXT FK | person | operational | |
| field | TEXT | `ssn` or `medicare_id` | operational | |
| sealed | BLOB | encrypted value | regulated-id | sealed to the field key (`Sealer::seal`, `protected.rs:136`). Opening it needs a fresh passphrase or Touch ID (`release`, `protected.rs:211-232`). |
| last4 | TEXT | last 4 characters, empty when the value is under 8 characters (`protected.rs:130-135`) | regulated-id | plaintext inside the vault; shown in `customer_get` (`customers.rs:573`) |
| match_tag | BLOB | keyed tag for duplicate detection (`protected.rs:127`, `matches` at `:175-189`) | regulated-id | |

- `protected_undo` (`batch`, `customer_id`, `field`, `before_sealed`, `before_last4`, `before_tag`, `after_sealed`): regulated-id, device-only.
- The change log records only the field name; its before and after images hold the customer row without the value (`protected.rs:158-165`).
- Validation: SSN rules at `protected.rs:85-92`; MBI pattern at `:94-104`.
- The CSV export of these values needs the released key (`reports/export.rs:606` test).

### plan (the agent's catalog): `schema.sql:60-66`

| column | type | meaning | class |
|---|---|---|---|
| name | TEXT | plan name | operational / public-reference |
| plan_type_id | TEXT FK | type | operational |
| carrier | TEXT | carrier | operational |
| plan_year | INTEGER | year | operational |
| cms_contract / cms_plan / cms_segment | TEXT | CMS IDs (H1234-001-000) | public-reference |
| premium | INTEGER cents | monthly plan premium (public) | public-reference |
| coverage | TEXT | coverage summary | free-text (agent-authored, not customer data) ⚠ ≤2000 (`plans.rs:52`) |
| description | TEXT | description | free-text ⚠ ≤10,000 |
| document_url | TEXT | link to the plan document | operational; possibly free text ⚠ |
| default_commission / default_residual | INTEGER cents | expected agent pay | financial (agent) |
| retired_on | TEXT | retirement date | operational |
| retired_reason | TEXT | why retired | free-text ⚠ ≤500 |
| review | TEXT JSON | flags | operational |

### plan_type: `schema.sql:17-20`, rebuilt at `plan_types.rs:15-23`, columns added at `plan_types.rs:37-38`

`name` (operational), `description` (free-text ⚠), `active`, and `stand_in_commission` / `stand_in_residual` (INTEGER cents; financial for the agent; report estimates only, `plan_types.rs:34-36`). Seeded with `pt-advantage`, `pt-supplement`, `pt-drug` and `pt-ltc` (`schema.sql:168-170`).

### activity_type: `schema.sql:21-24`, rebuilt at `plan_types.rs:24-32`

`name`, `description` ⚠, `icon`, `color`, `active`. Class: operational. Seeded at `schema.sql:171-173`.

### policy: `schema.sql:77-85`; allowance columns from `allowance.rs:16-17`

| column | type | meaning | class |
|---|---|---|---|
| customer_id | TEXT FK | person | operational |
| plan_id | TEXT FK | catalog plan | operational |
| plan_name / plan_type / carrier / cms_id / plan_year | TEXT/INT | copied from the plan at sale (`plans.rs:479-488`) | operational. Per person, the plan identity can reveal D-SNP or C-SNP, which is sensitive by linkage. |
| snapshot_is_current | INTEGER | always 0 (`plans.rs:486`) | operational |
| sale_date / effective_date / end_date | TEXT | dates | operational |
| status | TEXT | pending / active / cancelled / ended | operational. Partly **derived**: `end_passed` ends policies automatically (`policies.rs:490-546`). |
| ever_active | INTEGER | was ever active | operational, **derived** (`policies.rs:123`, `:411-448`) |
| policy_number | TEXT | carrier policy number | regulated-id (account/beneficiary number); it is searchable (`commands.rs:62`) |
| commission | INTEGER cents | expected commission | financial (agent) |
| notes | TEXT | notes | free-text ⚠ ≤20,000 |
| unmatched_reason | TEXT | why a plan was sold outside its CMS service area | free-text ⚠ ≤500 |
| review | TEXT JSON | flags | operational |
| allowance | TEXT | Healthy Options Allowance: qualified / not_qualified | **sensitive-health**. Stripped from images, lists, search and reminders (`mod.rs:514-517`, `allowance.rs:1-2`); shown only on the single-policy page (`allowance.rs:77-78`). |
| allowance_on | TEXT | date of the scan that gave it | sensitive-health (same handling) |

- Computed per row (not stored): `state`, `in_force`, `residual` (`policies.rs:605-608`) and `standing` (`timeline.rs:22-41`). These are derived operational values.
- `allowance_undo` (`allowance.rs:18-21`): sensitive-health, device-only.

### policy_residual: `schema.sql:89-92`

`policy_id`, `from_month` (YYYY-MM; `0000-00` is the original amount), and `amount` (INTEGER cents, monthly residual). Class: financial (agent).

### policy_history: `schema.sql:94-97`

`policy_id`, `old_status`, `new_status`, `effective_on`, `reason` ⚠ (free-text correction reason), and `recorded_at`. Class: operational, except `reason`.

### event: `schema.sql:99-106`

| column | meaning | class |
|---|---|---|
| name | event name | operational (agent's business; agent-authored) ⚠ |
| kind | seminar / workshop / exhibition / meeting / other | operational |
| description | | free-text ⚠ ≤20,000 (`events/mod.rs:75`) |
| status | planned / in_progress / completed / cancelled | operational |
| date, start_time, end_time | | operational |
| location | venue, free text | operational; free-text ⚠ ≤500 |
| capacity, registration | | operational |
| cost_marketing / cost_booth / cost_giveaway / cost_other | INTEGER cents | financial (agent) |
| notes | | free-text ⚠ |
| review | | operational |

### event_attendee: `schema.sql:107-112`

| column | meaning | class |
|---|---|---|
| event_id, customer_id | links (customer link is nullable) | operational |
| name, email, phone | attendee contact details, possibly a non-customer | public-identifier (email: keep local) |
| role | attendee / prospect / lead / client / referral / other | operational |
| registered, registered_on, attended | | operational |
| notes | | free-text ⚠ ≤20,000 |
| source | how they came, short text (`events/attendees.rs:49`) | free-text ⚠ ≤200 |

### event_policy: `schema.sql:114-118`

`event_id`, `policy_id`, `kind` (direct / follow_up / referral), `is_primary`, `source` ⚠ (≤200, e.g. "Friend"), and `notes` ⚠. Class: operational, except the free text.

### event_outcome: `schema.sql:121-125`

`attended`, `prospects`, `leads`, `clients` (INTEGER counts; operational and safe as aggregates), `override_reason` ⚠ (≤2000), `rating` (1-5), `notes` ⚠, `follow_up`, and `follow_up_notes` ⚠ (`events/results.rs:299-301`).

### activity: `schema.sql:127-131`

`type_id`, `date`, `time` (operational); `notes TEXT NN DEFAULT ''` (**free-text ⚠, the most likely field to carry health details from call notes**, ≤20,000, `activities.rs:25`); and `customer_id`, `event_id`, `policy_id` (links).

### task: `schema.sql:134-142`

| column | meaning | class |
|---|---|---|
| title | | free-text ⚠ ≤200 (often holds the customer's name and context) |
| notes | | free-text ⚠ ≤20,000 |
| due_date, due_time | | operational |
| priority | low / medium / high | operational |
| purpose | service / outreach / follow_up / other | operational |
| state | open / completed / cancelled | operational |
| completed_at, is_follow_up | | operational |
| customer_id, event_id, policy_id | | operational links |
| source_kind | `activity`, `plan` or `event` (`activities.rs:97`, `plans.rs:412`, `events/results.rs:359`) | operational |
| source_ref | ID of that source | operational |

### folder: `schema.sql:148-151`

`name` (free-text ⚠ ≤100; could be a customer's name) and `parent_id`.

### document: `schema.sql:152-155`

`name` (free-text ⚠ ≤200; file names like "Rx list.txt", `documents.rs:1265`), `category` (free-text ⚠ ≤60, case-folded; values like "Medical" are health-suggestive), `description` (free-text ⚠ ≤5000), `folder_id`, and `current_version_id`.

### document_version: `schema.sql:156-159`

`document_id`, `file` (storage file name), `wrapped_key` (BLOB, the per-file key wrapped by the vault key; a secret that never leaves), `size`, `sha256` (a content fingerprint; operational, but keep it local), `mime`, and `added_at`. **File contents** (`vault::store`, `documents.rs:1`) are sensitive-health and regulated-id: SOAs, applications, ID cards.

### document_link: `schema.sql:161-164`

`document_id`, `kind` (customer / plan / policy / event / task / activity), and `record_id`. Class: operational.

### CMS public data (device-only, rebuilt by download or import)

All public-reference.
- `cms_dataset` (`schema.sql:67`, plus `origin`, `files` and `pbp` at `cms/files.rs:698-700`): `plan_year`, `source`, `release`, `imported_at`.
- `cms_plan` (`schema.sql:68-71`): year, contract, plan, segment, `name`, `carrier`, `kind`, `premium` (cents).
- `cms_area` (`schema.sql:72-75`): plan × `county_fips` service area.
- `cms_plan_detail` (`cms/files.rs:687-691`): `plan_type`, `snp_type`, `parent`, `drugs`, `pbp`.
- `cms_figure` (`cms/files.rs:692-697`): `figure`, `kind` (amount / percent / stars and others, `cms/figures.rs:18-30`), `low`, `high`, `per`, `days`, `note`, `source_file`, `source_columns`.
- Linkage warning: `snp_type` joined to a customer's policy reveals dual eligibility or a chronic condition.

### Device-local stores

- **change** (`schema.sql:3-11`): `batch`, `at`, `label`, `tbl`, `row_id`, `action`, `fields` (JSON list of names), and **`before`/`after` (full JSON row images, so every class)**. Never send `before`/`after`. They are cleared on unlock (`mod.rs:363-377`). `record_history` exposes only `at, label, action, fields, undone` (`commands.rs:20`).
- **draft** (`schema.sql:15`): `key`, `body` (unfinished form JSON, which can contain any class ⚠), and `at`. Keys include `pins:v1`, `recent:v1` (lists of `{kind, id, name, at}`, `visits.rs:1`, `:18`) and `views:*`. Never send.
- **setting** (`vault/db.rs:26-29`): `name`, `value`. Keys: `show_nura`, `celebrations`, `motion`, `cards`, `theme`, `idle_minutes`, `lock_grace`, `passphrase_confirmed` (`settings.rs:19-111`), `cms_download`, `reminders`. Operational. The AI feature will need new keys here (OpenRouter key reference, model, opt-in); the key itself belongs in the Keychain, not this table.
- **scan_*** (`scan/mod.rs:46-91`): OCR of carrier printouts. `scan_page.words`, `lines`, `columns`, `manual`; `scan_record.cells`, `edits`, `person`, `policy`; `scan_group.headings`, `secret` (flags columns that look like SSN/MBI, `scan/fields.rs:186-202`). Contains every class, regulated IDs included. Never send. Device-only.
- **sync_*** (`sync/mod.rs:76-140`, `outbox.rs:22`, `unknown.rs:28`, `restore.rs:41-52`, `blobs.rs:51`, `keyring.rs:35-40`): sync state. `sync_parked.record` and `sync_unknown.kept` hold whole records as CBOR, so every class. `sync_keyring.doc` is key material. Never send.

### Static reference data (not in the DB)

The county list and ZIP→county candidates come from 2010 census ZCTAs (`counties.rs:121-135`; `find` at `:30`, `candidates` at `:135`). Public-reference.

## 3. Existing commands that could back MCP tools

All are `#[tauri::command]` functions that run read-only through `read(&shared, …)` unless marked as writes. Each one returns raw rows, so an AI tool must wrap it with an egress projection rather than expose it directly.

| Command | Location | Returns | Egress fit |
|---|---|---|---|
| `search(text)` | `commands.rs:66-84`, SQL `:36-64` | hits across customer (name/email/phone), plan, event, task title, document name, policy (plan_name/policy_number) | Risky: it matches on `policy_number` and returns emails and phones. Needs a projected variant. |
| `today_get` | `today.rs:107-110`, logic `:58-105` | overdue and today's tasks, follow-ups within 7 days, events within 14 days, review counts (`REVIEWS` at `:38-56`) | Good base for a "what needs attention" tool. Counts are aggregates. Task titles and customer names come along, so strip free text. |
| `report_run(request)` | `reports/mod.rs:393-396`, `run` at `:369`; reports Overview / Trends / Mix / Funnel / Retention / Events (`:26-33`); group by plan type, carrier or plan (`:37-41`) | `Figure` with value, unit, formula, `ids`, `left_out`, `change` (`:126-157`) | **Best aggregate source.** Figures already carry formulas and periods. Drop `ids`, `amounts`, `base`, `estimated` before egress. |
| `policy_totals(ids)` | `money.rs:384-387`; totals, `in_force`, `run_rate`, `commission`, `residual`, `pipeline` at `money.rs:179-262` | totals in cents with what was left out | Aggregate financial (agent). |
| `customer_list` | `customers.rs:675-678`, SQL `LIST` at `:581-591` | name, member_id, email, phone, zip, county, birth_date, status, consent, in_force, interests, next follow-up | **Never expose directly.** Source for local aggregation (age bands, counties, status mix). |
| `policy_list(customer?)` | `policies.rs:685-688`, `list` at `:611-643` | policies joined with customer name, zip, county and birth date, commission | Same: aggregate locally. |
| `customer_get` / `customer_related` / `customer_timeline` | `customers.rs:681`; `timeline.rs:286`, `:291`; `related` at `timeline.rs:43-96`; timeline at `:144` | full record, `protected` last4, notes; activity notes in the timeline | Never send. A "brief me on X" tool would need a whitelist projection (name, status, plan type, dates). |
| `task_list` / `activity_list` | `tasks.rs:406` (`list` at `:202`); `activities.rs:207` (`list` at `:162`, LIKE over notes at `:163-165`) | rows with free text | Counts by purpose, state or type only. |
| `event_list` / `event_day` / `event_get` | `events/mod.rs:306`, `:311`, `:325`; `LIST` at `:169` | events, registrations, costs | Event-level operational data is mostly safe. Attendees are not. |
| `plan_list` / `plan_get` | `plans.rs:491`, `:496` | the agent's catalog | Safe apart from free-text fields. |
| `plan_matches(customer?, year)` | `matching.rs:159-173` | CMS availability of catalog plans in the customer's county | Swap the customer for `county_fips` and it becomes public. |
| `cms_find(year, customer?, text)` | `cms.rs:517-525`, `find` at `:346` | CMS plans | public-reference |
| `cms_compare(year, id)` | `cms.rs:528` | plan figures | public-reference |
| `compare_list(year, customer?, county?, filters)` / `compare_grid(year, ids)` / `compare_sale_plans` | `cms/compare.rs:877-891`, `:862`; `list` at `:427`, `grid` at `:626`, `offered` at `:794` | CMS plans in a county, figure grid | **Main CMS plan tool**: takes a county directly, needs no customer. |
| `cms_datasets` | `matching.rs:177` | loaded years | public-reference |
| `zip_counties` / `county_list` | `counties.rs:146`, `:151` | ZIP→county candidates, counties | public-reference |
| `customer_duplicates` | `merge.rs:407` | duplicate pairs | local only |
| `consent_history`, `mailing_review` | `consent.rs:479`, `:493` | consent rows, mailing candidates | Compliance gate: the AI must respect `do_not_contact`, `permission` and channels before suggesting outreach. |
| `record_history` | `commands.rs:15-26` | change metadata (fields only) | operational |
| `export_list` | `reports/export.rs:496` | writes CSV (formula-escaped by `consent::cell`, `consent.rs:197-201`) | Not a tool. It is the one plaintext disk egress today and needs a fresh check for protected fields. |

Write commands (`*_save`, `task_group_add`, `policy_status` and others) are out of scope for read tools. If the AI gets to propose writes, they should go through `Batch` (`mod.rs:76-190`) so they show up in undo and history with an "AI" label.

## 4. Linkage and derived-value notes

- **Linkage.** Operational fields become sensitive when joined to a person:
  - plan name or `cms_plan_detail.snp_type` with a customer reveals Medicaid/dual (D-SNP) or a chronic condition (C-SNP)
  - an LTC interest is health-suggestive
  - ZIP + birth date (+ gender, which is not stored) re-identifies people. Sweeney's 87% result is widely cited; I did not check the citation here.

  Recommendation: aggregates should apply a minimum cell size and never combine zip, birth date and plan in one output row.
- **Derived values available for aggregates:**
  - customer `status`, `was_client`, `had_in_force`, and `in_force` (`customers.rs:338-365`, `:581-591`)
  - policy `state`, `standing` and `in_force` (`timeline.rs:22-41`, `money.rs:179`)
  - `run_rate` and `pipeline` (`money.rs:191`, `:256`)
  - `next_follow_up` (`customers.rs:576-579`)
  - the funnel from `status_history` (`reports/funnel.rs`)
  - Age, T65 and AEP/OEP eligibility windows do not exist yet; they need to be added as local derivations.
- **Free text that can carry injection (⚠).** None of it may reach the model. If a feature ever needs it (for example "summarize my notes"), it has to be a local-only path. Fields:
  - customer: `notes`, `current_coverage`, `address`, `permission_source`
  - `consent_history.source`, `status_history.reason`, `policy_history.reason`
  - policy: `notes`, `unmatched_reason`
  - plan: `coverage`, `description`, `retired_reason`, `document_url`; `plan_type.description`, `activity_type.description`
  - event: `name`, `description`, `location`, `notes`
  - event_attendee: `notes`, `source`; event_policy: `source`, `notes`
  - event_outcome: `override_reason`, `notes`, `follow_up_notes`
  - `activity.notes`; task: `title`, `notes`
  - `folder.name`; document: `name`, `category`, `description`
  - `draft.body`; all scan text columns
- **Tool outputs as an injection vector.** CMS figure `note` and plan names come from public files and could in principle carry text that steers the model. Treat them as data, delimited, and never as instructions.