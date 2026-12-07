# Nura tool catalogue

Status: authoritative tool catalogue for the Nura assistant spec (`spec.md`, revision 4). It replaces the catalogue in spec §7.1 to §7.4 and extends §4.3 (release rules), §4.4 (tokens) and §4.5 (handles). Where the spec and this file disagree on a tool, this file wins. Spec §7.5 (sales plan), §7.6 (plan comparison) and §7.7 (emailing reports) stay where they are; this file lists their tools and points to them.

Inputs: `research/coverage-design.md` (first catalogue, built from a 217-question sweep), `research/coverage-checks.md` (privacy and coverage checks, all fixes adopted unless a decision below overrides one), `research/coverage-sweeps.md` (the 217 questions), and `research/review-rev3.md` and `research/review-rev3-sol.md` (the revision 3 review, applied in revision 4). Line numbers refer to 4f3d1ab. Code paths are under `src-tauri/src/` unless they start with `src/` (the SvelteKit side).

## 1. Paths and principles

The owner's goal: Nura can return every piece of information in the app. The model refers to records by handle and token, and the app fills in the values on the device. The privacy rule is unchanged: nothing person-level and no free text goes to the model.

### 1.1 Two paths

| Path | What happens | What the model sees |
|---|---|---|
| Display | The model writes a token (`⟦p_k3f9.phone⟧`) or calls `show()`. The app renders the value locally, in the chat panel. | Nothing. `show()` returns `{status: "shown"}`. Tokens are never resolved for the model. |
| Reasoning | The model calls a tool and reads its result. | Released aggregate cells, Coarse buckets for one person the user introduced, agent-own records, public data and app state. |

Any field a record's own page shows can go through the display path, except the never-renderable list in §4.2. The reasoning path is narrow on purpose.

### 1.2 Principles

1. **Book-wide person data reaches the model only as released aggregates.** k = 11, the complement rule, set lineage and the release ledger (§5.3) apply to every count with a customer behind it.
2. **No book-wide person rows.** `rows()` never returns rows for a person-bearing kind (§5.2) across the book. It returns rows for a person-bearing kind only when the set is scoped `of:` one user-introduced person, or one user-introduced policy, task or activity. Agent-own kinds return rows freely up to the limit.
3. **Person-bearing is decided by link, not by table.** A task, activity, document, change, Trash item or sync issue that links to a customer, policy or attendee counts as person data.
4. **Lists the model can't see are still answerable.** List tokens (`⟦s_x.each.plan_name⟧`) and `show()` render a whole set locally. The model never learns which records are in it.
5. **Only the user introduces a person.** A conversation-stable person handle (`p_`, `pol_`, `t_`, `a_`) exists only when the user created it with a chip, "Ask Nura about this" or a redactor swap. Tools never mint one.
6. **Same envelope whatever the data.** Missing, trashed and not-permitted records look the same to the model (`unavailable`). `show()` always returns `shown`.
7. **No writes without a click.** Actions need a confirmation dialog. Leaving the chat (opening a page, a preview, merge, Settings) needs a click on a button that names the target.

## 2. Handles

Six random base32 characters after the prefix, unique within a conversation, stored in `ai_handle` (spec §4.5). A handle from another conversation is a tool error.

### 2.1 Changes to `ai_handle`

`ai_handle` gains these columns (all synced with the conversation):

| Column | Meaning |
|---|---|
| `origin` | `user` or `tool`. Set to `user` only by the composer chip, "Ask Nura about this" and the redactor swap (spec §4.6 rule 2). Everything else is `tool`. |
| `lineage` | For an `s_`: the flattened, canonical predicate list that built it, including the parent set's lineage and every handle filter. Used by the release rules (§5.3). |
| `member_kind` | For an `s_`: the kind of record in the set. |
| `sort` | For an `s_`: the sort key the set was created with, and the stored member order. List tokens use it (§3.3). |
| `withheld` | For an `s_`: true when its count was withheld. Sets derived from it inherit the flag. |
| `person_scoped` | For an `s_`: true when its ancestry has a user-introduced `p_`, `pol_`, `t_` or `a_` scope, a user-introduced `e_` of kind `meeting` linked to a customer, or a `d_` scope linked to a customer. Sets derived from it inherit the flag, like `withheld` (§5.3 item 7a). |
| `scope` | For a row view `s_`: the parent set and the call that minted it. |
| `spec` | For a `pr_`: the review sheet's horizon, focus and daily cap. For a `cmp_`: the `ai_comparison` row id. |

`has_person` on `ai_conversation` is set when any handle in the conversation resolves to exactly one customer: a `p_`, a user-introduced `pol_`, `t_` or `a_`, a user-introduced `e_` of kind `meeting` linked to a customer, a `d_` linked to a customer, a row of a person-scoped `rows()` call. A meeting `e_` like that is also a `person_scoped` scope (§5.3 item 7a), so `describe(e_)` on it runs under person mode. It is never inferred from a set's size, because that would tell the model the size. When it is first set, replay drops the conversation's earlier county, ZIP3, age band, SNP and plan-level aggregate results and adds a fixed note (spec §4.7 rule 2).

`public_only` on `ai_conversation` marks a conversation opened from a comparison card (spec §7.6). It has no chips, no person handles and no book tools; its tool set is the CMS, news and calendar tools.

`snapshot_id` on `ai_conversation` pins the snapshot every book tool in the conversation reads, on every device (§5.3 item 10).

### 2.2 Prefixes

| Prefix | Kind | Source (file:line) | Minted by | Origin rules |
|---|---|---|---|---|
| `p_` | person (customer) | `customer`; `customers::get` (customers.rs:547), LIST (:581) | Chip, "Ask Nura about this", redactor swap of a name, phone, email or member ID | Always `user`. No tool mints one. `find(kind: recent)` never mints one. |
| `pol_` | policy | `policies::get` (policies.rs:645), `policies::list` (:611) | "Ask Nura about this" on a policy page; redactor swap of a policy number | Always `user`. Rows of policies are row refs (§2.3). |
| `t_` | task | `tasks::get` (tasks.rs:213) | "Ask Nura about this" on a task; @ picker | Always `user`. |
| `a_` | activity | `activities::get` (activities.rs:123) | "Ask Nura about this" on an activity; @ picker | Always `user`. |
| `pl_` | catalog plan (every plan, matched or not) | `plans::list` (plans.rs:186), `plans::get` (:210) | Redactor chip of a plan name; @ picker; `rows()` on a book-wide plan set; aggregate keys | `user` from chips, `tool` from rows and aggregates. Both are fine: a plan has no customer. |
| `pt_` | plan type, built-in or custom | `plan_types::list` (plan_types.rs:46) | Redactor chip; `rows()`; `Dim::PlanType` keys | Either. Built-in types also go by category. |
| `at_` | activity type | `activity_types::list` (activity_types.rs:71-79) | Redactor chip; `rows()`; `Dim::ActivityType` keys | Either. |
| `ca_` | carrier label with no CMS match | `policy.carrier` strings (figures.rs:195-202) | Redactor chip; `Dim::Carrier` keys | Either. A label is the agent's text, so it is Local and goes only as `ca_`. |
| `e_` | event | `events::get` (events/mod.rs:237), LIST (:169) | Redactor chip of an event name; @ picker; `rows()` on a book-wide event set; `event_performance` | Either. Events are agent-own except kind `meeting`, which is person-bearing (§5.2); people counts on them are Cells. |
| `vn_` | venue (distinct normalized `event.location`) | events/mod.rs:75 | Redactor chip; event rows; `Dim::Venue` keys in `event_performance` | Either. A venue used only by `meeting` events is person-linked (§7.4). |
| `fo_` | folder | `tree()` (documents.rs:401-414) | Redactor chip; @ picker | `user` only. Folders are person-bearing (named after clients), so `rows()` never mints them. |
| `d_` | document | `documents::list` (documents.rs:260), `documents::get` (:318) | Redactor chip; @ picker; "Ask Nura about this" | `user` only. A `d_` linked to a customer sets `has_person`. |
| `tg_` | task group (`source_kind`, `source_ref`, `purpose`) | tasks.rs:308-322, :384-403 | `rows()` on `kind: task_group` | `tool`. Minted per group row, never per title value, because batch groups are keyed on the lowercased title (tasks.rs:316-318). |
| `z_` | a 5-digit ZIP the user typed | redactor (spec §4.6 rule 5) | Redactor only, from the user's own text. Every typed ZIP becomes one. | `user`. The model never sees the digits. Once `has_person` is set it is opaque: every filter and CMS tool refuses it, and no county label stands in for it. |
| `s_` | frozen set of one kind, or a row view of one | `find`, `figure_set`, set-returning aggregates, `rows()` (row views) | Tools | `tool`. |
| `ch_`, `f_`, `src_` | chart, figure, source | spec §4.5 | Tools | Unchanged. `figure_math` mints `f_` too. |
| `pr_`, `cmp_` | sales-plan proposal, plan comparison | spec §7.5, §7.6 | `plan_tasks`, `compare_plans_for` | `tool`. Both are showable: `show(pr_)` or `⟦pr_x⟧` renders a "Review N tasks" button; `show(cmp_)` or `⟦cmp_x⟧` renders the comparison card. The model sees neither one's contents. |
| `tb_`, `bk_`, `sn_`, `rv_`, `dev_`, `eg_`, `cr_` | Trash batch, backup entry, snapshot, replaced vault copy, sync device, egress row, pending CMS release review | trash.rs:574; schedule.rs:65-107; backup/commands.rs:200-243; keyring.rs:319; spec §4.9; download.rs:348-358 | `rows()` on app-state kinds with no customer link; `app_status`; `data_freshness` | `tool`. A Trash batch any of whose records links to a customer, policy or attendee is a row ref, not a `tb_`. |

### 2.3 Row refs and internal ids

- **Row refs.** `rows()` mints a fresh row view `s_y` on every call. Its rows are `s_y#1` to `s_y#n`, in the order that call returned them. They are valid in tokens, `show()`, `describe()` and action targets. They never become a `p_`, `pol_`, `t_` or `a_`, and two calls never share a row ref, so the model can't join rows across calls.
- **Positional refs over a `find` set** (`⟦s_x#2.phone⟧`) use the stored sort order of `s_x` and work only in tokens (§3.3). The model never sees which record sits at a position.
- **Internal row ids.** `ea_` (attendee), `dp_` (duplicate pair), `sr_` and `sp_` (scan record and page), `dv_` (document version), `sv_` (saved view), `si_` (sync issue), `soa_`, `sh_`, `cx_`, `ph_` (SOA, status-history, consent-history and policy-history rows) are never sent to the model. They exist only as `show()` columns and section rows.

## 3. Tokens

### 3.1 Grammar

```
token   := "⟦" ref ( "." rel )? ( "." field )? "⟧"
ref     := handle                 any §2.2 kind with a row in §4.1: p_x, pol_x, t_x, a_x, pl_x, pt_x,
                                  at_x, ca_x, e_x, vn_x, fo_x, d_x, z_x, tg_x, tb_x, bk_x, sn_x, rv_x,
                                  dev_x, eg_x, pr_x, cmp_x
         | s_x "#" n              nth member of s_x in stored order (1-based), or a rows() row
         | s_x ".count"           exact local count of the set
         | s_x ".each"            every member, comma list, capped
         | s_x ".only"            the member when there is exactly one
         | f_n | f_n ".live"      a figure; .live recomputes the same formula to date
         | "app." topic           fixed singleton namespace (§3.5)
rel     := one hop from the relation table (§3.2)
field   := a renderable field of the target kind (§4)
```

`⟦h⟧` with no field renders the record's label (name, plan name, title, file name, venue text). An unknown field, an unknown hop or a disallowed field renders the inline placeholder "Nura can't show that". The model gets no signal either way.

### 3.2 Relation table

One hop only. The renderer refuses chains (`⟦t_x.policy.customer.phone⟧`).

| From | Hop | To | Notes |
|---|---|---|---|
| `p_` | `policies` | `pol` list | Renders like `.each` over the person's policies, open standings first. `⟦p_x.policies.policy_number⟧`. |
| `p_` | `last_activity` | `a` | Newest activity by date and time (timeline.rs:153). `⟦p_x.last_activity.notes⟧`. |
| `p_` | `next_task` | `t` | Open task with the nearest due date. |
| `p_` | `soa` | SOA row | Newest `appointment_proof` (customers.rs:564-570). |
| `pol_` | `customer` | `p` | |
| `pol_` | `plan` | `pl` | Catalog plan (`policy.plan_id`). |
| `pol_` | `primary_event` | `e` | `event_policy.is_primary` (schema.sql:114-120). |
| `t_` | `customer`, `event`, `policy` | `p`, `e`, `pol` | `⟦t_x.customer.phone⟧`. |
| `t_` | `from_activity` | `a` | Tasks with `source_kind = activity`. |
| `a_` | `customer`, `event`, `policy` | `p`, `e`, `pol` | |
| `a_` | `follow_up` | `t` | The follow-up task the activity created (activities.rs:38-105). |
| `e_` | `outcome` | outcome row | `⟦e_x.outcome.prospects⟧`, `.leads`, `.clients`, `.attended`, `.rating`, `.notes`, `.follow_up_notes` (results.rs:259-301). |
| SOA row | `document` | `d` | |
| `d_` | `folder` | `fo` | |
| row ref or `s_x#n` | any hop its kind allows | | `⟦s_y#1.customer.phone⟧`. |

The allowlist is per kind and per hop. A hop never reaches a never-renderable field: `⟦t_x.policy.allowance⟧` fails.

### 3.3 List tokens

`find` stores the set's sort order with the set (`ai_handle.sort`). The model can then point at members without knowing them.

| Token | Renders |
|---|---|
| `⟦s_x.count⟧` | The exact number of members of the frozen membership, or of the live membership for a day-window set (§5.7). Used whenever the model's count was withheld or suppressed. |
| `⟦s_x#n.field⟧` | The field of the nth member in stored order. Empty position renders "Nura can't show that". |
| `⟦s_x.each.field⟧` | A comma list of the field for every member, at most 10 values, then "and N more" as a link that opens the list in the chat panel. |
| `⟦s_x.only.field⟧` | The field when the set has one member. With more than one, it renders "N records, see list" as a link. With none, "None". |

Example: "Mary's Humana policy number is ⟦s_4k2.only.policy_number⟧." after `find({kind: policy, of: p_x, where: [{carrier: humana}]})`. The model never saw a policy.

### 3.4 Renderer rules

1. **One command.** Every token goes through `ai_render_token(conversation, token)`, a Rust command that the Mac and iPhone pages both call. It lives outside `src/ai/` (in `records/render_token.rs`) so it can read Local values through the normal record functions. A source test (`ai_never_imports_the_renderer`) stops `src/ai/` from calling it, so a rendered value can't reach a request body.
2. **Per-kind allowlist.** The command checks the handle's conversation and kind, the hop and the field against §3.2 and §4. It re-reads the record every time; handles are not authorization. Figures (`⟦f_⟧`) and `src_` chips are resolved by `src/ai/figures.rs` from stored results, which hold no Local values.
3. **Plain text nodes.** A rendered value is inserted as a text node, never parsed as Markdown, never re-scanned for tokens and styled so it can't pass for model text. A note containing `⟦p_y.ssn_masked⟧` renders as those characters.
4. **No tokens in actions.** The closed schema rejects `⟦` and `⟧` in every action string argument and in `save_insight`. `draft_message` accepts only its fixed `{placeholder}` set (spec §7.4).
5. **Outside the chat.** Notifications, the digest card, the Today card and lock-screen previews render tokens only as kind labels: "a client", "a policy", "an event".
6. **Copy provenance.** Every span the renderer fills in carries its handle, field and field class. Copying it puts a marker on the pasteboard (a private type beside the plain text). Redactor rule 2b (§12.3) reads the marker on paste. Vault free text that arrives without a marker is caught by `FreeTextIndex` (spec §4.6).
7. **Synced storage holds specs, not values.** `ai_message` stores the token form and the `show()` arguments. No rendered value is written to any synced table.
8. **Masked IDs.** `⟦p_x.ssn_masked⟧` and `⟦p_x.medicare_id_masked⟧` render "•••-••-1234" from `customer_get().protected[].last4` (customers.rs:572), or "Not on file", followed by an "Open profile to reveal" button. The renderer never calls `protected::open` or `protected::release` (protected.rs:201, :221); a test asserts it.
9. **Untrusted context.** When the turn's context holds untrusted RefText (news, plan descriptions, web results), every renderer entry point (tokens, `show()` tables, cards and sections) renders labels and Coarse values only. Sensitive fields (phone, email, address, birth date, member id, notes, coverage, policy number, money) show as "Tap to show" until the user taps.

### 3.5 App namespace

`⟦app.topic.field⟧` renders device state with no handle: `app.backup.last_verified`, `app.backup.folder`, `app.sync.last_sync`, `app.sync.pending`, `app.storage.records`, `app.storage.documents`, `app.storage.free`, `app.passphrase.due_on`, `app.cms.states`, `app.scan.pages`, `app.scan.added`.

### 3.6 Rendering on another device

- Tokens live in the model's canonical reply. `ai_handle` syncs record ids, so another device resolves a token against its own vault. Record values are live; `f_` figures, `ch_` charts and `s_` membership and order are frozen, so they match on every device.
- A record that is missing or in Trash on the reading device renders "Not on this device" or "In Trash". Only the local UI shows the difference.
- Device-only data (`bk_`, `sn_`, `rv_`, `eg_`, `app.*`, scan state) renders "Shown on the device that asked". `⟦f_n.live⟧` is recomputed on the reading device.
- The iPhone renderer applies the same allowlist and the same never-renderable list.

## 4. Renderable fields

### 4.1 Fields per kind

Every column and derived value that the record's own page shows can be rendered, plus the relation hops in §3.2. These are display-only. They never enter a tool result.

| Kind | Fields |
|---|---|
| person `p_` | name, first_name, last_name, phone, email, address, zip, county, state, birth_date, age, next_birthday, age_on_birthday, turns_65_on, member_id, join_date, created_at, current_coverage, notes, interests, status, status_since, status_pinned, was_client, had_in_force, permission, permission_date, permission_source, permission_refused, channels, do_not_contact, next_follow_up, last_contact_date, review_flags, ssn_masked, medicare_id_masked |
| policy `pol_` | plan_name, carrier, plan_type, cms_id, plan_year, policy_number, sale_date, effective_date, end_date, status, ever_active, standing, commission, residual_now, notes, unmatched_reason, review_flags, created_at; hops customer, plan, primary_event; sections history, residual_schedule, documents, tasks, activities, events (event_policy kind, is_primary, source, notes; results.rs:19-33) |
| plan `pl_` | name, carrier, type, year, cms_id, premium, coverage, description, document_url, retired_on, retired_reason, default_commission, default_residual, review_flags |
| plan type `pt_` | name, description, category, stand_in_commission, stand_in_residual |
| activity type `at_` | name, description, icon, color, active |
| carrier `ca_` | label text |
| event `e_` | name, kind, status, date, start_time, end_time, location, description, notes, registration, registered, attended, seats_left, capacity, cost_marketing, cost_booth, cost_giveaway, cost_other, total_cost, reminder_at, override_reason, follow_up, follow_up_due, follow_up_notes; hop outcome.* |
| venue `vn_` | location text |
| task `t_` | title, notes, state, priority, purpose, is_follow_up, due, due_time, created_at, completed_at, reminder_at, source; hops customer, event, policy, from_activity |
| activity `a_` | date, time, type, notes; hops customer, event, policy, follow_up |
| document `d_` | name, description, category, folder_path, size, type, added_at, downloaded, links; section versions (size, added_at, local) |
| folder `fo_` | name, path |
| task group `tg_` | title, source, purpose, created_at |
| SOA row | date, plan_types, document |
| ZIP `z_` | the ZIP as typed |
| backup entry `bk_` | at, kind, size, checked_at, damaged, available, file name |
| snapshot `sn_`, replaced copy `rv_` | at, delete_after, size |
| device `dev_` | name, platform, added, last_seen |
| Trash batch `tb_` | title, kind, at, days_left |
| egress row `eg_` | time, status, bytes, cost, request bytes (opens the "What Nura sent" viewer) |
| proposal `pr_` | label only: a "Review N tasks" button with N counted locally |
| comparison `cmp_` | label only: the comparison card (date, county, year, criteria, ranked plans with figures and sources, template reasons) |

New display-only sources, both local and outside `src/ai/`:

- `reminder_at` for tasks and events comes from a new public `reminders::next_for(record)`; today the value is computed inside the private `reminders::plan` (reminders.rs:94).
- `device.last_seen` and `show(p_, section: field_origins)` read `sync_row.clocks` (sync/mod.rs:76-81). Each clock carries a device id (sync/hlc.rs:13), and `keyring::devices` (keyring.rs:298) maps ids to names. This answers "which device changed this" on screen only.

### 4.2 Never renderable

These have no token, no `show()` column and no section, on any device.

| Field | Why | What Nura offers instead |
|---|---|---|
| Full SSN and Medicare number (`protected.*`) | Reveal needs fresh auth (protected.rs:241) | Masked last4 token and an "Open profile to reveal" button |
| `policy.allowance`, `allowance_on`, `allowance_undo` | Shown only on `/policies/[id]` (allowance.rs:78) | A button that opens the policy page |
| Document and file contents, `document.sha256`, `file`, `wrapped_key` | Free text and health data; keys | A button that opens the local preview (`show(d_)`) |
| `change.before` and `change.after` | Images are cleared at unlock (records/mod.rs:363-377) and hold any field | Nothing. "Previous phone number" and reschedule counts are not answerable. |
| Scan cells, headings and OCR text | Unreviewed text from printouts | A button that opens the existing masked scan screens |
| `sync_parked.record`, `sync_unknown.kept` | Whole records in transit | Counts in `app_status(sync)` and a button to Settings › Sync |
| Raw `ai_egress` bytes inside the chat | Already in the "What Nura sent" viewer | A button to that viewer |

## 5. Generic tools

### 5.1 Signatures

| Tool | Input | Output | Phase | MCP |
|---|---|---|---|---|
| `find` | `{kind, where?: Filter[≤4], of?: handle \| s_ \| row ref, sort?: SortKey}` | `{set: s_, count: Cell \| "withheld" \| Bucket}` (Bucket only for a one-record scope in the full config, §5.3 item 14) | 1 | no |
| `describe` | `{handle}` (a stable handle or a row ref) | The kind's Coarse fields (§6), released Cells, child sets | 1 | no |
| `rows` | `{set: s_, fields: CoarseField[≤8], limit: 1..50}` | `{view: s_y, rows: [{ref: s_y#n, ...fields}]}`, or `status: suppressed` | 1 | no |
| `show` | `{target: handle \| s_ \| row ref \| ch_ \| cmp_ \| pr_ \| plan_ids \| page, columns?: Column[≤12], sort?: {column, dir}, group?: Column, section?: Section, limit?: 1..100}` | `{status: "shown"}` | 1 | no |

`describe` replaces `person_brief` (spec §7.1). `find` replaces `find_people`.

### 5.2 Person-bearing and agent-own kinds

| Class | Kinds | Counts | `rows()` |
|---|---|---|---|
| Person-bearing | person; attendee; duplicate; scan record and page; policy; timeline; folder; event of kind `meeting`; task, activity and document when linked to a customer, policy or attendee; document in a folder; change, Trash item and sync issue unless their lineage pins a kind that never links (below); `recent` | Cells under k on distinct customers, complement rule, ledger | Only when scoped `of:` one user-introduced person, or one user-introduced `pol_`, `t_` or `a_`. Refused otherwise with the fixed code `rows_need_person_scope`. |
| Agent-own | catalog plan; plan type; activity type; event of any kind but `meeting`; task group (its people counts are Cells); task, activity and document with no customer link; app-state kinds with no customer link | Exact, but paired in the ledger (§5.3 item 13) | Free up to the limit, in exact sort order |

A book-wide task, activity or document set counts as agent-own only when its lineage contains `linked: none` (tasks), `link_kind: none` (activities) or `unlinked` plus `unfiled` (documents). A book-wide event set counts as agent-own only when its lineage has a `kind` filter other than `meeting` (a named kind or `not_meeting`). A change, Trash or sync issue set counts as agent-own only when its lineage pins the record kind (`record_kind` for change and sync issue, `kind` for Trash) to a kind that can never link to a customer, policy or attendee: event other than meeting, catalog plan, plan type, activity type, task group, backup and the like. Every other change, Trash or sync issue set is person-bearing, whatever its members, including the kinds task, activity, document, customer and policy and sets with no kind filter. A Trash batch is classed by the whole batch, not its main record. Rust decides from the lineage, never from the members, so the decision leaks nothing. Rows of unlinked documents carry no folder field.

Attendee, duplicate and scan sets never return rows, even when scoped. They are answered with counts and `show()`.

### 5.3 Release rules for `find`

These extend spec §4.3.

1. **Lineage.** Every `s_` stores its flattened predicate list: its own filters, its parent's lineage when built `of:` another set, and every handle filter. `of:` a single user-introduced handle is a scope, not a predicate, but it makes the set `person_scoped` (item 7a).
2. **Filter count.** Lineage plus new filters plus handle filters decide the release. Up to 2 predicates give a released count. 3 or 4 give `count: "withheld"`. More than 4 is a validation error.
3. **Complement.** Parents are computed over the flattened list: each parent drops one predicate. Any parent that differs from the cell by 1 to 10 suppresses the cell.
4. **Ledger keys.** The ledger key is the tool, the measure, the relation path, the scope, the figure part, the unit, the snapshot id and the canonical sorted predicate list. `find` counts, `book_breakdown` cells, `figure_set` counts and preset counts difference against each other within a conversation.
5. **Small handle filters.** A handle filter or scope that links 1 to 10 customers makes the count withheld. Item 12 gives the full rule.
6. **ZIP.** Any set with a `z_` in its lineage is always withheld.
7. **Withheld sets stay withheld.** `rows()` and `book_breakdown(in: s_)` on a withheld set always return `status: suppressed` with the same shape and no timing difference. Sets derived from it, and task groups created from it, inherit `withheld`.

   **7a. Person-scoped sets.** A set whose ancestry has a user-introduced `p_`, `pol_`, `t_` or `a_` scope, a user-introduced `e_` of kind `meeting` linked to a customer, or a `d_` scope linked to a customer, is `person_scoped`, and every set derived from it inherits the flag. `book_breakdown(in:)` and `figure_set` on it return `status: suppressed` with the same shape and timing as a withheld set. A `find` built on it returns `count: "withheld"`. Reasoning about one person goes only through `describe()` and the person's own scoped `rows()`. Display still works through `show()` and tokens.

8. **No sample flag.** `rows()` returns `min(limit, members)` rows with no `sampled` field. For a scoped person set that is a handful of records; for agent-own sets the count is exact anyway.
9. **Row order.** Rows of agent-own kinds (events other than meetings, catalog plans, plan and activity types, unlinked tasks, activities and documents, app state) use exact stored sort order. Rows of person-bearing and person-scoped kinds are ordered by the sort key's bucket, then randomly per call. Only `sort: newest` with `limit: 1` under a user-introduced person uses exact order there ("what did we talk about last time"). Display order in `show()` and list tokens may be exact, because the model never sees it.
10. **Snapshots** (spec §4.3):
    - Person-linked counts, including person-linked tasks and activities, `attention_summary`, `find(task, due: ...)` when linked, and `plan_tasks`, use the Monday snapshot.
    - Kinds with no customer link and app-state kinds use a start-of-day snapshot.
    - The snapshot is pinned per conversation (`ai_conversation.snapshot_id`, synced), so every call in a conversation, on any device, reads the same one.
    - Day windows (`today`, `yesterday`, `last_7_days`, `last_30_days`) are allowed on any kind. On person-linked kinds the count is withheld and rendered with `⟦s_x.count⟧`.
    - Any count of customer-linked records in `app_status`, `data_freshness` or app-state rows uses the Monday snapshot and enters the ledger under the same key as the matching `find` or `book_breakdown` cell. That covers `scan.people` and `storage.document_files`.
11. **Scoped filters.** When a set's lineage has a single user-introduced scope (`p_`, `pol_`, `t_`, `a_`, or `e_` through `of:`), every filter must map to a Coarse field of the target kind at the same granularity: a bucket enum the Coarse list emits, such as standing, category other than LTC, a CarrierId other than an SNP-only carrier, the starts, ends and age buckets, soa, or due. Any other filter makes the result withheld, so `rows()` returns `status: suppressed` (item 7). Examples: `pl_` or `CmsPlan`, `plan_type`, `plan_star_band`, `premium_band`, `category: LTC`, `covers:` or `lacks_category` naming LTC, an SNP-only carrier, any Period or Window, `snp_type`. `show()` and tokens still render the set.
12. **Small base.** Before releasing, Rust computes the exact number of distinct customers behind every `of:` scope and every handle filter (any prefix: `p_`, `pol_`, `t_`, `a_`, `e_`, `vn_`, `fo_`, `tg_`, `pl_`, `ca_`, `pt_`, `at_`, `d_`, or a set). If that number is 1 to 10, the `find` count is withheld and the set is marked `withheld`. A `book_breakdown` whose base population (the `in:` set plus `filter`) is under 11 serializes every cell, zeros included, as `{lt: 11}`. Item 7 then makes every derived set inherit the flag.
13. **Agent-own pairs.** An agent-own count whose lineage includes `linked: none`, `link_kind: none` or `unlinked` goes into the ledger under its canonical key, paired with the key that has that term removed. When a count under one key of the pair is already released and the count under the other would leave a remainder (total minus agent-own) of 1 to 10, the later count is returned as withheld and rendered locally with `⟦s_x.count⟧`. This holds whichever count comes first and whichever tool released it (`find`, `attention_summary`, `book_breakdown`, `describe`).
14. **One-record counts.** A set scoped `of:` one user-introduced `p_`, `pol_`, `t_` or `a_` returns `count: "withheld"` in the restricted release config, whether it has members or not, with the same shape and timing. The model shows the number with `⟦s_x.count⟧`. In the full config it returns the `describe` bucket (`none | 1 | 2_5 | over_5`) instead of a Cell.

### 5.4 The `of:` relation table

`of:` means "records of this kind related to the scope". The pair (target kind, scope kind) must be in this table; any other pair is a validation error.

| Target kind | Scope kind | Meaning |
|---|---|---|
| person | person set | Refinement: members of the set that also match `where` |
| person | event (`e_` or event set) | Attendees linked to a customer |
| person | policy set | Policy holders |
| policy | one person (`p_`) or person set | Their policies |
| policy | plan (`pl_`) or plan set | Policies on the plan |
| policy | event (`e_`) | Policies linked through `event_policy` |
| task | one person, person set, event, policy (`pol_` or policy set), task group (`tg_`) | Linked tasks |
| activity | one person, person set, event, policy | Linked activities |
| document | one person, policy, plan, event, task, activity, folder | Linked or filed documents (`document_link`, schema.sql:161-166) |
| event | one person | Events the person registered for or attended (timeline.rs:85-91) |
| attendee | event | The event's attendee list |
| duplicate | one person | Pairs that include the person |
| timeline | one user-introduced `p_`, `pol_`, `t_` or `e_` | Entries of that record (timeline.rs:144-283) |

A set scoped `of:` a person set is book-wide, so all of §5.3 applies to it, unless the person set is `person_scoped` (§5.3 item 7a). While `has_person` is set, filters and dims that §6.1 rejects return the fixed code `has_person_blocks_filter`, which the model can explain to the user.

### 5.5 `describe`

- Takes a stable handle or a row ref. `describe(p_)` and `describe` of a user-introduced `pol_`, `t_` or `a_` work only for `origin: user` (decision 4). A row ref from a person-scoped view works because its scope was user-introduced.
- Returns the kind's Coarse fields (§6) plus released Cells and child sets. Child-set counts for one person are buckets (`none | 1 | 2_5 | over_5`), never raw.
- In `describe` and `find`, not found, in Trash and not permitted all return `status: unavailable` with an empty `data`. A canary runs every tool against trashed, empty and full records and asserts byte-identical non-data envelopes.
- In the restricted release config (spec §13), `describe(p_)` and person-scoped `rows()` are off until Q2 and Q10 are answered. They stay in the compiled schema and return the fixed code `off_in_restricted_config` with the same shape every time. The system prompt tells the model to answer with a token on the set or record (`⟦s_x.each.standing⟧`, `⟦p_x.policies.policy_number⟧`) or with `show()`. So "What's Mary's policy number?" is answered with `⟦p_x.policies.policy_number⟧`. One-record counts are withheld (§5.3 item 14).

### 5.6 `rows`

- Fields come from the kind's Coarse list (§6). Never geography, age band, birth month, SNP type, cms_id, plan name, money or an exact date.
- On per-handle output: sensitive document categories (medical, identification, financial, claim) become `other`; LTC becomes `Other` in categories and `soa_covers`; a carrier that sells only SNP plans in `cms_plan_detail.snp_type` becomes `other_carrier`.
- Each call mints a new view `s_y` (§2.3).

### 5.7 `show`

- Renders inline in the chat panel: a table, a card, a chart or a record section. It returns `{status: "shown"}` after the local render is queued, so timing doesn't vary. Empty sections, missing values and trashed records appear only on screen.
- **Paging.** `limit` is the page size. A table longer than one page shows "Next" and "Previous" buttons, which page locally with no model call.
- **Day windows.** A set built on a day window (`today`, `yesterday`, `last_7_days`, `last_30_days`) displays its live local membership, so "who should I call today" shows today's list even after Monday. The model's count stays withheld.
- **`adds` column.** A set from `figure_set(part: counted)` on a money figure has one display-only column, `adds`: each record's amount from the figure's projection, the same value as the "Adds" column in /reports/records (`src/routes/reports/records/+page.svelte:44`, `:55`). It works in `columns`, `sort` and `group`, is rendered and sorted locally, and never enters a tool result.
- Columns are the target kind's renderable fields (§4.1), one-hop relation columns (`customer.phone`, `event.date`, `policy.plan_name`) and these aggregated person columns: `policies.plan_name` (list), `carriers`, `in_force_count`, `next_effective_date`, `soa_date`, `last_activity_type`, `open_tasks`. `sort` and `group` are local and may be exact.
- **Leaving the chat needs a click.** Record pages, previews, `merge`, `scan`, `reports/records` and `settings:{security|sync|backup|reminders|appearance|plan_data|nura}` appear as a button that names the target ("Open Mary Lopez's profile", "Open Settings › Sync"). Navigation started from that button passes a `no_visit` flag, so `recents.svelte.ts` skips `visits_save` (visits.rs:167) and Recents don't record it.
- **Untrusted context.** When the turn's context holds untrusted RefText (news, plan descriptions, web results), tables, cards and sections show the label plus Coarse columns, and sensitive fields wait for a tap (§3.4 item 9). "Show all columns" lifts the limit for that table.
- **Sections:** details, history, status_history, consent_history, soa, timeline, policies, tasks, activities, documents, events, attendees, versions, residual_schedule, follow_up, duplicates, plan_options (the CMS list for the person's county, computed locally), comparisons (the person's stored `ai_comparison` cards, rendered only on the device), outcome, field_origins.
- `show(pr_)` renders the "Review N tasks" button; `show(cmp_)` renders the comparison card.
- `show(pol_)` with no columns shows the policy card with an "Open policy" button; the policy page is the only place the allowance appears.

## 6. Filters, Coarse fields and sort keys

Filter values are enums, Periods, Windows and handles. No free text, no free dates, no free numbers. `missing:` filters test presence only; the values stay Local.

Periods: `Month(YYYY-MM)`, `Quarter(year, q)`, `PlanYear(year)`, `Ytd`, `Last12Months`, `Window(aep|oep, year)` for completed windows, and `WindowToDate(aep|oep, year)` (§7.1). As shipped, the wire `Period` has only `Month`, `Quarter`, `PlanYear` and `Ytd`; enrollment windows are not Periods but the arguments of `enrollment_sales` (§7.1, ticket 27). Forward Periods (`NextMonth`, `Month` up to 12 months ahead, `PlanYear(current + 1)`) are allowed on policy date filters and book measures, taken from the Monday snapshot. Windows: `today | yesterday | last_7_days | last_30_days`.

### 6.1 Person

Coarse sources: LIST (customers.rs:581), `consent::decide` (consent.rs:93), `timeline::related` (timeline.rs:43), NEXT_FOLLOW_UP (customers.rs:578), and the Rust port of birthdays.ts:14,28,40.

**Filters.**

| Group | Filters |
|---|---|
| Status | `status`; `status_entered{status, in: Period \| Window}`; `status_pinned`; `status_set: automatic \| by_hand \| pinned` |
| Policies | `plan_category` (has); `lacks_category`; `carrier: CarrierId \| ca_`; `plan: pl_ \| CmsPlan` (open standings, mirrors `plans::affected`, plans.rs:356); `plan_type: pt_`; `snp_type` (count only); `standing`; `in_force`; `ever_client`; `plan_star_band`; `plan_premium_band`; `ending_within_days: 30 \| 60 \| 90`; `renewal_affected_year`; `policy_count: 0 \| 1 \| 2_plus`; `sold_in: Period \| Window` |
| SOA | `soa: none \| date_unknown \| valid \| expiring_30_days \| expired \| covers:Cat \| signed_in:Period`; `soa_missing_for: Cat` (has a policy in that category and no `appointment_proof` whose `plan_type_ids` cover it, schema.sql:50); `soa_after_sale` (proof date later than the policy's `sale_date`); `soa_document: attached \| missing` |
| Interests and geography | `interest: Cat \| pt_`; `county` (incl. `unknown`); `state`; `zip3`; `zip: z_` |
| Dates | `age_band`; `t65_in: Period \| within_months 1..12`; `birthday_within: 0 \| 1 \| 7 \| 14 \| 30`; `joined_in: Period`; `joined_before: year`; `created_in: Period \| Window` |
| Contact and work | `last_contact: within_30 \| 30_180 \| over_180 \| never`; `contacted_in{type?: at_, in: Period \| Window}`; `not_contacted_in: Period \| Window` (no activity from the period's start to today); `follow_up: overdue \| within_7 \| within_30 \| later \| none`; `open_task: none \| any \| overdue` |
| Consent | `contact_verdict{channel, verdict: allowed \| warn \| blocked}` (replaces `channel_allowed`); `do_not_contact`; `ptc: granted \| denied \| unknown \| unverified \| refused_unverified`; `ptc_changed_in: Period` |
| Records | `needs_review: any \| ReviewField`; `possible_duplicate: email \| phone \| name_and_birth \| member_id \| id`; `missing: phone \| email \| address \| zip \| county \| birth_date \| join_date`; `has_id` (off, spec D5 on Q8) |
| Events | `attended_event: e_`; `attended_any_in: Period \| Window` |

`find(person, pinned)` is dropped; `find(kind: recent, which: pins)` covers pins.

**Rejected while `has_person` is set:** `county`, `zip3`, `zip`, `age_band`, `t65_in`, `birthday_within`, `snp_type`, `interest: LTC`, `plan` or `has_policies` on any `pl_` whose CMS match is a SNP, `plan` on any `CmsPlan` that is a SNP, and sensitive document categories. Inside a one-person scope, §5.3 item 11 also withholds every filter that isn't a Coarse field. `snp_type` with `age_band` and `interest: LTC` with `age_band` or `county` are rejected always.

**Coarse fields** (for `describe(p_)` and the person's own scoped rows):

| Group | Fields |
|---|---|
| Status | status, status_set, status_since (`under_30d \| 30_180d \| 180_365d \| over_1y`), customer_since (`under_1y \| 1_3y \| over_3y \| unknown`) |
| Policies | categories [Cat, LTC shown as Other], carriers [CarrierId, SNP-only as other_carrier], in_force (`yes \| pending \| no`), ever_client, policy_count (`0 \| 1 \| 2_plus`) |
| Contact and work | last_contact, follow_up, open_tasks (`none \| 1 \| 2_5 \| over_5`), events_attended (`none \| one \| two_plus`), last_event (age bucket) |
| Consent | channels_allowed, contact_verdict per channel, do_not_contact, ptc, ptc_changed (age bucket) |
| SOA and records | soa (`valid \| expiring_30_days \| expired \| date_unknown \| none`), soa_covers [Cat, LTC as Other], soa_document, needs_review, review_fields, possible_duplicate, documents (bucket), missing_fields |
| Child sets (describe only) | `policies: s_`, `timeline: s_`, each with a bucketed count |

Never on a person: county, ZIP, age band, birth month, SNP, cms_id, interests, dates, money, ids_on_file (off, spec D5 on Q8).

Sort keys for `find` (display order): last_name, last_contact, follow_up, status_since, next_birthday, turns_65_on.

### 6.2 Policy

Coarse sources: `timeline::standing` (timeline.rs:22-41), `money::Policy::state` (money.rs:95), `matching::match_plan` (matching.rs:67).

**Filters.**

| Group | Filters |
|---|---|
| Plan | `category`; `carrier: CarrierId \| ca_`; `plan_type: pt_`; `plan: pl_ \| CmsPlan`; `plan_year`; `snp_type` (count only); `plan_star_band`; `premium_band` |
| Standing and dates | `standing` (timeline standings or `reports::Standing`, mod.rs:45, with its date rules, figures.rs:216-228); `sold_in`; `effective_in` (incl. forward Periods); `effective_within_days: 30 \| 60 \| 90`; `ended_in: Period \| Window(aep \| oep, year)`; `ending_within_days: 30 \| 60 \| 90`; `status_changed{transition, automatic, in}` |
| Data quality | `missing: policy_number \| sale_date \| effective_date \| commission \| carrier_match`; `amounts_unverified`; `estimated`; `cms_match: available \| not_available \| unknown`; `has_unmatched_reason`; `linked_to_plan` |
| Next year | `next_year_match`; `renewal_affected_year` |
| Events | `from_event: e_`; `attribution: direct \| follow_up \| referral`; `primary_event` |

**Coarse fields** (person-scoped rows only): category (LTC as Other), carrier (normalized, SNP-only as other_carrier), standing, plan_year, starts (`started \| within_30 \| later \| undated`), ends (`none \| within_30 \| 31_90 \| later \| passed`), linked_to_plan, cms_matched, next_year_match with its reason enum (matching.rs:77-125), amounts_unverified, estimated, from_event (bool), attribution, documents (bucket), missing_fields.

Never on a policy row: SNP, cms_id, plan name, money, exact dates, county.

Sort keys: effective_date, sale_date, end_date (display); rows use the `starts` and `ends` buckets.

### 6.3 Catalog plan

Agent-own; rows are free.

- **Filters:** `year`; `plan_type: pt_`; `category`; `carrier: CarrierId \| ca_`; `retired: no \| retiring \| retired`; `needs_review`; `cms_match`; `in_next_year`; `has_duplicate`; `premium_differs_from_cms`; `has_policies` (rejected for a SNP-matched plan while `has_person`).
- **Coarse fields:** category, pt_, carrier (CarrierId or ca_), plan_year, cms_id and CMS name (Reference RefText) when matched, retired, retired_month, review (`copied \| amounts_unverified`), has_duplicate, premium_differs_from_cms (cms.rs:409), next_year `{exists_in_catalog, cms_reason}` (`copy_candidates`, plans.rs:273).
- **Released Cells:** policies by standing (plans.rs:218-224), interested, default_commission and default_residual (Measure, R3).
- **`describe(pl_)` adds:** `interested: s_`, `documents: s_`, `duplicates: [pl_]`, `area_reason`, and `if_retired{customers, policies, without_task, do_not_contact: Cell, set: s_, without_task_set: s_, policies: s_}`, a projection copy of `plans::affected` (plans.rs:356-388).

### 6.4 Plan type and activity type

Agent-own; rows are free.

- **Plan type:** filters `category`, `built_in`, `active`, `unused`. Coarse: category, built_in, active, plans (count), uses (Cell), interested (Cell).
- **Activity type:** filters `active`, `unused`, `seeded`. Coarse: seeded (`call \| email \| meeting \| event \| follow_up \| consultation \| custom`), icon, color, active, used (Cell). Source: activity_types.rs:71-79, seeds schema.sql:171-173.

### 6.5 Event

People-derived values are Cells. Events are agent-own except kind `meeting`, which is a one-on-one appointment with a client and is person-bearing (§5.2).

- **Filters:** `when: today \| this_week \| next_14_days \| next_90_days \| Period \| Window`; `kind`; `status`; `past_due` (mod.rs:170); `overlapping` (mod.rs:151-200); `needs_review`; `outcome_missing` (results.rs:210-218); `follow_up_state: none \| open \| overdue \| done \| cancelled`; `rating_min: 1..5`; `registration: open \| full \| closed` (`full` matches only events with 11 or more registered); `venue: vn_`; `weekday: mon..sun`. `kind` takes one of `seminar \| workshop \| exhibition \| meeting \| other` (events/mod.rs:20) or `not_meeting`.
- **Coarse fields:** kind, status, month, weekday, day_part, starts (`today \| 1_7 \| 8_14 \| later \| past`), registration (`full` only when 11 or more are registered, otherwise `open_or_full`), capacity as a band (`under_11 \| 11_25 \| 26_50 \| over_50 \| none`), past_due, overlaps_with [e_], needs_review, outcome_recorded, overridden, rating, follow_up_state, venue vn_. No Coarse field may let registered, attended or seats_left be derived when they are under 11.
- **Released Cells:** registered, attended, no_show, seats_left (complement against capacity), fill (suppressed when registered is under 11), linked tasks_open, activities, documents.
- **Sort keys:** date. Event rows use exact order (§5.3 item 9), so `find(event, when: next_90_days, kind: not_meeting, sort: date)` then `rows(limit: 1)` answers "my next event".
- Rows scoped `of:` a person are person-scoped and use row refs.

### 6.6 Attendee

Person-bearing, count only. No `rows()` and no `describe`.

- **Filters:** `event: e_` (or `of: e_`); `events_in: Period \| Window`; `attendance: registered \| attended \| no_show \| unknown`; `role`; `is_customer`; `possible_match` (`attendees::matches`, attendees.rs:180-215).

### 6.7 Task

Built on a projection; `tasks::due` (tasks.rs:167-184) is reused because it is pure.

- **Filters:** `state`; `purpose`; `priority`; `due: overdue \| today \| tomorrow \| this_week \| next_7_days \| later \| none`; `is_follow_up`; `timed`; `source: activity \| plan \| policy \| event \| batch \| nura \| none`; `linked: customer \| event \| policy \| none`; `group: tg_`; `activity_type: at_`; `created_in`; `completed_in`; `cancelled_in` (all `Period \| Window`).
- **Coarse fields:** state, purpose, priority, due bucket, timed, is_follow_up, source, linked, completed (`within_7 \| 8_30 \| 31_180 \| older`), documents (bucket).
- Linked tasks are person-bearing. `due: today` and `tomorrow` on linked tasks are day windows, so the count is withheld and `show()` lists them.

### 6.8 Task group

Agent-own row; people counts are Cells over distinct customers.

- **Filters:** `created_in`; `source: plan \| event \| policy \| batch \| activity \| nura`.
- **Coarse fields:** source, source_handle (`pl_` or `e_` only; a policy source is the enum `policy`, never a `pol_`), purpose, created_month, total, open, completed, cancelled (Cells), `set: s_` (inherits `withheld` from the set it was made from).

### 6.9 Activity

Activity notes are the riskiest field and stay display-only.

- **Filters:** `type: at_`; `in: Period \| Window`; `has_follow_up`; `link_kind: customer \| event \| policy \| none`.
- **Coarse fields:** type at_, age (`within_7 \| 8_30 \| 31_180 \| older`), timed, link_kind, has_follow_up, has_notes, documents (bucket).
- **Sort keys:** newest. With `limit: 1` under a user-introduced person this is the one exact-order case.

### 6.10 Document

- **Filters:** `linked_to: handle`; `link_kind`; `folder: fo_` (with subfolders); `category: DocCategory`; `type: pdf \| image \| text \| other`; `added_in: Period \| Window`; `unlinked`; `unfiled`; `multi_version`; `not_downloaded` (documents.rs:265, :1063).
- **Coarse fields:** type_group, size_band, versions_band (`1 \| 2_3 \| 4_plus`), added_month, link_kinds, downloaded, category (sensitive values as `other` on per-handle output).
- **Category values:** a closed map of the suggested list (`src/lib/documents/api.ts:57`) plus `scanned_printout` (scan/accept.rs:225-231) and `other`.

### 6.11 Folder

Person-bearing (agents name folders after clients). No rows.

- **Filters:** `parent: fo_`.
- **Coarse fields** (only through `describe(fo_)` on a user chip): documents and subfolders as buckets.
- `Dim::Folder` can't be combined with `DocCategory` or used while `has_person` is set. Unlinked documents in a folder count under k.

### 6.12 Duplicate

Person-bearing, count only.

- **Filters:** `match: email \| phone \| name_and_birth \| member_id \| id`; `of: p_`. The `id` value folds SSN and MBI matches together; `protected_id` is never visible.
- **Source:** a new `merge::pairs_for_ai()` outside `src/ai/` that runs `merge::Index::load` (merge.rs:85) and `Index::find` (:105) over the book and returns only (pair, match kind). The `ai_never_opens_protected_fields` test still holds.

### 6.13 Scan record and scan page

Person-bearing, count only. `show(page: scan)` opens the masked screens after a click.

- **Scan record filters:** `state`; `doubt: Doubt` (layout.rs:121-135); `clear`; `has_twins` (scan/records.rs:931-948).
- **Scan page filters:** `state: unread \| waiting \| unclear` (scan/commands.rs:79-101).

### 6.14 Timeline

For reasoning about one record. `show(section: timeline)` is the display path.

- **Scope:** `of:` one user-introduced `p_`, `pol_`, `t_` or `e_`. Rows only for a person, policy or task scope; an `e_` timeline is count and `show()` only.
- **Filters:** `entry: [code]`; `when: Period \| Window`.
- **Coarse fields:** code (`policy_sold \| policy_status \| task_added \| task_completed \| registered \| attended \| status_changed \| ptc_changed \| soa_added \| document_added \| field_changed \| contact`), record kind, when (`under_30d \| 30_180d \| over_180d`).
- `field_changed` replaces `find(change, of: record)`. Its fields list uses `FieldCode`, with allowance and current_coverage as `other_field` and SSN and MBI as `protected_field`. Entries whose only fields are collapsed ones are dropped.

### 6.15 Change

A projection over `change` without before and after (schema.sql:3-13; `record_history`, commands.rs:16-26). Book-wide only; no `of:`.

- **Filters:** `when: Period \| Window`; `action: create \| update \| trash \| restore`; `record_kind`; `source: me \| nura \| sync \| import \| scan`; `field: FieldCode`; `undone`; `undoable` (images still held, records/mod.rs:363-377).
- **Coarse fields:** action, record_kind, fields [FieldCode], when (age bucket), undone, source.
- The class comes from the lineage (§5.2): agent-own only when `record_kind` pins a kind that can never link to a customer, policy or attendee; person-bearing otherwise, whatever the members. Policy changes with `source: scan` are dropped, and so are changes whose only fields are `other_field` or `protected_field`.

### 6.16 App-state kinds

| Kind | Filters | Coarse fields | Person-bearing |
|---|---|---|---|
| trash | `kind: TrashKind` (trash.rs:32-45); `deleted: Window \| Period`; `purges_within: 7 \| 30` | kind, main_count (bucket), days_left (bucket) | Unless `kind` pins a kind that never links (§5.2). A batch is classed as a whole. |
| backup | `damaged`; `damaged_documents`; `kind: manual \| daily \| weekly`; `within: Age` | kind, at (Age), damaged, available, checked (Age), size_mb. No customer or policy totals; they are display-only. | No |
| snapshot, replaced | none | at (Age), delete_after (Age), size_mb | No |
| sync_issue | `kind: NoticeKind \| ParkedReason` (repair.rs:25-45); `record_kind` | kind, record_kind, at (Age) | Unless `record_kind` pins a kind that never links (§5.2) |
| egress | `when: Window \| Period`; `status` | status, tools, bytes_kb, cost | No |
| saved_view | `list` | list | No (names are Local; `show` only) |
| export | `when`; `kind` | kind, list, columns | Not kept (spec D5 on Q9: no `export_log`) |
| recent | `which: pins \| recent` (visits.rs:18-26) | none | Always. Returns a count and an `s_` for `show()` only; never mints a handle, never rows. |

## 7. Aggregate tools

Every aggregate writes an exact local chart (`ch_`) beside the released cells, as in spec §4.3.

### 7.1 Book tools

| Tool | Input | Output | Notes | Phase | MCP |
|---|---|---|---|---|---|
| `book_overview` | `{period?}` | Spec §7.1 output, plus `estimated: Cell` beside `left_out` on every money figure (money.rs:102-117) and change cells for commission and residual | Every `f_` has a `⟦f.live⟧` twin, so the answer matches the live Book card (`src/lib/reports/Book.svelte:10-16`) | 0 | yes |
| `book_breakdown` | `{measure, by?: Dim[0..2], filter?: [{dim, value}] ≤ 2, in?: s_, standing?: reports::Standing, period?: Period = Month(last completed)}` | `{cells, total, unknown, chart: ch_}`; with no `by`, the `total` cell only | `in: s_` adds the set's lineage to the predicate count; withheld and `person_scoped` sets return `suppressed`; a base under 11 gives every cell as `{lt: 11}` (§5.3 item 12). The total-only result goes through the same k, complement and ledger rules. | 0 (`in:` in 1) | yes, without `in` |
| `book_trend` | `{measure, interval: month \| quarter, from, to, by?: Dim}` | series of Cells | figures.rs:154 | 0 | yes |
| `funnel` | `{from, to}` | spec output plus `direct` (funnel.rs:92); medians need n ≥ 11 | | 0 | yes |
| `retention` | `{from, to, by?}` | spec output plus undated left-out count, `median_days_pending_to_active`, `median_days_sale_to_effective` (from `policy_history`, never `reason`) | | 0 | yes |
| `turning_65` | `{months_ahead: 1..12, by?: state \| county}` | counts per month and the same `s_` that `find(person, t65_in: within_months n)` returns | Thin preset. Dates through `show(s_, columns: [turns_65_on])`. | 0 | counts only |
| `renewal_exposure` | `{plan_year}` | spec output, plus the same person and policy `s_` that `find(..., renewal_affected_year)` returns | Thin preset | 0, refined in 3 | counts only |
| `attention_summary` | `{}` | overdue, due_today, done_today, follow_ups_7d (task sets; today.rs:58-85), events_14d (event set), review `[{kind: customer \| policy \| plan \| event, reason: no_effective_date \| review, count, set}]` (today.rs:38-56), soa_needs_review, no_contact_180 | Built on the same projection as `find(task)` and the same snapshot rule (§5.3), never on `today::get` rows | 0 | counts only |
| `event_performance` | `{from, to, event?: e_, by?: EventKind \| DayPart \| Weekday \| Venue \| EventRating \| AttendeeRole}` | per event or group: cost by CostType, registered, attended, no_show, show_rate, prospects, leads, clients with `basis: list \| override` (results.rs:240-241), policies by EventLinkKind, expected_commission, expected_residual, commission_per_dollar (results.rs:190-208), cost_per_policy, cost_per_person, rating, unlinked_attendees, attendees_became_customers | Event dims live only here. Warnings: commission_missing, commission_undated, commission_estimated. | 0 | no |
| `figure_set` | `{figure: f_, part: counted \| base \| undated \| missing \| unknown_start \| estimated}` | `{set: s_, count: Cell \| "withheld"}` | Re-runs the figure's projection on the conversation's pinned snapshot, mirroring `/reports/records`, without ids or amounts (reports/mod.rs:126-155). Refuses any `f_` minted by `figure_math`, because there is no projection to re-run. The new set's lineage is the source figure's canonical predicate list (measure, period, each dim fixed to the cell's key, each filter, and the lineage of any `in:` set). It is `withheld` when the source cell was released as `{lt: 11}` or the lineage has more than 2 predicates, and `suppressed` when the source is `person_scoped`. Person-bearing: `show()` only. With `part: counted` on a money figure, `show()` gets the display-only `adds` column (§5.7). | 1 | no |
| `figure_math` | `{op: ratio \| diff \| pct_change \| sum \| avg, a: f_, b: f_}` | `{value: Cell, f_}` | §7.5 | 1 | yes |
| `enrollment_sales` | `{season: aep \| oep, year?, by?: carrier \| plan_category}`; `year` defaults to the latest window that has opened on the copy's day | `{season, year, open, sold: {cells by standing today (pending, scheduled, in_force, cancelled, ended), total, unknown, chart}, left_out: {no_sale_date, no_effective_date, sold_later}, prior?, by?, money?: {sold_commission, pending_commission, first_residual}}` | The Reports page's AEP and OEP rule on the pinned book: AEP of year Y is sold October 15 to December 7 of Y and effective January 1 of Y+1; OEP of Y is sold January 1 to March 31 of Y. The rule is copied (`SeasonName::place`), since `src/ai` may not reach `records::reports`; a test in `enrollment.rs` checks the two agree. `prior` is the year before, sold up to the same day, when that window had sales. `money` only with the commission switch on. `open` is true through the window's last day. Every figure has `figure_set` lineage, so `show()` lists the policies; on a money figure, `part: estimated`, `undated` and `missing` list the policies its warnings counted. A window still to come, or more than three years back, is `period_out_of_range`. | 0 | yes |
| `book_areas`, `enrollment_calendar` | unchanged | | | 0 | spec |

`WindowToDate(aep | oep, year)` shipped as `enrollment_sales` (ticket 27), not as a Period: it is computed on the Monday snapshot and paired with the same day in the prior year's window. Both cells go through the release rules. On 2026-12-05 the snapshot is Monday 2026-11-30, so AEP 2026 counts sales from 2026-10-15 to 2026-11-30 and its `prior` counts 2025-10-15 to 2025-11-30. Sales dated after the snapshot are `left_out.sold_later`.

### 7.2 Measures

| Group | Measures |
|---|---|
| Customers | customers, customers_joined, customers_created, status_entries, ptc_granted, ptc_withdrawn, dnc_set, interested, duplicate_pairs |
| Policies | policies (with `standing`), policies_in_force, new_sales (effective), sold (sale date; shipped for AEP and OEP as `enrollment_sales`, `aep_sold` and `oep_sold`), started, ended, lapses, pending, pipeline, run_rate, commission, residual, status_changes |
| Tasks | tasks_created, tasks_completed, tasks_cancelled, tasks_open, tasks_on_time_rate, days_late (bins 0, 1_2, 3_7, 8_30, over_30), median_days_late |
| Activities | activities, activities_with_follow_up_rate |
| Events | events_held, registered, attended, no_show, show_rate, event_cost, attendees_became_customers, unlinked_attendees (time series only; event dims go through `event_performance`) |
| Documents | documents, document_bytes |

### 7.3 Dims

| Area | Dims |
|---|---|
| Spec §4.7 set | State, County, Zip3, AgeBand, PlanCategory, SnpType, CmsPlan, Carrier (CarrierId or ca_), PlanYear, Month, Status, Standing, Channel, TaskPurpose |
| Customers | Interest (Cat or pt_), Ptc, DoNotContact, ConsentWhy(channel) (consent.rs:58-112, incl. no_address for mail), ReviewField, InForce, MatchKind, LastContactBucket, FollowUpBucket, PolicyCount |
| Plans and policies | PlanType (pt_), CatalogPlan (pl_), CmsMatch, Linked, Transition(from, to, automatic), StarBand, PremiumBand |
| Event attribution | EventLinkKind (direct, follow_up, referral), EventAttribution (primary, linked_not_primary, none) |
| Tasks and activities | TaskState, TaskPriority, TaskSource, DueBucket, ActivityType (at_), LinkKind |
| Documents | DocCategory, DocType, Folder (fo_) |
| `event_performance` only | EventKind, EventRating, Weekday, DayPart, Venue (vn_), CostType, AttendeeRole |

### 7.4 Combination rules

- SnpType × AgeBand is rejected.
- Interest(LTC) × AgeBand or County is rejected.
- Folder × DocCategory is rejected. Folder is rejected while `has_person` is set.
- While `has_person` is set: County, Zip3, AgeBand, SnpType, Interest(LTC) and sensitive DocCategory values are rejected (code `has_person_blocks_filter`).
- Venue cells for a venue used only by `meeting` events need 11 attendees.
- With `in: s_`, the set's lineage counts as predicates alongside `filter`. More than 2 predicates in total and the cells are withheld. Complement parents run over the flattened list.
- Event cost, document bytes and agent-own counts with no customer link have no k, but they take part in the ledger and secondary suppression (§5.3 item 13). In a breakdown by LinkKind, or any breakdown whose total includes linked records, the `none` cell is suppressed whenever a sibling cell is suppressed or the total minus `none` is 1 to 10. Every other cell uses k on distinct customers.
- A base population under 11 (the `in:` set plus `filter`) gives every cell as `{lt: 11}`, zeros included (§5.3 item 12).
- Money measures follow R3's switch.

### 7.5 `figure_math`

- Rust computes the result from the operand values the model received, never from the exact stored figures behind them, then releases it as a Cell and mints a new `f_` with the formula, period and unit.
- A suppressed operand (`{lt: 11}` or withheld) gives a suppressed result. A result from released cells adds no information the model couldn't derive itself.
- `figure_set` refuses a `figure_math` result (§7.1).
- `ratio`, `avg` and `pct_change` follow the rate rule: numerator and denominator both 0 or at least 11 distinct people. `diff`, `sum` and `pct_change` need the same unit; `avg` is a money or count figure divided by a count figure.
- Money results follow R3. A bare number the model computes itself still gets the "Nura didn't get this figure from your data" underline.

## 8. CMS and news tool changes

No customer input reaches these tools. Changes to spec §7.2:

| Tool | Change |
|---|---|
| `plans_in_area` | Adds `figure_filters: [{figure: FigureKey, op: max \| min \| is, value}] ≤ 3`, `columns: FigureKey[≤6]` and `sort: FigureKey` (cms/figures.rs:452). Returns total, hidden_snp, types and carriers. |
| `plan_details` | Every cell carries kind, low and high, per, days, a note enum (`too_new \| not_enough_data \| no_pbp \| not_in_pbp \| differs_by_county`) and its source (compare.rs:113, figures.rs:18-47). |
| `plan_search` (new) | `{text ≤ 60, year, county_fips?}`. CMS-only projection of `cms::find` (cms.rs:346) without the catalog join. Phase 0, MCP yes. |
| `plan_service_area` (new) | `{plan_id, year}` returns counties `[{fips, name}]` and a count from `cms_area` (plans.rs:253-271). States where every county is served are summarized. Phase 0, MCP yes. |
| `market_summary` | Takes `by: plan_type \| carrier \| snp_type` (spec §7.2). |
| `geo_lookup` | Also takes `{state}` alone and returns the county list (counties.rs:151). |
| ZIP arguments | `plans_in_area`, `geo_lookup` and `rank_plans` take a `z_` from the user's text, never digits from the model. A `z_` is refused while `has_person` is set. |
| `data_freshness` | Adds per year: origin, pbp, plans, counties, old, months, missing-figure counts (matching.rs:38, :177). Adds `download{on, checked, succeeded, failure: CmsFailure (download.rs:97-120), pending_reviews: [{cr_, year, release, dismissed, affected_policies: Cell, affected_plans: Cell}]}` (download.rs:348-358, `losses` :310). Takes over `plan_data` from the setup checklist. Never sends `states` or `more` (download.rs:417); those render as `⟦app.cms.states⟧`. |
| `rank_plans` (new) | `{county_fips \| z_, year, wants, plan_type?, max_premium?}`. Ranks with the local scoring in `src/ai/compare.rs` and returns the ranked CMS plans with public figure Cells and sources. A reasoning tool: no person is involved, so public plan data goes to the model. While `has_person` is set it returns `has_person_blocks_filter` whatever its arguments. Phase 2, MCP yes. |
| Plans for one client | `compare_plans_for` (§8.1, spec §7.6). `show(p_, section: plan_options)` lists the county's plans locally. |

News tools (spec §7.3) are unchanged.

### 8.1 Proposal tools

Read-only. They don't end the turn, need no confirmation and aren't offered over MCP. Approving a plan or saving a comparison is a step the user takes in the review sheet or on the card.

| Tool | Input | Output | Notes | Source | Phase |
|---|---|---|---|---|---|
| `plan_tasks` | `{horizon?: this_week \| next_7_days \| next_14_days, focus?: [Playbook], daily_cap?: 1..30}` | `{proposal: pr_, by_playbook: [{playbook, tasks: Cell, left_out: Cell}], total: Cell}` | A fixed weekly summary computed on the pinned Monday snapshot with the default horizon and cap, released under k, the complement rule (`total` is the column total) and the ledger. `focus`, `horizon` and `daily_cap` change only the local review sheet, stored in the `pr_` spec. Approval runs `plan::apply` (spec §7.5). | `src/ai/plan.rs` | 2 |
| `compare_plans_for` | `{person: p_, year?, wants?: [Criterion], plan_type?: Cat, max_premium?}` | `{status: "shown", comparison: cmp_}`, the same whatever the outcome or timing. It returns as soon as the card is queued, before scoring or any county picker, like `show()` (§5.7) | Runs fully on the device: candidates, scoring and template reasons. No request is made. `include_snp` is a card-only control. Works in the restricted config. | `src/ai/compare.rs`; CMS-only projections of compare.rs:427, :626 | 2 |

## 9. App-state tools

### 9.1 Egress class `Operational`

A class in `src/ai/egress.rs` (spec §4.2) for app configuration and health that describe the vault, not a customer. It allows closed enums, booleans, bounded config integers, rounded sizes and Age buckets (`within_hour \| today \| 1_7d \| 8_30d \| over_30d \| never \| clock_ahead`). Counts of customer records stay Measure Cells under k on the Monday snapshot (§5.3 item 10). A total that moves when one customer-linked record changes (sync queues, scheduled reminders, backup record counts) is display-only or a boolean, because a live total differenced day to day shows one person's change.

The spec §4.2 row "`change.*`, `sync_*`, `setting.*` Local, unreachable" is split: raw rows stay unreachable, and projections may read the named columns from the status functions below.

### 9.2 `app_status({topic})`

Phase 1, not on MCP.

| Topic | Model-visible fields | Source | Display only |
|---|---|---|---|
| backup | warning (`none \| never \| old \| failed \| damaged_documents`), last_verified (Age), schedule, running, folder_available, failure `{code: AppErrorCode, at: Age, needed_mb}`, damaged_documents and missing_documents (Cells) | `schedule::status` (schedule.rs:293-350), `Failure` (:83-87) | folder path, file names, exact times |
| snapshots | count, newest, oldest, next_expiry (Age) | backup/commands.rs:234-243 | exact times |
| storage | records_mb, documents_mb, replaced_mb, other_mb, free_gb, document_files (Cell), replaced `{count, total_mb, next_delete}` | backup/commands.rs:200-208, :262-295 | exact bytes |
| sync | enabled, available, on, last_sync (Age), problem (closed, worker.rs:118), restoring, rekeying, recovery_stale, has_stuck (bool: any pending, waiting, too-large or damaged rows), skew `{present, ahead, at}`, issues by kind × record_kind (Cells), restore `{last: Age, kept by kind: Cell}` (restore.rs:41-52), has_unknown (bool) | sync/commands.rs:66-128, worker.rs:92-115, unknown.rs:28 | parked records, kept rows, pending, waiting, too_large, damaged, files_up, files_down, unknown_count |
| devices | `[{dev_, platform, this, added: Age}]` ≤ 10 | `keyring::list` (keyring.rs:319) | device names, `last_seen` |
| security | idle_minutes, lock_grace_seconds, passphrase `{due: Age, confirmed}`, biometrics `{available, enabled, stale, kind}`, recovery `{on, stale}` | settings.rs:80-111, vault/mod.rs:127-240, sync/commands.rs:470-486 | due date |
| reminders | permission state, tasks, events, daily, task_lead, event_lead, capped | reminders.rs:47-255 | daily_time, reminder times, scheduled_7_days |
| appearance | show_nura, celebrations, motion, cards, theme | settings.rs:19-20, :80-91 | none |
| setup | backup step state, customers_added (bool; setup.ts:40 needs only `f.customers > 0`), reminders | `src/lib/today/setup.ts:23-66` | the customer count (plan data moved to `data_freshness`) |
| nura | requests and cost this month, budget, blocked_count, counts by status | `ai_egress`, `ai_usage` | request bytes |
| scan | started, running, pages, read, unread, waiting, unclear; found, open, approved, skipped, people, policies_added, policies_updated (Cells) | scan/commands.rs:59-104, accept.rs:22-41 | headings, cells, images |

### 9.3 Settings and history

- No settings write tools. `show(page: settings:*)` appears as a button and needs a click, so injected text can't weaken lock, sync or backup settings.
- Scan history after `finish()` (scan/mod.rs:498) and export history aren't kept today. Recommendation: add device-only tables `scan_run` (started, finished, pages, added, updated, skipped) and `export_log` (at, kind, list, columns, row count as a Cell). Owner decision Q9. Until then Nura says "Nura doesn't keep a record of that."

## 10. Actions

Every action ends the model's turn with "waiting for your confirmation". A native dialog shows the real effect, rendered locally with real names. The dialog binds to the frozen set, the lock epoch and each person's current permissions, and rechecks them on Confirm. The model gets `{status: "confirmed" | "declined"}` plus count Cells where listed. Actions never run in parallel and are never offered over MCP. Token characters are rejected in every string argument. The proposal tools `plan_tasks` and `compare_plans_for` are not actions (§8.1).

| Action | Input | Effect after confirmation | Source | Phase |
|---|---|---|---|---|
| `create_tasks` | `{target: s_ \| p_ \| row ref, title ≤ 120, due: date, purpose: service \| outreach \| follow_up, channel?: call \| text \| email \| mail}` | One task per person through `Batch` labelled "Nura". `channel` is required for outreach and follow-up. Runs `contact_gate` (spec §11.1) and `oep_guard` per person. The preview returns `included: Cell` and `left_out_by_reason{do_not_contact, channel, unknown, unverified, denied, duplicate, check_first}: Cell`, each with an `s_`. A withheld target gives a withheld group. | tasks.rs:73 (`create`), `src/ai/compliance.rs` | 2 |
| `draft_message` | spec §7.4, including the `{compared_plans}` placeholder, filled locally from `ai_comparison` as a fixed table of CMS figures with sources: plan name, plan type, carrier legal or marketing name, contract and plan ID, premium, MOOP, Star Rating as "X out of 5 stars" with contract year, and the low-performing notice when flagged | spec §7.4 | `contact_gate`, consent.rs:93 | 2 |
| `log_activity` | `{target: p_ \| e_, type: at_, day: today \| yesterday \| date, follow_up?: {due: date, purpose}}` | Opens Quick Log prefilled. The user types the notes and presses Save. A comparison card's "Save to John's record" uses this with the Plan comparison type and template notes (spec §7.6). | activities.rs:38-105, QuickLog.svelte | 2 |
| `complete_tasks` | `{target: s_ \| t_ \| row ref}` | Completes the open tasks in the set | tasks.rs:110 | 2 |
| `reschedule_tasks` | `{target: s_ \| t_ \| row ref, day: date}` | Moves due dates | tasks.rs:132 | 2 |
| `export_list` | `{target: s_, list: customers \| policies \| plans \| activities \| tasks \| events \| documents, columns: Column[]}` | Save panel with the CSV. Columns are `List::columns()` minus SSN, Medicare number and allowance. | export.rs:89-204, :496; protected columns export.rs:230-240, :345-353 | 2 |
| `export_mailing` | `{target: s_}` | Save panel with the mailing CSV; people without permission or an address are left out and counted by reason | consent.rs:154-195, :493-505 | 2 |
| `export_report_pdf` | `{report: overview \| trends \| mix \| funnel \| retention \| events \| digest, period, group?: reports::GroupBy (plan_type \| carrier \| plan; default plan_type), standing?: reports::Standing}` | Save panel with the PDF | pdf.rs:365, `report_doc` :140 | 2 |
| `export_retirement_pdf` | `{plan: pl_}` | Save panel with the retirement report. The dialog has the customer-field picker; the model can't pass fields. | pdf.rs:384, `retirement_doc` :258 | 2 |
| `email_report` | `{report: overview \| trends \| mix \| funnel \| retention \| events \| plan_retirement \| digest, period?, group?: reports::GroupBy, standing?: reports::Standing, plan?: pl_, fields?: [phone \| email \| address \| birth_date], to_self?: bool}` | See below | spec §7.7 | 2 |
| `save_insight` | `{title, body, refs: [ch_ \| s_ \| stable handle]}` | Pins to Insights and the Today card. No tokens in title or body; refs render as chips. | spec §7.4 | 2 |
| `restore_from_trash` | `{target: s_ \| row ref}` (trash set) | Restores the batches | trash.rs:504 | after 2 |
| `undo` | `{target: s_ \| row ref}` (undoable change set) | Undoes the batches while their images exist | records/mod.rs:266, :363-377 | after 2 |

**`email_report` in detail.**

1. The dialog says "Opens Mail with overview.pdf attached. You choose who it goes to." With `to_self: true` and `agent.email` set, it says "Opens Mail with overview.pdf addressed to you." If `agent.email` is unset, the To field stays empty and the first wording is used.
2. Rust renders the PDF (`reports/pdf.rs` `report_doc` :140 or `retirement_doc` :258; the digest gets a new doc built the same way) and writes it to `email/` in the app folder, with iOS file protection Complete and excluded from backup.
3. `swift/shared/MailCompose.swift` opens the system compose window with the PDF attached. The To field is empty, or `agent.email` with `to_self`. Subject and body come from a local template ("Overview report, November 2026"). On iOS the PDF goes in through `addAttachmentData`.
4. The model never sees the recipient, `agent.email`, the subject, the body or the PDF.
5. Files in `email/` are deleted on lock in the lock steps that call `records::documents::dropped` (desktop `lock`, `lib.rs:52`; mobile `begin_lock`, `lib.rs:102`), at launch, and when the compose or share flow finishes. On iOS the file is deleted right after `addAttachmentData`. The `mailto:` fallback can't attach files, so it says: "Save the PDF and open a new email. Attach the file yourself."
6. For `plan_retirement` the default attachment is a summary without the client list. "Include client list" shows the field picker (phone, email, address, birth date, notes, activities; `RETIREMENT_FIELDS`, pdf.rs:247) with a column preview. Notes and activities start unchecked and are labelled "may include health details". `fields` from the model only preselects the picker. `fields` never turns on Include client list and can preselect only phone, email, address and birth date; notes and activities always start unchecked. The dialog says the PDF includes policy numbers (pdf.rs:307) and that sharing a client's details with another TPMO needs that client's prior express written consent for that recipient (42 CFR 422.2274(g)(4)).
7. Mail handoff is a disclosure the user controls, separate from AI egress (spec §7.7).

**Never an action:** merging customers (merge.rs:417 may need fresh auth), protected reveal, snapshot restore, settings writes. Each appears at most as a button that opens the right page.

## 11. Coverage

All 217 sweep questions, by area. `#` is the question number in `research/coverage-sweeps.md`. Calls are abbreviated: `find(person, x)` means `find({kind: person, where: [x]})`. "Display" means the answer is rendered locally and the model never sees the value.

In the restricted config, a `describe(p_)` or a person-scoped `rows` step is replaced by the token or `show()` named in that row. Rows that name only `rows` use `⟦s_x.each.<field>⟧` or `show(s_)`. Event rows need `kind: not_meeting` (or another non-meeting kind) to get rows; otherwise the set is person-bearing (§5.2).

### 11.1 Customers (#1 to #39)

| # | Question | Calls |
|---|---|---|
| 1, 2, 39 | Mary's phone, email, address, member ID, birth date, age, ZIP, county, join date, notes, current coverage | Display: `⟦p_x.phone⟧`, `⟦p_x.age⟧`, `⟦p_x.notes⟧` and so on |
| 3 | Mary's SSN or Medicare number | **Not answerable.** `⟦p_x.ssn_masked⟧` and the "Open profile to reveal" button only (protected.rs:241 needs fresh auth) |
| 4 | Is an ID on file; who is missing a Medicare ID | Display: `⟦p_x.medicare_id_masked⟧` shows "Not on file"; `find(person)` then `show(s_, columns: [name, medicare_id_masked], sort: medicare_id_masked)`. The model can't count it until Q8. |
| 5 | Tell me about Mary | `describe(p_)` (off in restricted config), `show(p_)` |
| 6 | Whole list with phone, county, next follow-up, by last name | `find(person)` then `show(s_, columns: [name, phone, county, next_follow_up], sort: last_name)` |
| 7 | Leads interested in Supplement or LTC | `find(person, status: lead, interest: Supplement)`; same with LTC (rejected while `has_person`); `show(s_)` |
| 8 | Interest per plan type, and how many have no policy | `book_breakdown(interested, by: Interest, filter: InForce no)` |
| 9 | DNC on; PTC unknown or unverified | `find(person, do_not_contact)`; `find(person, ptc: unknown)`, `find(person, ptc: unverified)` |
| 10 | Who can I text or email now; who is a warning | `find(person, contact_verdict{text, allowed})`, `{text, warn}` |
| 11 | When and how Mary gave permission | Display: `⟦p_x.permission_date⟧`, `⟦p_x.permission_source⟧` |
| 12 | Mary's consent history | `show(p_, section: consent_history)`; reasoning: `find(timeline, of: p_, entry: ptc_changed)` then `rows` |
| 13 | Granted, withdrew, DNC last quarter | `book_trend(ptc_granted \| ptc_withdrawn \| dnc_set, interval: quarter)` |
| 14 | No SOA, undated SOA, SOA not covering MA | `find(person, soa: none)`; `find(person, soa: date_unknown)`; `find(person, soa_missing_for: MA)` |
| 15 | Open Mary's signed SOA | `show(p_, section: soa)`; the document opens from its button |
| 16 | Why Mary is inactive; when she became a client | `describe(p_)` (status_set, status_since); `show(p_, section: status_history)`; display reason: `find(timeline, of: p_, entry: status_changed, sort: newest)` then `⟦s_x#1.reason⟧` |
| 17 | Became a client last month; went inactive in Q3 | `find(person, status_entered{client, Month(2026-11)})`; `status_entered{inactive, Quarter(2026, 3)}`; `show(s_)` |
| 18 | Conversions this year and time taken | `funnel(Ytd)` |
| 19 | Pinned status | `find(person, status_pinned)` |
| 20 | Needs review and what's flagged | `find(person, needs_review)`; `book_breakdown(customers, by: ReviewField)`; `show(s_, columns: [name, review_flags])` |
| 21 | Turning 65 in 3 months, with dates | `turning_65(3)` then `show(s_, columns: [name, turns_65_on])` |
| 22 | Birthdays this week, age turning | `find(person, birthday_within: 7)` then `show(s_, columns: [name, next_birthday, age_on_birthday])` |
| 23 | Age mix, how many 75+ | `book_breakdown(customers, by: AgeBand)` |
| 24 | Added per month; joined before 2020 and never bought | `book_trend(customers_joined, month, Ytd)` or `customers_created`; `find(person, joined_before: 2020, ever_client: false)` |
| 25 | Follow-up due or overdue | `find(person, follow_up: overdue)`, `follow_up: within_7` |
| 26 | Not contacted in six months | `find(person, last_contact: over_180)` |
| 27 | County unknown; ZIP 45202 | `find(person, county: unknown)`; `find(person, zip: z_)` (no person in the conversation), withheld, then `⟦s_x.count⟧` and `show(s_)` |
| 28 | Prospects in Hamilton County interested in Supplement who allow calls | `find(person, status: prospect, county, interest, contact_verdict{call, allowed})`, withheld, then `⟦s_x.count⟧` and `show(s_)` |
| 29 | Quick read of each person in a set | No book-wide rows. `book_breakdown(customers, in: s_, by: InForce \| LastContactBucket)` for reasoning; `show(s_, columns: [name, status, in_force_count, last_contact_date])` for the user |
| 30 | Duplicates and why | `book_breakdown(duplicate_pairs, by: MatchKind)`; `find(duplicate)` then `show(s_)` |
| 31 | Is Mary a duplicate; merge | `describe(p_).possible_duplicate`; `find(duplicate, of: p_)` then `show(s_)`. Merge is never an action: a button opens the merge page. |
| 32 | Mary's timeline | `show(p_, section: timeline)`; `find(timeline, of: p_)` then `rows` |
| 33 | Mary's policies in force and policy number | `find(policy, of: p_, standing: in_force)` then `rows`; display `⟦s_x.each.policy_number⟧` or `⟦p_x.policies.policy_number⟧` |
| 34 | Events Mary attended | `find(event, of: p_)` then `rows`; `show(p_, section: events)` |
| 35 | Attendees who aren't customers; possible matches | `find(attendee, is_customer: false)`; `find(attendee, possible_match)`; `show(s_)` |
| 36 | Walk-ins who became customers | `event_performance(Month(2026-11)).attendees_became_customers` |
| 37 | Who is 513-555-0101 | Redactor swaps it to a `p_` chip; display `⟦p_x⟧` |
| 38 | Customers by status and change | `book_overview`; `book_trend(customers, by: Status)` |

### 11.2 Policies and plans (#40 to #75)

| # | Question | Calls |
|---|---|---|
| 40 | Policy number on Mary's Humana plan | `find(policy, of: p_, carrier: humana)` then `⟦s_x.only.policy_number⟧` |
| 41 | All Mary's policies with plan, status, dates, residual | `find(policy, of: p_)` then `show(s_, columns: [plan_name, standing, effective_date, end_date, residual_now])` |
| 42 | Is Mary's PDP pending or active | `find(policy, of: p_, category: PDP)` then `rows(fields: [standing])`; restricted: `⟦s_x.each.standing⟧` |
| 43 | When Mary's Supplement starts and when she bought it | `find(policy, of: p_, category: Supplement)` then `⟦s_x.only.effective_date⟧`, `⟦s_x.only.sale_date⟧` |
| 44 | Expected commission and residual on Mary's policy | `⟦s_x.only.commission⟧`, `⟦s_x.only.residual_now⟧`; `show(s_x#1, section: residual_schedule)` |
| 45 | Policy status history and cancel reason | `show(pol_ \| s_x#1, section: history)`; the reason is display only |
| 46 | Mary's policies that qualify for the allowance | **Not answerable.** `show(pol_)` gives an "Open policy" button; the allowance appears only there |
| 47 | Active MA in force now vs last year | `book_breakdown(policies_in_force, by: PlanCategory, period: Month(2026-11))` and `Month(2025-11)`, then `figure_math(pct_change)`; `book_overview` change cells |
| 48 | Commission YTD by carrier and by plan type | `book_breakdown(commission, by: Carrier, Ytd)`; `by: PlanType` |
| 49 | Residual last quarter; run rate | `book_breakdown(residual, Quarter(2026, 3))`; `book_overview.run_rate` |
| 50 | Pipeline and its commission | `book_overview` (pending, pipeline); `book_breakdown(pipeline, by: Carrier)` |
| 51 | List pending policies | `find(policy, standing: pending)` then `show(s_)` |
| 52 | Sold in October vs went effective | `book_breakdown(sold, Month(2026-10))` and `new_sales`; `figure_math(diff)` |
| 53 | Lapses this year; cancelled vs ended | `retention(Ytd)` |
| 54 | Ending in the next 60 days | `find(policy, ending_within_days: 60)` then `show(s_)` |
| 55 | Auto-ended vs ended by hand | `book_breakdown(status_changes, by: Transition)` |
| 56 | Time from pending to active | `retention.median_days_pending_to_active` |
| 57 | Policies per catalog plan by status | `book_breakdown(policies, by: [CatalogPlan, Standing])`, then `show(ch_)` |
| 58 | Plans for 2027; retired or retiring | `find(plan, year: 2027)` then `rows`; `find(plan, retired: retiring)` then `rows` |
| 59 | Usual commission for plan X; Supplement stand-ins | `pl_` chip, `⟦pl_x.default_commission⟧`, `⟦pl_x.default_residual⟧`; `⟦pt_x.stand_in_commission⟧` |
| 60 | Retire plan X: who is affected, who needs a task | `describe(pl_).if_retired`; `show(without_task_set)`; then `create_tasks` |
| 61 | 2026 catalog plans missing from 2027 CMS data | `find(plan, year: 2026, in_next_year: false)` then `rows(fields: [next_year])` |
| 62 | Clients on plans not offered next year | `renewal_exposure(2026)` then `show(s_)` |
| 63 | Sold outside the service area | `find(policy, cms_match: not_available)` then `show(s_, columns: [customer.name, plan_name, unmatched_reason])` |
| 64 | Is plan X sold in Hamilton County; its service area | `describe(pl_)` (cms_id) then `plan_service_area(plan_id, year)` |
| 65 | Catalog premium out of date | `describe(pl_).premium_differs_from_cms`; `find(plan, premium_differs_from_cms)` |
| 66 | Policies not linked to a catalog plan | `find(policy, linked_to_plan: false)` |
| 67 | Unconfirmed amounts or no effective date | `find(policy, amounts_unverified)`; `find(policy, missing: effective_date)` |
| 68 | Policies from the October seminar, direct or referral | `event_performance(event: e_)` (policies by EventLinkKind) |
| 69 | PDP but no MA or Supplement | `find(person, plan_category: PDP, lacks_category: MA, lacks_category: Supplement)`, withheld, then `⟦s_x.count⟧` and `show(s_)` |
| 70 | LTC interest with no LTC policy | `find(person, interest: LTC, lacks_category: LTC)` (rejected while `has_person`) |
| 71 | In-force by CMS match, SNP, plan year | `book_breakdown(policies_in_force, by: CmsMatch \| SnpType \| PlanYear)` |
| 72 | The policy Mary bought at the event, with documents | `find(policy, of: p_, from_event: e_)` then `show(s_x#1, section: documents)` |
| 73 | In-force per month by carrier over 2 years | `book_trend(policies_in_force, month, Month(2024-12), Month(2026-11), by: Carrier)` |
| 74 | Scheduled for January 1 | `find(policy, standing: scheduled, effective_in: Month(2027-01))` (forward Period) |
| 75 | Policy H1234567 | Redactor swaps it to a `pol_` chip; `describe(pol_)`, `show(pol_)` |

### 11.3 Work: tasks, activities, Today (#76 to #109)

| # | Question | Calls |
|---|---|---|
| 76 | What's overdue | `attention_summary.overdue` then `show(s_)` |
| 77 | Due today; did I finish | `find(task, due: today)` (withheld when linked) then `⟦s_x.count⟧`, `show(s_)`; `attention_summary.done_today` |
| 78 | Follow-ups in the next 7 days | `find(task, due: next_7_days, is_follow_up)` |
| 79 | Open high-priority outreach | `find(task, state: open, purpose: outreach, priority: high)`, withheld when linked, then `show(s_)` |
| 80 | About this task | `describe(t_)` (from "Ask Nura about this"); display `⟦t_x.title⟧`, `⟦t_x.customer⟧` |
| 81 | Tomorrow; this week | `find(task, due: tomorrow)`, `due: this_week`, then `show(s_)` |
| 82 | Completed last month vs the month before | `book_trend(tasks_completed, month)` then `figure_math(pct_change)` |
| 83 | On-time rate and median days late for follow-ups | `book_breakdown(tasks_on_time_rate \| median_days_late, filter: TaskPurpose follow_up, Quarter(2026, 4))`; `days_late` bins |
| 84 | Overdue by purpose and priority | `book_breakdown(tasks_open, by: [TaskPurpose, TaskPriority], filter: DueBucket overdue)` |
| 85 | Tasks from plan X, event Y or a batch; how many done | `find(task_group, source: plan)` then `rows`; `find(task, group: tg_)` then `show(s_)` |
| 86 | Who a group task left out and why | At creation: the `create_tasks` preview reasons. Later: `book_breakdown(customers, in: s_, by: ConsentWhy(channel))` on the group's source set |
| 87 | Tasks with no customer | `find(task, linked: none)` then `rows` |
| 88 | Mary's open tasks; her next follow-up | `find(task, of: p_, state: open)` then `rows`; restricted: `show(s_)`; display `⟦s_x.count⟧`, `⟦p_x.next_follow_up⟧` |
| 89 | No open task and no contact in 180 days | `find(person, open_task: none, last_contact: over_180)` |
| 90 | Who I called last month; consultations this quarter | `find(person, contacted_in{call at_, Month(2026-11)})`; `contacted_in{consultation at_, Quarter(2026, 4)}` |
| 91 | Last week's activities with notes | `find(activity, in: last_7_days)` then `show(s_, columns: [date, type, customer.name, notes])` |
| 92 | What we talked about last time | `⟦p_x.last_activity.notes⟧`; or `find(activity, of: p_, sort: newest)` then `rows(limit: 1)` |
| 93 | Calls, emails, meetings per month | `book_trend(activities, month, Ytd, by: ActivityType)` |
| 94 | Activity types, inactive, never used | `find(activity_type)` then `rows(fields: [active, used])` |
| 95 | Follow-ups from calls; share of calls with one | `find(task, source: activity, activity_type: call)`; `book_breakdown(activities_with_follow_up_rate, filter: ActivityType call)` |
| 96 | Was the follow-up from Mary's consultation done | `find(activity, of: p_, type: consultation, sort: newest)` then `rows(limit: 1)`; restricted and display: `⟦s_x#1.follow_up.state⟧` |
| 97 | Log a call with Mary and a follow-up Tuesday | `log_activity({target: p_, type: call, day: today, follow_up: {due: 2026-12-08}})` |
| 98 | Events in the next two weeks and how full | `find(event, when: next_14_days, kind: not_meeting)` then `rows(fields: [starts, registration])`; Cells via `describe(e_)`; meetings through `show(s_)` |
| 99 | What needs review; policies with no effective date | `attention_summary.review`; `find(policy, missing: effective_date)` |
| 100 | The Today book card | `book_overview(Ytd)` plus `⟦f_n.live⟧` |
| 101 | Setup checklist; reminders on | `app_status(setup)` (`customers_added`); `app_status(reminders)` |
| 102 | When I'll be reminded; reminders this week | Display `⟦t_x.reminder_at⟧`; a button to Settings › Reminders shows the week's count |
| 103 | Turning 65 or birthdays in two weeks | `find(person, birthday_within: 14)`; `turning_65(1)`; `show(s_)` |
| 104 | What I looked at recently; open the last customer; pins | `find(recent, which: recent)` and `which: pins`, count then `show(s_)`; opening a record is a button click. Never mints a handle. |
| 105 | Saved activity views; switch view | `find(saved_view, list: activities)` then `show(s_)`; switching opens the Activities page from a button |
| 106 | Tasks tied to event Y or Mary's Humana policy | `find(task, of: e_)`; `find(policy, of: p_, carrier: humana)` then `find(task, of: s_)` |
| 107 | Documents on this task or activity | `find(document, linked_to: t_ \| a_)` then `rows` (scoped) or `show(s_)` |
| 108 | Activities at events vs one-on-one | `book_breakdown(activities, by: LinkKind)` |
| 109 | Most cancelled or moved tasks; reschedules this month | Cancelled: `book_breakdown(tasks_cancelled, by: TaskPurpose)`. **Moved and reschedule counts: not answerable**; the old due dates exist only in `change` images |

### 11.4 Events, documents and scans (#110 to #148)

| # | Question | Calls |
|---|---|---|
| 110 | Events in the next two weeks or this quarter | `find(event, when: next_14_days, kind: not_meeting)`; `when: Quarter(2026, 4)` then `rows`; meetings through `show(s_)` |
| 111 | Where and when Medicare 101 is; description | `e_` chip; display `⟦e_x.date⟧`, `⟦e_x.start_time⟧`, `⟦e_x.location⟧`, `⟦e_x.description⟧` |
| 112 | Registered and seats left for Thursday | `find(event, when: this_week, weekday: thu, kind: not_meeting, sort: date)` then `rows(limit: 1)`; `describe(e_)` (registered Cell); display `⟦e_x.registered⟧`, `⟦e_x.seats_left⟧` |
| 113 | Overlapping events | `find(event, overlapping, kind: not_meeting)` then `rows(fields: [overlaps_with])`; with meetings, `show(s_)` |
| 114 | Past events still planned | `find(event, past_due)` (withheld when meetings are in the set; `⟦s_x.count⟧` and `show(s_)`) |
| 115 | Events needing review | `find(event, needs_review)` (as #114) |
| 116 | Event spend this year by cost type | `event_performance(Ytd)` (cost by CostType) |
| 117 | Best event type per dollar or per policy | `event_performance(by: EventKind)` |
| 118 | Seminar show rate last quarter | `event_performance(Quarter(2026, 3), by: EventKind)` |
| 119 | Prospects, leads, clients; overrides | `event_performance(by: AttendeeRole)` with `basis` |
| 120 | Events rated 4+; rating vs sales | `find(event, rating_min: 4, kind: not_meeting)` then `rows`; `event_performance(by: EventRating)` |
| 121 | Events still needing follow-up | `find(event, follow_up_state: open)`, `overdue` (as #114) |
| 122 | Past events with no outcome | `find(event, outcome_missing)` (as #114) |
| 123 | My notes about the October expo | Display `⟦e_x.notes⟧`, `⟦e_x.outcome.notes⟧` |
| 124 | Who attended Medicare 101, with phones | `find(attendee, of: e_)` then `show(s_, columns: [name, phone])` |
| 125 | Attendees not yet customers | `find(attendee, is_customer: false)` then `show(s_)` |
| 126 | Event-goers last month not contacted since | `find(person, attended_any_in: Month(2026-11), not_contacted_in: Month(2026-11))` |
| 127 | Has Mary been to my events | `find(event, of: p_)` then `rows`; `describe(p_).events_attended`; restricted: `show(p_, section: events)` and `⟦s_x.count⟧` |
| 128 | Policies from the expo; which count it as main | `event_performance(event: e_)`; `show(e_, section: policies)` |
| 129 | New sales from events and from referrals | `book_breakdown(new_sales, by: EventAttribution, Ytd)`; `by: EventLinkKind` |
| 130 | Attendance by month this year | `book_trend(attended, month, Ytd)` |
| 131 | Best weekday or time of day | `event_performance(by: Weekday)`, `by: DayPart` |
| 132 | Best venue | `event_performance(by: Venue)` |
| 133 | Tasks, activities, documents on this event | `describe(e_)` (linked Cells); `show(e_, section: tasks \| activities \| documents)` |
| 134 | Open Mary's SOA; every document linked to her | `show(p_, section: soa)`; `find(document, linked_to: p_)` then `rows` (sensitive categories as other); restricted: `show(s_)` and `⟦s_x.each.name⟧` |
| 135 | Documents per category or folder | `book_breakdown(documents, by: DocCategory)`; `by: Folder` (k applies; not both) |
| 136 | Unlinked or unfiled documents | `find(document, unlinked)`, `find(document, unfiled)` then `rows` when both hold, else `show(s_)` |
| 137 | Not downloaded to this device | `find(document, not_downloaded)` then `show(s_)` |
| 138 | When a document was replaced; versions | `d_` chip; `show(d_, section: versions)`; `describe(d_).versions_band` |
| 139 | Space by document type | `book_breakdown(document_bytes, by: DocType)` |
| 140 | What's in my Applications folder | `fo_` chip; `find(document, folder: fo_)` then `show(s_)` |
| 141 | Valid SOA but no signed document | `find(person, soa: covers:MA, soa_document: missing)`; any category: `find(person, soa_document: missing)` |
| 142 | Summarize this PDF | **Not answerable.** File contents never leave; `show(d_)` gives a button to the local preview |
| 143 | Scanned printouts kept as documents | `find(document, category: scanned_printout)` then `show(s_)` |
| 144 | Scan progress and records needing review | `app_status(scan)` |
| 145 | Scanned records with problems | `find(scan_record, doubt: ...)`; button to the scan screen |
| 146 | Scan found existing customers | `find(scan_record, has_twins)`; `app_status(scan).people` |
| 147 | Pages that couldn't be read | `find(scan_page, state: unclear)`, `state: unread` |
| 148 | Customers my last scan added or updated | **Not answerable after the scan finishes** (`forget()`, scan/mod.rs:498, deletes the rows). During a scan: `app_status(scan)`. Spec D5 on Q9: no `scan_run` table, so it stays not answerable. |

### 11.5 Reports and CMS (#149 to #182)

| # | Question | Calls |
|---|---|---|
| 149, 151 | Book this year; customers by status | `book_overview(Ytd)` plus `⟦f_n.live⟧` |
| 150 | Compared with last year | `book_overview` change cells; `figure_math(pct_change)` for the rest |
| 152 | 12-month trend of started, ended, in force, commission, residual | `book_trend(started \| ended \| policies_in_force \| commission \| residual, month, Last12Months)` |
| 153 | Plan mix by type, carrier, plan and standing | `book_breakdown(policies, standing, by: PlanType \| Carrier \| CatalogPlan)` |
| 154 | Policies in the Humana slice | `figure_set(f_, part: counted)` then `show(s_)` |
| 155 | Left out for no effective date; estimates | `figure_set(f_, part: undated)`, `part: estimated`, then `show(s_)` |
| 156 | Top contributors to run rate or commission | `figure_set(f_, part: counted)` then `show(s_, columns: [customer.name, plan_name, adds], sort: {column: adds, dir: desc})`; add `group: customer.name` for per-client totals |
| 157 | Funnel, direct, median days | `funnel` |
| 158 | Retention last year; cancelled vs ended | `retention(PlanYear(2025))` |
| 159 | Event with most policies; commission per dollar | `event_performance(PlanYear(2026))` |
| 160 | Export a report as PDF | `export_report_pdf`; or `email_report` |
| 161 | CSV of a set with contact columns, or policies with number and commission | `export_list({target: s_, list, columns})` |
| 162 | Mailing list for Hamilton County clients who allow mail | `find(person, county, contact_verdict{mail, allowed})` then `export_mailing(s_)` |
| 163 | Affected customers if I retire plan X; report PDF | `describe(pl_).if_retired`; `export_retirement_pdf` or `email_report(plan_retirement)` |
| 164 | Catalog plans retired, needing review, unmatched | `find(plan, retired: retired)`, `needs_review`, `cms_match: not_available`, then `rows` |
| 165 | About catalog plan X | `describe(pl_)` (policies by standing, interested, documents, area_reason); `plan_service_area` |
| 166 | Plans not in next year's CMS data | `find(plan, in_next_year: false)` then `rows(fields: [next_year])` |
| 167 | Is Mary's plan sold in her county next year | `find(policy, of: p_)` then `rows(fields: [next_year_match])`; restricted: `⟦s_x.each.next_year_match⟧` |
| 168 | Plans Mary can buy in her county | `compare_plans_for(p_)` (local card, spec §7.6); `show(p_, section: plan_options)` |
| 169 | Plans compared for Mary last time and her choice | Saved: `find(activity, of: p_, type: at_<Plan comparison>, sort: newest)` then display `⟦s_x#1.notes⟧`, the same pattern as #96 (manual comparisons from `compare::choose`, compare.rs:751, use the same type). Unsaved cards: `show(p_, section: comparisons)` |
| 170 | Plans in Hamilton County or ZIP 45202 under $50, $0 PCP, 4+ stars, by MOOP | `plans_in_area({county_fips \| z_, figure_filters, sort: moop})`. In a `has_person` conversation the ZIP is an opaque `z_` that the tool refuses; the user picks the county |
| 171 | Find 'Gold Plus' plans; plan H1234-005 | `plan_search("Gold Plus", 2026)`; `plan_details(["H1234-005"])` |
| 172 | Compare three plans | `plan_details(plan_ids[3])`; `show(plan_ids)` |
| 173 | Counties plan H1234-005 serves | `plan_service_area` |
| 174 | Star ratings in my area; too new; low performing | `star_ratings(county_fips)` |
| 175 | Clients on plans under 3.5 stars or $0 premium | `book_breakdown(policies_in_force, by: StarBand \| PremiumBand)` |
| 176 | Cheapest MAPD in Franklin County; $0 plans by type or carrier | `plans_in_area(sort: premium, limit: 1)`; `market_summary(by: plan_type \| carrier)` |
| 177 | 2026 to 2027 changes in my area | `landscape_changes(county_fips, 2026, 2027)` |
| 178 | Clients' plans going away or changing | `renewal_exposure(2026)`; `find(policy, renewal_affected_year: 2026)` then `show(s_)` |
| 179 | Plan years, release, import, PBP, counts | `data_freshness` |
| 180 | Automatic download state; pending review and losses | `data_freshness.download` |
| 181 | Counties for ZIP 45202; Ohio counties | `geo_lookup({zip})`; `geo_lookup({state: OH})` |
| 182 | In-force clients by county or state; no county | `book_breakdown(customers, filter: InForce yes, by: County \| State)` (unknown cell) |

### 11.6 System and app state (#183 to #217)

| # | Question | Calls |
|---|---|---|
| 183, 184 | Backed up; last good backup; why it failed and space needed | `app_status(backup)` |
| 185, 186 | List backups with size and check; damaged documents | `find(backup)` then `rows`; `find(backup, damaged_documents)` |
| 187 | Restore points and expiry | `app_status(snapshots)`; `find(snapshot)` then `rows` |
| 188 | Replaced vault copies | `find(replaced)` then `rows`; `app_status(storage).replaced` |
| 189 | Disk use and free space | `app_status(storage)` |
| 190 | Sync on; this device's last sync | `app_status(sync)` |
| 191 | Stuck or dropped records | `app_status(sync).has_stuck`; display `⟦app.sync.pending⟧`; `find(sync_issue)` then a button to Settings › Sync |
| 192 | A device's clock wrong | `app_status(sync).skew` |
| 193 | Devices and when each joined | `app_status(devices)`; display last_seen |
| 194 | iCloud recovery record | `app_status(security).recovery` |
| 195 | Lock timing and grace period | `app_status(security)` |
| 196 | Touch ID | `app_status(security).biometrics` |
| 197 | Next passphrase prompt | `app_status(security).passphrase`; display `⟦app.passphrase.due_on⟧` |
| 198 | Appearance and reminder settings | `app_status(appearance)`, `app_status(reminders)` |
| 199 | What's in Trash and when it purges | `find(trash)`; rows when `kind` names a kind that never links to a customer, `show(s_)` otherwise |
| 200 | Customers deleted this week | `find(trash, kind: customer, deleted: last_7_days)`, withheld, then `⟦s_x.count⟧` and `show(s_)` |
| 201 | My edits today | `find(change, when: today, source: me)`, withheld when linked, then `show(s_)` |
| 202 | What Nura changed | `find(change, source: nura)` then `show(s_)` |
| 203 | What changed on Mary's record | `find(timeline, of: p_, entry: field_changed)` then `rows`; `show(p_, section: history)` |
| 204 | When Mary's phone changed, and the old number | When: the same timeline rows and `show(p_, section: field_origins)`. **Old value: not answerable**; images are cleared at unlock (records/mod.rs:363-377) |
| 205 | What I can still undo | `find(change, undoable)` then `show(s_)` |
| 206 | Changes that were undone | `find(change, undone)` then `show(s_)` |
| 207 | Did sync merge duplicates or types | `find(sync_issue, kind: type_merged \| duplicate \| residual_duplicate \| trashed_with_owner)` |
| 208, 210 | CMS download state; loaded years and releases | `data_freshness` |
| 209 | What a pending release would drop | `data_freshness.download.pending_reviews` |
| 211 | Who in this set I can mail and why not | `book_breakdown(customers, in: s_, by: ConsentWhy(mail))`; `show(s_, columns: [name, mail_verdict])` |
| 212 | Last mailing or CSV export | **Not answerable**. Spec D5 on Q9: no `export_log` table. |
| 213 | Plan types and activity types; unused ones | `find(plan_type)`, `find(activity_type)` then `rows` |
| 214 | OpenRouter spend; yesterday's requests | `app_status(nura)`; `find(egress, when: yesterday)` then `rows` |
| 215 | Pinned customers; saved views | `find(recent, which: pins)` then `show(s_)`; `find(saved_view)` then `show(s_)` |
| 216 | Restored from iCloud or a backup; what was kept | `app_status(sync).restore`; `app_status(storage).replaced` |
| 217 | Records from a newer app version | `app_status(sync).has_unknown`; display the count with a token or a button to Settings › Sync; kept rows never |

### 11.7 Totals

- 217 questions covered.
- Wholly or partly not answerable: 7 (#3, #46, #109 moved part, #142, #148, #204 old value, #212). #148 and #212 stay not answerable because spec D5 declined the tables.
- Display only (spec D5 on Q8): #4. The model can't count missing IDs.
- Changed by the privacy rules but still answered: #29 (aggregates instead of rows), #104 and #215 (Recents give a count and a list, never a handle).

## 12. Privacy deltas and mitigations

These deltas are applied in spec revision 4.

### 12.1 What changes in the spec

| Spec | Change |
|---|---|
| §4.2 | New Coarse and Dimension fields: interest (aggregate only), ptc, ReviewField, status_set, task state, purpose, priority, due bucket and source, activity type, document type, size band, category map, event weekday, day part, venue, policy transitions, plan-match flags, scan state and doubt codes, presence-only `missing:` flags. New class `Operational`. The "`change.*`, `sync_*`, `setting.*`" row is split (§9.1). Protected-ID presence stays Local until Q8. |
| §4.3 | One snapshot rule, pinned per conversation (§5.3 item 10). Forward Periods, `WindowToDate` and day Windows. Lineage-based predicate counts, flattened complement parents, full ledger keys, small base, `person_scoped`, scoped filters, agent-own pairs, one-record counts. Person-bearing by link, or by lineage for change, Trash and sync issue. |
| §4.4 | Tokens grow to every renderable field, one-hop relations and list tokens (§3). |
| §4.5 | `origin` and set columns on `ai_handle`; new prefixes (§2.2); `p_` still only from the user. "No tool returns a `p_`" holds. `has_person` is set by any single-customer handle. |
| §4.6 | Rule 2 also swaps policy numbers to `pol_` and catalog plan, plan type, activity type, carrier label, venue, event, folder, document and batch task names to `pl_`, `pt_`, `at_`, `ca_`, `vn_`, `e_`, `fo_`, `d_` chips. New rule 2b (`FreeTextIndex` and copy provenance). ZIPs become `z_` handles, opaque in a person conversation. |
| §4.7 | `ai_render_token` outside `src/ai/`, with `ai_never_imports_the_renderer`; `src/ai/figures.rs` for figures and source chips. `merge::pairs_for_ai` and `reminders::next_for` outside `src/ai/`. Replay drops area, age, SNP and plan results when a person arrives. |
| §4.8 | VaultIndex adds catalog plan names, plan type names, activity type names, carrier labels, venue strings, event names, folder and document names, batch task titles and device names. |
| §7.1 | "The model can never list people" becomes "The model never gets book-wide person rows". `person_brief` becomes `describe(p_)`; `find_people` becomes `find`. |

### 12.2 Risks and mitigations

| Risk | Mitigation |
|---|---|
| Linking rows across calls by a stable handle (county set × 85+ set × LTC set) | No book-wide person rows. Row refs are per call. A release-policy test intersects two `rows()` results and expects no shared refs. |
| Rows as microdata inside a set that passed k | Person rows exist only for one person the user introduced. Book-wide questions go to `book_breakdown(in: s_)`, where every value is a Cell. |
| Counts through tasks, changes, Trash or task groups that dodge k | Person-bearing by link (§5.2). Task-group counts and `figure_set.count` are Cells. Withheld propagates to derived sets and groups. Canary: a 4-person ZIP set, then `create_tasks`, then `find(task, group)` must not return 4. |
| `rows()` status or row count revealing a withheld count | Withheld sets always return `suppressed` with a fixed shape and timing. No `sampled` flag. |
| Stacking filters through `of:` and handle filters | Lineage counts toward the limit; flattened complement; small handle filters withheld. |
| Recents turning browsed people into handles | `find(recent)` never mints; Nura navigation passes `no_visit`. |
| Tool-minted handles gaining user privileges | `origin` column; `describe(p_)` and scoped rows only for `origin: user`. |
| Folders and document names as pseudonyms | Folders are person-bearing; Folder × DocCategory banned; names in VaultIndex and the redactor. |
| Health inference from LTC, SNP-only carriers, document categories, allowance changes | LTC as Other, SNP-only carriers as other_carrier, sensitive categories as other per handle; collapsed-only change rows dropped; scan-sourced policy changes dropped. |
| Model-chosen ZIP enumeration | `zip` takes only a `z_` from the user's text, refused while `has_person`, always withheld. |
| Exact order leaking dates | Bucket then random order for person-bearing rows, with one exact case. Agent-own rows use exact order; they carry no person data. |
| Status side channels (no SOA, in Trash) | `unavailable` for every miss; `show()` always `shown`; envelope canary. |
| Rendered values or notes pasted back as egress | Copy provenance and `FreeTextIndex` (rule 2b). Synced tables store `show()` specs only. |
| Joins out of one client's scope (`find(event, of: p_)` then `find(person, of:)` then a breakdown) | `person_scoped` inherited by every derived set; breakdowns and `figure_set` on it suppressed (§5.3 item 7a). |
| Zero cells over a tiny base pinning one person's county, age band or SNP | Small base: scopes and handles linking 1 to 10 customers withhold the set; breakdowns over a base under 11 send every cell as `{lt: 11}` (§5.3 item 12). |
| Filters inside one client's scope probing plan, dates or LTC | Scoped filters must map to a Coarse field, otherwise withheld (§5.3 item 11). |
| Exact agent-own counts subtracted from released totals | Agent-own pairs in the ledger (§5.3 item 13). |
| Live counts in `app_status` differenced day to day | `customers_added` as a bool; queue and reminder totals display-only; customer counts on the Monday snapshot (§9). |
| Day-over-day differencing of person-linked work | Monday snapshot for person-linked counts; day windows withheld on them. |
| Injected `show()` of the whole book or a sensitive page | Inline rendering; a click to leave the chat; columns limited while untrusted text is in context. |
| Tokens in actions writing Local data into tasks, drafts or notifications | Tokens rejected in action strings; kind labels outside the chat. |
| Wider display surface across devices | Same allowlist on every device; values are never stored, only re-rendered from each device's vault. |

### 12.3 Redactor rule 2b

Spec §4.6 rule 2b has two parts.

- **`FreeTextIndex`.** Built in memory at unlock and dropped at lock: every normalized 8-word shingle of the vault's free text (notes, `current_coverage`, reasons, titles, descriptions, attendee notes, document and folder names). A message that shares any shingle is blocked with no override: "This looks like text from your notes. Nura doesn't send notes." It works in every conversation and after a restart.
- **Copy provenance.** A rendered span copied from the chat carries a pasteboard marker (§3.4 item 6). Pasting marked text into the composer swaps it back to its token when it came from an identifier field (name, phone, email, address, member ID, policy number), and blocks it when it came from a free-text field.

What remains: a note retyped in other words, or a fragment shorter than 8 words typed by hand. The consent dialog and spec §15 say so.

### 12.4 Remaining risk

- A row of Coarse buckets for one user-introduced person still describes that person to the provider under a random handle. That is Q2's question, extended by Q10.
- Across conversations, someone holding the API key could still compare released cells (spec §4.3 threat model). Unchanged.
- Display tokens show more on screen than before. Screen sharing and shoulder surfing are outside the boundary; the click-to-leave rule limits surprise pages.

## 13. Owner decisions raised

Spec §3 D5 records the owner's answers to Q3 to Q6, Q8, Q9 and Q11 to Q13. Q1, Q2, Q7 and Q10 stay open in spec §16. This file raises no others.

The SOA expiry question is decided, not open: a Scope of Appointment is valid 12 months from its date (42 CFR 422.2264(c)(3)), so SOA buckets are `valid`, `expiring_30_days`, `expired`, `date_unknown` and `none`.
