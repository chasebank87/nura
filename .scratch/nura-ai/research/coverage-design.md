# Nura tool catalogue, revised for full coverage

This revision folds the six gap sweeps into the spec's §4 and §7. Every record in the app can now be reached: the model points at it with a handle, local tokens and `show()` display its values, and the model reasons over buckets and released cells. File:line references come from the sweeps and the spec. No files were edited.

## 1. Token and handle rules

### 1.1 Handle prefixes

Each handle is six random base32 characters after its prefix and is stored in `ai_handle` (§4.5). Its kind is checked whenever the handle is resolved.

| Prefix | Record kind (`find` kind) | Source table / function | Minted by |
|---|---|---|---|
| `p_` | person (customer) | `customer`; `customers::get` (customers.rs:547), LIST (:581) | user (chip, "Ask Nura", redactor swap); `rows()` on a person set and `find(kind: recent)`, both only when `rows_person` is on (§7) |
| `pol_` | policy | `policy`; `policies::get` (policies.rs:645), `policies::list` (:611) | `rows()`, redactor swap of a policy number, "Ask Nura" on a policy page |
| `pl_` | catalog plan (every plan, not only unmatched ones) | `plans::list/get` (plans.rs:186, :210) | `rows()`, `describe`, aggregates |
| `pt_` | plan type (built-in or custom) | `plan_types::list` (plan_types.rs:46) | `rows()`, `Dim::PlanType` |
| `ca_` | carrier label with no CMS match | `policy.carrier` strings (figures.rs:195-202) | `Dim::CarrierLabel` only |
| `e_` | event | `events::get` (events/mod.rs:237), LIST (:169) | `rows()`, aggregates, @ picker, redactor swap of an event name |
| `ea_` | event attendee (may not be a customer) | `attendees::list` (attendees.rs:32-40) | set member only (display) |
| `vn_` | venue (distinct normalized `event.location`) | `event.location` (events/mod.rs:75) | event rows, `Dim::Venue` |
| `t_` | task | `task`; `tasks::get` (tasks.rs:213) | `rows()`, "Ask Nura", @ picker |
| `tg_` | task group (`source_kind`, `source_ref`, `purpose`) | tasks.rs:308-322, :384-403 | `rows()` on `kind: task_group` |
| `a_` | activity | `activities::get` (activities.rs:123) | `rows()` |
| `at_` | activity type | `activity_types::list` (activity_types.rs:71-79) | `rows()`, `Dim::ActivityType` |
| `d_` | document | `documents::list/get` (documents.rs:260, :318) | `rows()`, sections, @ picker |
| `dv_` | document version | `documents::get` versions (documents.rs:318-329) | `show` section only |
| `fo_` | folder | `tree()` (documents.rs:401-414) | `rows()`, @ picker |
| `soa_` | Scope of Appointment row | `appointment_proof` (customers.rs:564-570) | `show`/`describe` section of `p_` |
| `sh_` | status-history row | `status_history` (customers.rs:558-563) | timeline rows, sections |
| `cx_` | consent-history row | `consent_history` (consent.rs:478-490) | timeline rows, sections |
| `ph_` | policy-history row | `policy_history` (policies.rs:667-672) | timeline rows, sections |
| `dp_` | likely-duplicate pair | `customer_duplicates` (merge.rs:407) | set member only |
| `sr_`, `sp_` | scan record, scan page | scan/records.rs:865, scan/commands.rs:79 | set member only (display) |
| `bk_` | backup log entry | schedule.rs:65-107 | `rows()` |
| `sn_`, `rv_` | snapshot, replaced vault copy | backup/commands.rs:200-243 | `rows()` |
| `dev_` | sync device | `keyring::list` (keyring.rs:309) | `app_status(devices)` |
| `tb_` | Trash batch | `trash::list` (trash.rs:574) | `rows()` |
| `cb_` | change batch | `change` (schema.sql:3-13) | `rows()` |
| `si_` | sync notice or parked row | sync/commands.rs:24-52 | `rows()` |
| `cr_` | pending CMS release review | download.rs:348-358 | `data_freshness` |
| `eg_` | `ai_egress` row | §4.9 | `rows()` |
| `sv_` | saved list view | `draft` keys `views:*` (classes.rs:275-280) | `rows()` |
| `xp_` | export log row (only if `export_log` is added, §4) | new | `rows()` |
| `s_` | frozen set; `ai_handle` stores its member kind | all `find` calls and set-returning aggregates | tools |
| `ch_`, `f_`, `src_` | chart, figure, source | unchanged from §4.5 | tools |

Every per-kind set handle the sweeps proposed (`ps_`, `st_`, `sa_`, `sx_`, `sd_`, `bks_`, `tbs_`, `cs_`, `egs_`) becomes one `s_` with a kind tag. A set's model-visible shape stays the same, as §4.3 requires.

### 1.2 Token grammar

```
⟦h⟧                 label of a record (name, plan name, title, file name, venue text, …)
⟦h.field⟧           any renderable field of h
⟦h.rel.field⟧       one hop through a fixed relation: pol_.customer, t_.customer|event|policy,
                    a_.customer|event|policy, ea_.event|customer, soa_.document, d_.folder
⟦s_x.count⟧         exact local count of a frozen set (also used when the model's cell was withheld)
⟦f_n⟧               figure from a tool result, frozen; ⟦f_n.live⟧ = the same formula, period-to-date, computed live
⟦app.topic.field⟧   fixed singleton namespace: app.backup.last_verified|folder, app.sync.last_sync|pending,
                    app.storage.records|documents|free, app.passphrase.due_on, app.cms.states, app.scan.<total>
```

The renderer lives outside `src/ai/` and never feeds its output back into a request (§4.7 rule 2). An unknown field gives the inline "Nura can't show that" placeholder.

### 1.3 Renderable fields

The rule: every column and derived value that the record's own page shows can be rendered, with these exceptions:

- **Protected.** Only `p_.ssn_masked` and `p_.medicare_id_masked` exist. They render "•••-••-1234" from `customer_get().protected[].last4` (customers.rs:572), or "Not on file", plus an "Open profile to reveal" link to `/customers/{id}`. The renderer never calls `protected::open` or `release` (protected.rs:201, :221). A test asserts this.
- **Never renderable through Nura:** `policy.allowance` and `allowance_on`, which appear only on `/policies/[id]` (allowance.rs:78); file contents; `change.before`/`after`; `sync_parked.record`; `sync_unknown.kept`; `scan_*` cells, headings and OCR text (`show` opens the existing masked screens instead); `document.sha256`, `file` and `wrapped_key`.

| Kind | Display fields (Local, token or `show` column) |
|---|---|
| `p_` | name, first_name, last_name, phone, email, address, zip, county, state, birth_date, age, next_birthday, age_on_birthday, turns_65_on, member_id, join_date, current_coverage, notes, interests, status, status_since, status_pinned, permission, permission_date, permission_source, channels, do_not_contact, next_follow_up, last_contact_date, review_flags, ssn_masked, medicare_id_masked |
| `pol_` | plan_name, carrier, plan_type, cms_id, plan_year, policy_number, sale_date, effective_date, end_date, status, commission, residual_now, notes, unmatched_reason, customer.*; sections: history, residual_schedule, documents, tasks, activities |
| `pl_` | name, carrier, type, year, cms_id, premium, coverage, description, document_url, retired_on, retired_reason, default_commission, default_residual |
| `pt_` / `at_` | name, description, stand_in_commission / stand_in_residual (`pt_`), icon and colour (`at_`) |
| `e_` | name, date, start_time, end_time, location, description, notes, outcome_notes, override_reason, follow_up_notes, follow_up_due, registered, attended, seats_left, capacity, cost_marketing, cost_booth, cost_giveaway, cost_other, total_cost, reminder_at |
| `ea_` | name, phone, email, role, registered, registered_on, attended, source, notes, event, customer_status, possible_match |
| `t_` | title, notes, due, due_time, customer, event, policy, completed_at, reminder_at, source |
| `a_` | date, time, type, customer, event, policy, notes |
| `d_` / `dv_` / `fo_` | name, description, category, folder_path, size, added_at, links / version size and added_at / folder name and path |
| `soa_`, `sh_`, `cx_`, `ph_` | date, plan types, document / from, to, reason, at / permission, dnc, source, at / status, effective_on, reason, recorded_at |
| `tg_`, `vn_`, `sv_`, `ca_` | title / location text / view name / carrier text |
| `bk_`, `sn_`, `rv_`, `dev_`, `tb_`, `cb_`, `si_`, `eg_` | exact times, sizes, file name, availability / device name / Trash title, purge_on / label, record, fields / record, other / request bytes |

### 1.4 Rendering on another device

- Tokens are stored in the model's canonical reply. `ai_handle` syncs with record ids, so another device resolves a token against its own vault when it renders. Record values are always live. `f_` figures and `s_` membership are frozen (`ai_chart`, `ai_handle`), so they match exactly across devices.
- A record that is missing or in Trash on the reading device renders "Not on this device" or "In Trash".
- Device-only kinds (`bk_`, `sn_`, `rv_`, `eg_`, `sr_`, `sp_`, `xp_`, `app.*`, `app.scan.*`) render "Shown on the device that asked". `⟦f_n.live⟧` is recomputed on the reading device.
- The iPhone renderer uses the same exceptions (allowance never, protected masked).

## 2. Generic record tools

### 2.1 Signatures

| Tool | Input | Output | Phase | MCP |
|---|---|---|---|---|
| `find` | `{kind, where: Filter[≤4], of?: handle \| s_, sort?: SortKey}` | `{set: s_, count: Cell \| "withheld"}` | 1 | no |
| `describe` | `{handle}` | Coarse fields for that kind (§2.3), plus released Cells and child sets | 1 | no |
| `rows` | `{set: s_, fields: CoarseField[≤8], limit ≤ 50}` | `{rows: [{h, …fields}], sampled: bool}` or `status: suppressed` | 1 (off for person-bearing kinds until Q2) | no |
| `show` | `{target: handle \| s_ \| ch_ \| plan_ids \| page, columns?: Column[], sort?: {column, dir}, group?: Column, section?: Section, limit?}` | `{status: shown}` | 1 | no |

`describe` replaces `person_brief` and the proposed `task_brief`, `event_detail`, `plan_brief` and `plan_retirement_impact`. `find` replaces `find_people` and every proposed `find_*`.

### 2.2 Rules for `find`, `rows` and `show`

- **Filters.** They come from the closed per-kind list below. Values are enums, Periods, `Window` (app-state kinds only), handles or the user's typed ZIP. `of:` and handle filters don't count toward the limit.
- **Limits for person-bearing kinds.** These are person, attendee, duplicate, scan_record, and any policy, task, activity or document set linked to customers. Up to 2 filters gives a released count (k=11, complement rule against each one-filter parent, ledger). With 3 or 4 filters, or with a ZIP5 filter, the model gets `count: "withheld"` and writes `⟦s_x.count⟧`.
- **Agent-own kinds.** For plan, plan_type, activity_type, event, folder, unlinked documents and tasks, and app-state kinds, counts are exact and there's no k.
- **Snapshots.** Relative person filters (`t65_in`, `birthday_within`, `follow_up`, `last_contact`, `ending_within_days`) use the Monday snapshot from §4.3. Task, activity, event and app-state kinds use a start-of-day snapshot. That is an owner decision: these kinds carry no demographic attribute.
- **`rows()` release.** Rows are released only when the set count is at least 11, or when the set is scoped `of:` a user-introduced handle. Otherwise the result is `status: suppressed` with the same shape. When the count is above `limit`, the result is a random sample (`sampled: true`) unless the sort key is Coarse.
- **Person links in rows.** Rows of non-person kinds carry `person: linked | none`, never a `p_`, unless the set is scoped `of:` a user-introduced `p_` or `pol_`.
- **`show`.** It renders locally and only returns `{status: shown}`. Columns are the kind's display fields from §1.3. `group` is local only. `show(pol_)` with no columns opens `/policies/[id]`, the only place the allowance appears. `show(d_)` opens the local preview.
- **`show` sections:** details, history, status_history, consent_history, soa, timeline, policies, tasks, activities, documents, events, attendees, versions, residual_schedule, follow_up, duplicates, plan_options (the CMS compare list for the person's county), pages.
- **`show` pages:** `settings:{security|sync|backup|reminders|appearance|plan_data|nura}`, `scan`, `reports/records`, `merge`.

### 2.3 Filters, Coarse fields and sort keys by kind

Coarse fields can appear in `describe` and `rows`. Everything in §1.3 is display-only.

**person.** Coarse fields come from LIST (customers.rs:581), `consent::decide` (consent.rs:93), `timeline::related` (timeline.rs:43), NEXT_FOLLOW_UP (customers.rs:578) and a Rust port of birthdays.ts:14,28,40.

- *Filters.*
  - Status: `status`, `status_entered{status, in: Period}`, `status_pinned`, `status_set: automatic|by_hand|pinned`.
  - Policies: `plan_category` (has), `lacks_category`, `carrier`, `carrier_label: ca_`, `cms_plan`, `on_plan: pl_|CmsPlan` (open standings, mirrors `plans::affected` plans.rs:356), `plan_type: pt_`, `snp_type` (count only, rejects `rows`), `standing`, `in_force`, `ever_client`, `plan_star_band`, `plan_premium_band`, `ending_within_days: 30|60|90`, `renewal_affected_year`.
  - Interests and geography: `interest: Cat|pt_`, `county` (incl. `unknown`), `state`, `zip3`, `zip` (user-typed 5 digits, count withheld).
  - Dates: `age_band`, `t65_in: Period|within_months 1..12`, `birthday_within: 7|14|30`, `joined_in: Period`.
  - Contact and work: `last_contact: within_30|30_180|over_180|never`, `contacted_in{type?: at_, in: Period}`, `not_contacted_in: Period`, `follow_up: overdue|within_7|within_30|later|none`, `open_task: none|any|overdue`.
  - Consent and SOA: `contact_verdict{channel, verdict: allowed|warn|blocked}` (replaces `channel_allowed`), `do_not_contact`, `ptc: granted|denied|unknown|unverified|refused_unverified`, `ptc_changed_in: Period`, `soa: none|date_unknown|covers:Cat|signed_in:Period`, `soa_document: attached|missing`.
  - Review and IDs: `needs_review: any|ReviewField`, `possible_duplicate: MatchKind?`, `has_id: member_id|ssn|medicare_id` (presence only).
  - Events and app: `attended_event: e_`, `attended_any_in: Period`, `pinned` (app pin).
- *Coarse fields.*
  - Status: status, status_set, status_since (under_30d|30_180d|180_365d|over_1y), customer_since (under_1y|1_3y|over_3y|unknown).
  - Policies: categories [Cat], carriers [CarrierId], in_force (yes|pending|no), ever_client.
  - Contact and work: last_contact, follow_up, open_tasks (none|1|2_5|over_5), events_attended (none|one|two_plus), last_event (bucket).
  - Consent: channels_allowed, contact_verdict per channel, do_not_contact, ptc, ptc_changed (bucket).
  - SOA, review and records: soa (on_file|date_unknown|none), soa_covers [Cat], soa_document, needs_review, review_fields, possible_duplicate, documents (bucket).
- *`describe(p_)` only.* ids_on_file [member_id|ssn|medicare_id], `policies: s_`, `timeline: s_`.
- *Never on a person row:* county, ZIP, age band, birth month, SNP, cms_id, interests, dates, money.
- *Sort keys:* last_contact, follow_up, status_since.

**policy.** Coarse fields come from `timeline::standing` (timeline.rs:22-41), `money::Policy::state` (money.rs:95) and `matching::match_plan` (matching.rs:67).

- *Filters.*
  - Plan: `category`, `carrier`, `carrier_label`, `plan_type: pt_`, `catalog_plan: pl_`, `cms_plan`, `plan_year`, `snp_type` (count only), `plan_star_band`, `premium_band`.
  - Standing and dates: `standing` (timeline standings, or `reports::Standing` mod.rs:45 with its date semantics, figures.rs:216-228), `sold_in`, `effective_in`, `ended_in: Period|Window(aep|oep, year)`, `ending_within_days`, `needs_date`, `status_changed{transition, automatic, in}`.
  - CMS match and linking: `cms_match: available|not_available|unknown`, `has_unmatched_reason`, `linked_to_plan`, `next_year_match`, `renewal_affected_year`.
  - Money and events: `amounts_unverified`, `estimated`, `from_event: e_`, `attribution: direct|follow_up|referral`, `primary_event`.
- *Coarse fields:* category, carrier (normalized), standing, plan_year, starts (started|within_30|later|undated), ends (none|within_30|31_90|later|passed), linked_to_plan, cms_matched, next_year_match plus a reason enum (matching.rs:77-125), amounts_unverified, estimated, from_event, attribution, documents (bucket).
- *Never on a policy row:* SNP, cms_id, money, exact dates, county.

**plan** (no customer data).

- *Filters:* `year`, `plan_type`, `category`, `carrier`, `retired: no|retiring|retired`, `needs_review`, `cms_match`, `in_next_year`, `has_duplicate`, `premium_differs_from_cms`, `has_policies`.
- *Coarse fields:* category, pt_, carrier (CarrierId or ca_), plan_year, cms_id and CMS name (Reference RefText) when matched, retired, retired_month, review [copied|amounts_unverified], has_duplicate, premium_differs_from_cms (cms.rs:409), next_year {exists_in_catalog, cms_reason} (copy_candidates plans.rs:273).
- *Released cells:* policies by standing (Cell, plans.rs:218-224), interested (Cell), default_commission and default_residual (Measure, R3).
- *`describe(pl_)` adds:* `interested: s_`; `documents: s_`; `duplicates: [pl_]`; `area_reason` enum; and `if_retired{customers, policies, without_task, do_not_contact: Cell, set: s_, without_task_set: s_, policies: s_}` as a projection copy of `plans::affected` (plans.rs:356-388).

**plan_type, activity_type.**

- *Plan type Coarse fields:* category, built_in, active, plans (count), uses (Cell), interested (Cell).
- *Activity type Coarse fields:* seeded (call|email|meeting|event|follow_up|consultation|custom), icon, color, active, used (Cell).

**event** (agent-own; people-derived values are Cells).

- *Filters:* `when: next_14_days|next_90_days|Period`, `kind`, `status`, `past_due`, `overlapping`, `needs_review`, `outcome_missing`, `follow_up_state`, `rating_min`, `registration`, `venue: vn_`.
- *Coarse fields:* kind, status, month, weekday, day_part, starts (today|1_7|8_14|later|past), registration, capacity (Measure), past_due, overlaps_with [e_] (events/mod.rs:151-200), needs_review, outcome_recorded, overridden, rating, follow_up_state (none|open|overdue|done|cancelled), venue vn_.
- *Released cells:* registered, attended, no_show, seats_left (complement against capacity), fill (suppressed when registered is under 11), linked counts (tasks_open, activities, documents).
- *Sort keys:* date, registered.

**attendee.** Count only; no `rows` or `describe`.

- *Filters:* `event: e_`, `events_in: Period`, `attendance: registered|attended|no_show|unknown`, `role`, `is_customer`, `possible_match` (`attendees::matches` attendees.rs:180-215).

**task.** Built on a projection; `tasks::due` (tasks.rs:167-184) is reused because it is pure.

- *Filters:* `state`, `purpose`, `priority`, `due: overdue|today|tomorrow|next_7_days|later|none`, `is_follow_up`, `timed`, `source: activity|plan|policy|event|batch|none`, `linked: customer|event|policy|none`, `group: tg_`, `activity_type: at_`, `created_in`, `completed_in`.
- *Coarse fields:* state, purpose, priority, due bucket, timed, is_follow_up, source, group tg_, linked, event e_, from_activity a_, completed (within_7|8_30|31_180|older), documents (bucket); pol_ only when the set is scoped.

**task_group.**

- *Filters:* `created_in`, `source`.
- *Coarse fields:* source, source_handle (pl_|pol_|e_), purpose, created_month, total/open/completed/cancelled (Cells), set s_.

**activity.** Activity notes are the highest-risk field and stay display-only.

- *Filters:* `type: at_`, `in: Period|last_7_days`, `has_follow_up`, `link_kind`.
- *Coarse fields:* type at_, age (within_7|8_30|31_180|older), timed, link_kind, follow_up t_, has_notes, documents (bucket).
- *Sort keys:* newest. This answers "last time" with `limit 1`.

**document.**

- *Filters:* `linked_to: handle`, `link_kind`, `folder: fo_` (+ subfolders), `category: DocCategory`, `type: pdf|image|text|other`, `added_in`, `unlinked`, `unfiled`, `multi_version`, `not_downloaded`.
- *Coarse fields:* type_group, size_band, versions_band (1|2_3|4+), added_month, folder fo_, link_kinds, downloaded, category.
- *Category values:* a closed map of the suggested list (api.ts:57) plus scanned_printout and other. Category is dropped from rows when the set is scoped to a person.

**folder.**

- *Filter:* `parent: fo_`.
- *Coarse fields:* parent, documents (count), subfolders (count).

**duplicate.** Count only.

- *Filters:* `match: email|phone|name_and_birth|member_id|protected_id`, `of: p_`.
- *How SSN and MBI matches are found:* a new `merge::pairs_for_ai()` outside `src/ai/` returns only (pair, kind), so the ban on `protected::` holds.

**scan_record, scan_page.** Count only.

- *Scan record filters:* `state`, `doubt: Doubt` (layout.rs:121-135), `clear`, `has_twins`.
- *Scan page filter:* `state: unread|waiting|unclear`.

**timeline.** Entries of one record, from `timeline::timeline` (timeline.rs:144-283).

- *Filters:* `of: p_|pol_|e_|t_`, `entry: [code]`.
- *Coarse fields:* h (a_|pol_|t_|d_|e_|sh_|cx_|soa_|ph_), code (policy_sold|policy_status|task_added|task_completed|registered|attended|status_changed|ptc_changed|soa_added|document_added|field_changed|contact), when (under_30d|30_180d|over_180d).

**change.** A projection over `change` without before/after (schema.sql:3-13; record_history commands.rs:16-26).

- *Filters:* `of: handle`, `when: Window|Period`, `action`, `change_kind`, `record_kind`, `source: me|nura|sync|import|scan`, `field: FieldCode`, `undone`, `undoable`.
- *Coarse fields:* action, change_kind, record_kind, fields [FieldCode], when (Age), undone, source.
- *Collapsing:* allowance and current_coverage become `other_field`; ssn and mbi become `protected_field`.

**App-state kinds.**

| Kind | Filters | Coarse fields |
|---|---|---|
| trash | `kind: TrashKind` (trash.rs:32-45), `deleted: Window`, `purges_within` | kind, main_count (bucket), days_left (bucket) |
| backup | `damaged`, `damaged_documents`, `kind`, `within: Age` | kind, at (Age), damaged, available, checked (Age), size_mb; counts inside as Cells |
| sync_issue | `kind: NoticeKind\|ParkedReason` (repair.rs:25-45), `record_kind` | kind, record_kind, at (Age) |
| egress | `when`, `status` | status, tools, bytes_kb, cost |
| snapshot, replaced | none | at, delete_after (Age), size_mb |
| saved_view | `list` | list |
| export | `when` | kind, list, columns (only if `export_log` exists) |
| recent | `which: pins\|recent` (visits.rs:18-26) | handle, kind, position |

Minting a `p_` from `recent` follows the rules in §7.

## 3. Aggregate tools

### 3.1 `book_overview`

- Keeps its current output.
- Adds `estimated: Cell` next to `left_out` on every money figure (money.rs:102-117).
- Adds change cells for commission and residual.
- Every `f_` has a `⟦f.live⟧` twin, so the model's answer can match the live Book card (Book.svelte:10-16).

### 3.2 `book_breakdown` and `book_trend`

**Input.** `{measure, by: Dim[1..2], filter?: [{dim, value}] ≤ 2, in?: s_, standing?: reports::Standing, period}`. `in: s_` aggregates over a frozen set; it covers questions like "who can I mail, and why are others left out".

**Measures.**

| Group | Measures |
|---|---|
| Customers | customers, customers_joined, status_entries, ptc_granted, ptc_withdrawn, dnc_set, interested, duplicate_pairs |
| Policies | policies (with `standing`), policies_in_force, new_sales (effective), sold (sale_date), started, ended, lapses, pending, pipeline, run_rate, commission, residual, status_changes |
| Tasks | tasks_created, tasks_completed, tasks_cancelled, tasks_open, tasks_on_time_rate, days_late (bins 0, 1-2, 3-7, 8-30, 30+) |
| Activities | activities, activities_with_follow_up_rate |
| Events | events_held, registered, attended, no_show, show_rate, event_cost, attendees_became_customers, unlinked_attendees |
| Documents | documents, document_bytes |

**Dims.** The existing set, plus:

| Area | New Dims |
|---|---|
| Customers | Interest(Cat\|pt_), Ptc, DoNotContact, ConsentWhy(channel) (Why consent.rs:58-112, incl. no_address for mail), ReviewField, InForce, MatchKind |
| Plans and policies | PlanType(pt_), CarrierLabel(ca_), CatalogPlan(pl_), CmsMatch, Linked, Transition(from, to, automatic), StarBand, PremiumBand |
| Event attribution | EventLinkKind(direct\|follow_up\|referral), EventAttribution(primary\|linked_not_primary\|none) |
| Tasks and activities | TaskState, TaskPriority, TaskSource, DueBucket, ActivityType(at_), LinkKind |
| Events | EventRating, Weekday, DayPart, Venue(vn_), CostType, AttendeeRole |
| Documents | DocCategory, DocType, Folder(fo_) |

**Periods.** `Last12Months` and `Window(aep|oep, year)` join the Period enum.

**Combination rules.**

- SnpType × AgeBand is rejected.
- Interest(LTC) × AgeBand or County is rejected.
- Sensitive DocCategory values (medical, identification, financial, claim) are rejected while `has_person` is set, and so are County, Zip3 and AgeBand.
- Weekday, DayPart, Venue, CostType and EventRating are valid only on event measures.
- Event cost, document bytes and agent-own counts have no k. Every other cell uses k on distinct people.

### 3.3 Other aggregate tools

- **`funnel`.** Adds the `direct` figure (funnel.rs:92). Medians need n ≥ 11.
- **`retention`.** Adds the undated left-out count, `median_days_pending_to_active` and `median_days_sale_to_effective` (from `policy_history`, never `reason`).
- **`turning_65`.** Unchanged. Dates go through `show(s_, [turns_65_on])`.
- **`renewal_exposure`.** Also returns a policy-kind `s_`.
- **`attention_summary`.** Returns counts plus an `s_` of the right kind:
  - overdue, due_today, done_today and follow_ups_7d (task sets; today.rs:58-85)
  - events_14d (event set)
  - review [{kind: customer|policy|plan|event, reason: no_effective_date|review, count, set}] (today.rs:38-56)
  - soa_needs_review, no_contact_180
  - It is built on a projection and never reuses `today::get` rows.
- **`event_performance`.** Adds registered, no_show, show_rate, prospects/leads/clients by AttendeeRole with `basis: list|override` (results.rs:240-241), policies by EventLinkKind, expected_commission and expected_residual, commission_per_dollar (results.rs:190-208), cost_per_person, rating, unlinked_attendees and attendees_became_customers. It takes `by?: EventKind|DayPart|Weekday|Venue`. Warnings: commission_missing, commission_undated and commission_estimated.
- **`figure_set` (new).** `{figure: f_, part: counted|base|undated|missing|unknown_start|estimated}` returns `{set: s_, count}`. It re-runs the figure's projection, mirroring /reports/records, without exposing ids or amounts (reports/mod.rs:126-155).

## 4. App-state tools

**New egress class `Operational`.** It covers app configuration and health about the vault, not about any customer. It allows closed enums, booleans, bounded config integers, rounded sizes, Age buckets (within_hour|today|1_7d|8_30d|over_30d|never|clock_ahead) and queue-size buckets (0|1-10|11-100|>100). Counts of customer records stay Measure Cells under k.

The §4.2 row "`change.*`, `sync_*`, `setting.*` Local, unreachable" is split. Raw rows stay unreachable. Projections may read named columns from the status functions listed below.

`app_status({topic})`, phase 1, not on MCP:

| Topic | Model-visible fields | Source | Display-only |
|---|---|---|---|
| backup | warning (None\|Never\|Old\|Failed\|DamagedDocuments), last_verified (Age), schedule, running, folder_available, failure{code: AppErrorCode, at, needed_mb}, damaged_documents and missing_documents (Cell) | schedule::status (schedule.rs:293-350), Failure (:83-87) | folder path, file names, exact times |
| snapshots / storage | snapshots: count, newest, oldest, next_expiry; storage: records_mb, documents_mb, replaced_mb, other_mb, free_gb, document_files (Cell), replaced{count, total_mb, next_delete} | backup/commands.rs:200-295 | exact bytes |
| sync | enabled, available, on, last_sync, problem (closed, worker.rs:118), restoring, rekeying, recovery_stale, pending, waiting, too_large, damaged, files_up, files_down (buckets), skew{present, ahead, at}, issues by kind × record_kind (Cell), restore{last, kept by kind: Cell}, unknown_count | sync/commands.rs:66-128, worker.rs:92-115, unknown.rs:28 | parked records, kept rows |
| devices | [{dev_, platform, this, added}] ≤ 10 | keyring.rs:309-340 | device names |
| security | idle_minutes, lock_grace_seconds, passphrase{due, confirmed}, biometrics{available, enabled, stale, kind}, recovery{on, stale} | settings.rs:80-111, vault/mod.rs:127-240, sync/commands.rs:470 | due date |
| reminders / appearance | permission state, tasks, events, daily, task_lead, event_lead, scheduled_7_days (bucket), capped; show_nura, celebrations, motion, cards, theme | reminders.rs:47-255, settings.rs:19-20 | daily_time, reminder times |
| setup | backup step state, customers (Cell), reminders, plan_data{selling_year_loaded, years} | setup.ts:23-66 | none |
| nura | requests and cost this month, budget, blocked_count, by status | ai_egress, ai_usage | request bytes |
| scan | started, running, pages, read, unread, waiting, unclear (plain); found, open, approved, skipped, people, policies_added, policies_updated (Cell) | scan/commands.rs:59-104, accept.rs:22-41 | headings, cells, images |

Settings have no write tools. `show(page: settings:*)` deep-links instead, so an injected instruction can't weaken the lock, sync or backup settings. `data_freshness` is covered in §5. Scan history after `finish()` (scan/mod.rs:498) and export history need new device-only tables (`scan_run`, `export_log`). Both are owner decisions; until then Nura says the data isn't kept.

## 5. CMS, news and action tools (changes only)

**CMS tools.**

- **`plans_in_area`.** Adds `figure_filters: [{figure: FigureKey, op: max|min|is, value}] ≤ 3`, `columns: FigureKey[≤6]` and `sort: FigureKey` (cms/figures.rs:452). It returns total, hidden_snp, types and carriers.
- **`plan_details`.** Every cell carries kind, low/high, per, days, a note enum (too_new|not_enough_data|no_pbp|not_in_pbp|differs_by_county…) and the source.
- **`plan_search` (new).** `{text ≤ 60, year, county_fips?}`, a CMS-only projection of `cms::find` (cms.rs:346) without the catalog join.
- **`plan_service_area` (new).** `{plan_id, year}` returns counties [{fips, name}] and a count, from `cms_area` (plans.rs:253-271). States that are all counties are summarized.
- **`premium_summary`** is renamed `market_summary` and takes `by: plan_type|carrier|snp_type`.
- **`geo_lookup`.** Takes `{state}` alone and returns `county_list` (counties.rs:151).
- **`data_freshness`.** Adds per year: origin, pbp, plans, counties, old, months, missing-figure counts. Adds download {on, checked, succeeded, failure: CmsFailure (download.rs:97-120), pending_reviews [{cr_, year, release, dismissed, affected_policies: Cell, affected_plans: Cell}]}. It never sends `states` or `more` (download.rs:417); those render through `⟦app.cms.states⟧`.
- **Person-scoped plan options** go through display only: `show(p_, section: plan_options)`.

**News.** No change.

**Actions.** All go through the §7.4 confirmation and return `{status}` plus count Cells.

- **`create_tasks`.** The preview returns `included: Cell` and `left_out_by_reason{do_not_contact, channel, unknown, unverified, denied, duplicate}: Cell` with an `s_` per reason (tasks.rs:337-373). The target can also be a task-group-derived `s_`.
- **New write actions:**
  - `log_activity({person: p_, type: at_, day, follow_up_due?})` opens Quick Log prefilled; the user types the notes.
  - `complete_tasks({set})` uses tasks.rs:110.
  - `reschedule_tasks({set, day})` uses tasks.rs:132.
- **New save-panel actions,** with no egress:
  - `export_list({ref: s_, list, columns: List::columns() minus Ssn/MedicareId/allowance})` (export.rs:496)
  - `export_mailing({ref})` (consent.rs:493-505)
  - `export_report_pdf({report, period, group?, standing?})` (pdf.rs:365)
  - `export_retirement_pdf({plan: pl_, fields})` (pdf.rs:384)
- **Phase 2.** `restore_from_trash(tb_)` (trash.rs:504) and `undo(cb_)` (records/mod.rs:266).
- **Never an action.** Merging customers (merge.rs:417 may need fresh auth), protected reveal, snapshot restore, settings writes.
- **`save_insight`.** `refs` accepts any `s_`, `ch_` or record handle.

**Redactor (§4.6) and VaultIndex.**

- Rule 2 swaps a policy number to a `pol_` chip (not `p_`), and swaps event, folder and document names to `e_`, `fo_` and `d_` chips.
- VaultIndex adds event names, folder names, document names, venue strings and device names.
- The @ picker lists every chip-able kind.

## 6. Coverage

Calls are abbreviated: `find(person, …)` means `find({kind: person, where: …})`.

**Customers**

| Question | Calls |
|---|---|
| Mary's phone, email, address, member ID, DOB, age, ZIP, county, join date, notes, coverage | `⟦p_x.field⟧` |
| Mary's SSN or MBI | **Not answerable.** Only `⟦p_x.ssn_masked⟧` and a link to the profile reveal (protected.rs:241 needs fresh auth) |
| Is an SSN, MBI or member ID on file; who is missing an MBI | `describe(p_).ids_on_file`; `find(person, has_id: medicare_id=false)` |
| Tell me about Mary | `describe(p_)` |
| Whole list with phone, county, follow-up, sorted | `find(person)` → `show(s_, columns, sort)` |
| Leads interested in Supplement or LTC; interested with no policy | `find(person, status: lead, interest)`; `book_breakdown(interested, by Interest, filter InForce)` |
| DNC on; PTC unknown or unverified | `find(person, do_not_contact)`, `find(person, ptc)` |
| Who can I text, who would be a warning | `find(person, contact_verdict)` |
| When and how Mary gave permission | `⟦p_x.permission_date⟧`, `⟦p_x.permission_source⟧` |
| Consent history | `show(p_, section: consent_history)` |
| PTC granted or withdrawn, DNC set last quarter | `book_trend(ptc_granted \| ptc_withdrawn \| dnc_set)` |
| No SOA, SOA without a date, SOA not covering MA, unsigned SOA document | `find(person, soa)`, `find(person, soa_document: missing)` |
| Open Mary's SOA | `show(p_, section: soa)` → `show(d_)` |
| Why Mary is inactive; when she became a client | `describe(p_).status_set`, `status_since`; `show(p_, section: status_history)`; `⟦sh_x.reason⟧` |
| Who became a client last month or went inactive in Q3 | `find(person, status_entered)`; `book_trend(status_entries)` |
| Lead-to-client conversion and time taken | `funnel` |
| Pinned status | `find(person, status_pinned)` |
| Needs review and what's flagged | `find(person, needs_review)`; `book_breakdown(by ReviewField)`; `show(review_flags)` |
| T65 next 3 months with dates | `turning_65` → `show(s_, [turns_65_on])` |
| Birthdays this week and age turning | `find(person, birthday_within: 7)` → `show(s_, [next_birthday, age_on_birthday])` |
| Age mix, 75+ | `book_breakdown(customers, by AgeBand)` |
| Customers added per month; joined before 2020 and never bought | `book_trend(customers_joined)`; `find(person, joined_in, ever_client: false)` |
| Follow-up due or overdue; not contacted in 6 months | `find(person, follow_up)`; `find(person, last_contact: over_180)` |
| County unknown; ZIP 45202 | `find(person, county: unknown)`; `find(person, zip)` (count withheld) |
| 3+ filter queries | `find(…)` with `count: withheld` → `⟦s_x.count⟧` |
| Quick read of each person in a set | `rows(s_, fields)` (person rows flag) |
| Duplicates and why; is Mary a duplicate | `book_breakdown(duplicate_pairs, by MatchKind)`; `find(duplicate)` → `show`; `describe(p_).possible_duplicate`. Merging stays manual |
| Mary's timeline | `find(timeline, of: p_)` → `rows`; `show(p_, section: timeline)` |
| Mary's policies in force and policy number | `find(policy, of: p_)` → `rows`; `⟦pol_x.policy_number⟧` |
| Events Mary attended | `describe(p_).events_attended`; `show(p_, section: events)` |
| Attendees who aren't customers, possible matches | `find(attendee, is_customer: false, possible_match)` → `show` |
| Walk-ins who became customers | `event_performance.attendees_became_customers` |
| Who is 513-555-0101 | redactor chip → `⟦p_x⟧` |
| Status counts and trend | `book_overview`, `book_trend` |

**Policies and plans**

| Question | Calls |
|---|---|
| Mary's policies with plan, status, dates, residual | `find(policy, of: p_)` → `show(s_, columns)` |
| Is Mary's PDP pending or active; when it starts and was bought | `rows.standing`, `rows.starts`; `⟦pol_x.effective_date⟧`, `⟦pol_x.sale_date⟧` |
| Commission and residual on a policy; residual schedule | `⟦pol_x.commission⟧`; `show(pol_, section: residual_schedule)` |
| Policy status history and cancel reason | `show(pol_, section: history)` |
| Allowance qualification | **Not answerable** in chat. `show(pol_)` opens the policy page |
| Active MA in force vs last year; commission YTD by carrier or plan type | `book_overview`; `book_breakdown(…, by Carrier \| PlanType)` |
| Residual last quarter, run rate | `book_breakdown(residual)`, `book_overview` |
| Pipeline; list pending policies | `book_breakdown(pending \| pipeline)`; `find(policy, standing: pending)` → `show` |
| Sold in October vs went effective; AEP sales | `book_breakdown(sold)` vs `new_sales`; `Window(aep)` |
| Lapses, cancelled vs ended, which ones | `retention`; `find(policy, ended_in, standing)` |
| Ending in 60 days | `find(policy, ending_within_days: 60)` |
| Auto-ended vs ended by hand | `book_breakdown(status_changes, by Transition)` |
| Days pending → active | `retention.median_days_pending_to_active` |
| Policy counts per catalog plan by status | `book_breakdown(policies, by CatalogPlan, Standing)`; `describe(pl_)` |
| 2027 plans, retired or retiring | `find(plan, year, retired)` → `rows`, `show` |
| Usual commission for a plan; stand-ins | `⟦pl_x.default_commission⟧`, `⟦pt_x.stand_in_commission⟧` |
| Retire plan X: who's affected, who lacks a task, PDF | `describe(pl_).if_retired` → `create_tasks`, `export_retirement_pdf` |
| Catalog plans missing from 2027 CMS | `find(plan, in_next_year: false)` → `rows.next_year` |
| Clients on plans going away | `renewal_exposure` → `show(s_)` |
| Sold outside the service area | `find(policy, cms_match: not_available)`; `⟦pol_x.unmatched_reason⟧` |
| Plan X's service area | `plan_service_area` |
| Catalog premium out of date | `rows.premium_differs_from_cms` |
| Unlinked policies; unverified amounts or missing date | `find(policy, linked_to_plan: false \| amounts_unverified \| needs_date)` |
| Policies from the October seminar and attribution | `find(policy, from_event: e_)`; `book_breakdown(by EventLinkKind)` |
| PDP-only clients; LTC interest without LTC | `find(person, plan_category: PDP, lacks_category: MA)`; `find(person, interest: LTC, lacks_category: LTC)` |
| By CMS match, SNP, plan year; in-force trend by carrier | `book_breakdown`, `book_trend` |
| Policy with its documents | `show(pol_, section: documents)` |
| Scheduled for Jan 1 | `find(policy, standing: scheduled, effective_in)` |
| Policy H1234567 | redactor → `pol_` chip |

**Work (tasks, activities, Today)**

| Question | Calls |
|---|---|
| Overdue now; due today; done today | `attention_summary` → `show(s_)` |
| Follow-ups next 7 days; tomorrow or this week | `find(task, due, is_follow_up)` |
| Open high-priority outreach | `find(task, state, purpose, priority)` |
| About this task | `describe(t_)`; `⟦t_x.title⟧` |
| Completed last month vs previous; on-time rate; days late | `book_trend(tasks_completed)`; `book_breakdown(tasks_on_time_rate \| days_late)` |
| Overdue by purpose and priority | `book_breakdown(tasks_open, by TaskPurpose, TaskPriority)` |
| Tasks from plan X, event Y or a batch, and how many are done | `find(task_group)` → `rows`; `find(task, group)` |
| Who a group task left out | `create_tasks` preview |
| Tasks with no customer; Mary's open tasks | `find(task, linked: none)`; `find(task, of: p_)` |
| No open task and no contact in 180 days | `find(person, open_task: none, last_contact: over_180)` |
| Who I called last month | `find(person, contacted_in{type, in})` |
| Last week's activities with notes; what we talked about last time | `find(activity, in)` → `show`; `find(activity, of: p_, sort: newest)` → `rows(limit 1)` → `⟦a_x.notes⟧` |
| Calls, emails and meetings per month; at events vs one-on-one | `book_trend(activities, by ActivityType)`; `by LinkKind` |
| Activity types, inactive, unused | `find(activity_type)` → `rows` |
| Follow-ups from calls; was the follow-up done | `find(task, source: activity, activity_type)`; `rows.follow_up` → `describe(t_)` |
| Log a call with a follow-up; complete or move tasks | `log_activity`, `complete_tasks`, `reschedule_tasks` |
| Upcoming events and how full | `find(event, when: next_14_days)` → `rows` |
| What needs review | `attention_summary.review` |
| Book card | `book_overview` + `⟦f.live⟧` |
| Setup checklist, reminders | `app_status(setup \| reminders)` |
| When I'll be reminded | `⟦t_x.reminder_at⟧` |
| Recent and pinned items | `find(recent)` → `rows` |
| Saved views | `find(saved_view)` → `show(sv_)` |
| Tasks tied to event Y or a policy; documents on a task | `find(task, of: e_ \| pol_)`; `find(document, linked_to: t_)` |
| Reschedule counts | **Not answerable.** The data is only in `change` before/after images |

**Events, documents and scans**

| Question | Calls |
|---|---|
| Where and when, description | `⟦e_x.date⟧`, `⟦e_x.location⟧`, `⟦e_x.description⟧` |
| Registered and seats left | `describe(e_)`, `⟦e_x.seats_left⟧` |
| Overlapping, past-due, needs review, no outcome, follow-up state | `find(event, …)` |
| Spend by cost type | `book_breakdown(event_cost, by CostType)` |
| Best event type per dollar | `event_performance(by EventKind)` |
| Show rate; roles; overrides; ratings | `event_performance`, `book_trend(show_rate)` |
| Event notes | `⟦e_x.notes⟧` |
| Who attended and their phones | `find(attendee, event)` → `show` |
| Event-goers not contacted since | `find(person, attended_any_in, not_contacted_in)` |
| Policies from the expo, primary | `describe(e_)`, `show(e_, section: policies)` |
| Sales from events | `book_breakdown(new_sales, by EventAttribution)` |
| Attendance trend; best weekday, time or venue | `book_trend(attended)`; `event_performance(by Weekday \| DayPart \| Venue)` |
| Linked tasks and documents | `describe(e_)`, `show(e_, section)` |
| Mary's documents; by category or folder; unlinked; not downloaded | `find(document, …)`; `book_breakdown(documents, by DocCategory \| Folder)` |
| Versions; space used | `show(d_, section: versions)`; `book_breakdown(document_bytes)` |
| Applications folder | `find(document, folder: fo_)` |
| Summarize a PDF | **Not answerable.** `show(d_)` opens it locally |
| Scanned printouts | `find(document, category: scanned_printout)` |
| Scan progress, problems, twins, unread pages | `app_status(scan)`; `find(scan_record \| scan_page)` |
| Last scan's adds | Needs the `scan_run` table; until then "not kept" |

**Reports and CMS**

| Question | Calls |
|---|---|
| Book this year and vs last year | `book_overview` |
| 12-month trend | `book_trend(…, Last12Months)` |
| Plan mix by the agent's labels and standing | `book_breakdown(policies, standing, by PlanType \| CarrierLabel \| CatalogPlan)` |
| Drill into a figure; left-out or estimated; top contributors | `figure_set` → `show(s_, sort: adds)` |
| Funnel, direct, median; retention | `funnel`, `retention` |
| Best event by commission per dollar | `event_performance` |
| PDF, CSV, mailing list | `export_report_pdf`, `export_list`, `export_mailing` |
| Catalog plans retired, review, unmatched; tell me about plan X | `find(plan, …)`, `describe(pl_)` |
| Is Mary's plan sold next year | `find(policy, of: p_)` → `rows.next_year_match` |
| Plans Mary can buy | `show(p_, section: plan_options)` |
| What I compared for Mary | `find(activity, of: p_)` → `⟦a_x.notes⟧` |
| Figure-filtered plan search; find "Gold Plus"; compare plans | `plans_in_area`, `plan_search`, `plan_details` |
| Service area; stars; clients on low-star or $0 plans | `plan_service_area`, `star_ratings`, `book_breakdown(by StarBand \| PremiumBand)` |
| Cheapest MAPD, by carrier; area changes; renewals | `market_summary`, `landscape_changes`, `renewal_exposure` |
| Plan years, download status, pending review | `data_freshness` |
| ZIP to county; counties in a state; client clustering | `geo_lookup`, `book_breakdown(by County)` (unknown includes ambiguous_zip) |

**System and app state**

| Question | Calls |
|---|---|
| Backups: state, failure, list, damaged | `app_status(backup)`; `find(backup)` → `rows`, `show` |
| Snapshots, replaced copies, disk use | `app_status(snapshots \| storage)` |
| Sync state, stuck records, clock, devices, recovery | `app_status(sync \| devices \| security)`; `find(sync_issue)` |
| Lock timing, Touch ID, passphrase due | `app_status(security)` |
| Appearance and notifications | `app_status(appearance \| reminders)` |
| Trash; deleted this week | `find(trash, kind, deleted: last_7_days)` → `show` |
| My edits today; Nura's changes; undone; undoable | `find(change, when \| source: nura \| undone \| undoable)` |
| Changes on Mary's record | `find(change, of: p_)` → `rows` |
| Mary's previous phone number | **Not answerable.** Images are cleared at unlock (records/mod.rs:363-377) |
| Sync merges | `find(sync_issue, kind)` |
| CMS release losses | `data_freshness.pending_reviews` |
| Mail eligibility and reasons | `book_breakdown(customers, by ConsentWhy(mail), in: s_)` + `find(person, contact_verdict, of: s_)` |
| Last export | Needs `export_log`; until then "not kept" |
| Plan and activity types in use | `find(plan_type \| activity_type)` → `rows` |
| OpenRouter spend, requests | `app_status(nura)`; `find(egress)` → `show` |
| Pinned customers | `find(person, pinned)` |
| Records from a newer app version | `app_status(sync).unknown_count` |
| Which device made a change | **Not answerable.** `change` has no device column |

## 7. Privacy deltas against the current spec

### 7.1 What newly reaches the model

1. **Per-record Coarse rows through `rows()` and `describe()`** for persons, policies, tasks, activities, documents, events, plans and app records. This contradicts §4.2 ("Dimension never on one person's row"), §4.5 ("no tool returns a `p_`") and §7.1 ("the model can never list people"). Those three passages need rewriting.
2. **New Dimension or Coarse fields:**
   - Customers: interest (aggregate only), ptc, ReviewField, status_pinned and status_set, protected-ID presence (`protected.customer_id`, `field` only).
   - Tasks and activities: task state, purpose, priority, due bucket and source; activity type.
   - Documents: type, size band, category map, folder handle.
   - Events: weekday, day part, venue handle.
   - Policies: transitions, plan-match flags.
   - Scans: state and doubt codes.
3. **Operational app state.** `change` metadata without labels or images, Trash kinds, sync notice kinds.
4. **Reference-derived Dims** on the book (StarBand, PremiumBand) and per-plan counts.
5. **Rendering, not egress.** Display tokens grow to every field. That adds no egress but widens what the renderer can reveal on screen and through sync.

### 7.2 Risks

- **Re-identification through rows.** A row of buckets under a handle, such as {lead, PDP, Humana, ptc denied, follow_up overdue, 2+ events}, can single out one person in a small book. Linking it with the provider's own data is unlikely, but possible over many sessions.
- **Linkage with aggregates.** Rows plus a breakdown in the same context ("the one LTC-interested 85+ person in county X") narrow a group down. Counting rows can also stand in for a suppressed count.
- **Health inference.** SNP plans, LTC interest, medical document categories and activity types named after conditions can all suggest health status.
- **Ids that are names.** Custom type names, folder names, venue text, device names and change labels can carry names.
- **Display surface.** The rendered names and phones on the screen sync with the conversation through `ai_handle` to every device.

### 7.3 Mitigations

1. **Rows are Coarse only.** No row ever carries geography (county, ZIP3 or state), an age band, a birth month, SNP type, cms_id, plan name, money or a date. The fixed Coarse lists in §2.3 are enforced by wire types and the egress-class test.
2. **Caps.** `rows()` returns at most 50 rows and 8 fields. Rows are released only when the set count is at least 11 or the set is scoped to a user-introduced handle. Larger sets are randomly sampled.
3. **Person-mode limits.** Any `p_` minted from rows or recent items sets `has_person`. Once set, County, Zip3, AgeBand, sensitive DocCategory, Interest(LTC) and SnpType dims and filters are rejected for the rest of the conversation, and §4.6 rule 6 (the health-term block) applies.
4. **No people in non-person rows.** Policy, task, activity and document rows carry `person: linked|none` unless the set is scoped to a user-introduced `p_` or `pol_`. Attendee, duplicate and scan sets never return rows.
5. **Free text never goes.** Notes, titles, reasons, labels, location text, custom type names and folder or device names cross only as handles. They are added to VaultIndex where they can name people, so the tripwire and the redactor catch them.
6. **Ledger.** Row field values join the release ledger as one-person cells. A breakdown cell that would difference against released rows to between 1 and 10 is suppressed. 3–4-filter and ZIP5 sets return `withheld`.
7. **Restricted config.** Until counsel answers Q1 and Q2, `rows_person` and `describe(p_)` are off, and so are policy, task and activity rows scoped to a person. The release config then sends state and ZIP3 only. Agent-own kinds (plan, event, folder, app state) stay on.
8. **Protected values.** Masked last4 is rendered only outside `src/ai/`. `merge::pairs_for_ai` returns match kinds only. Canary tests assert that allowance, protected values, `change` before/after, `sync_parked.record` and document contents never appear in any tool result, filter or `show` column.
9. **No new write path to security settings.** Settings writes don't exist. Undo and Trash restore are phase-2 actions behind confirmation.
10. **`Window` exception.** The today, last_7_days and last_30_days windows are allowed only for app-state kinds. They depart from §4.3's completed-periods rule and should be recorded as an exception to it.

### 7.4 Owner and counsel decisions

1. Q2 must be extended to cover `rows()` for every kind.
2. The SOA expiry rule doesn't exist in code (consent.rs, Proofs.svelte). Until the owner defines one, SOA buckets are `on_file|date_unknown|none`.
3. Choose between a daily and a weekly snapshot for task and event counts.
4. Decide whether to add the `scan_run` and `export_log` tables.
5. Confirm reclassifying protected-ID presence from Local to Dimension.