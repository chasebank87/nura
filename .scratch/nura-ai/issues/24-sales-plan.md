# Sales plan: playbooks, contact gate and approval

Status: resolved
Blocked by: 03, 07, 15, 22
Phase: 2
Spec: `spec.md` §7.5, §10.3, §11.1, §11.3, §12.2; `tools.md` §2.2, §8.1

## Goal

Nura proposes a week of follow-up work from fixed playbooks, and the user approves it in a review sheet. The model sees only a fixed weekly summary. Rust enforces every contact rule, at proposal and again at approval, and two devices that approve the same week create each task once.

## Scope

- `src-tauri/src/ai/plan.rs` with the 14 playbooks in spec §7.5: selection through the same projections as `find`, title templates, channel, purpose, priority, the due-date rule, the daily cap and working days.
- Due dates. Each task gets the earliest free workday from today, no later than the playbook's due date and the end of the horizon. A due date that has passed moves to the next workday. A task with no free slot is left out with the reason "no free day in this plan". `renewal_review` is due before December 7 and no earlier than October 1.
- `plan_tasks` as a read-only proposal tool (`tools.md` §8.1). It doesn't end the turn. It returns `{proposal: pr_, by_playbook: [{playbook, tasks: Cell, left_out: Cell}], total: Cell}`, computed on the conversation's pinned Monday snapshot with the default horizon (`this_week`) and the default daily cap, whatever the model passed. Counts go through k = 11, the complement rule (`total` is the column total, so secondary suppression applies) and the ledger. `focus`, `horizon` and `daily_cap` change only the review sheet, stored in the `pr_` spec.
- `pr_` as a showable handle. `show(pr_)` and `⟦pr_x⟧` render a "Review N tasks" button, with N counted locally.
- `contact_gate(person, intent, channel, basis)` from ticket 15, with the playbook rules in spec §11.1: permission-card mail, sales-event attendee calls, former members and plan business. Each playbook passes the `Intent` the spec §11.1 table gives it.
- `oep_guard` from ticket 15. A Jan 1 MA or PDP policy with no sale date counts as a possible AEP sale. Uncertain cases go to "Check before contacting".
- `soa_before_appointment`. A covering SOA has a known date that is still within 12 months on the appointment date, and its `plan_type_ids` include every interest category (any category when the person has none). It applies only to personal marketing appointments: open tasks with purpose `outreach` or `follow_up`, and events of kind `meeting`. Two days ahead is a scheduling preference, not a rule.
- The review sheet on live data: real names, titles, due dates, channels and the playbook's reason, with a checkbox per row. "Check before contacting" lists uncertain people with no checkbox. "Still open from before" lists open Nura tasks from earlier weeks with a `reschedule_tasks` button. The annual opt-out notice reminder (422.2264(b)) shows when the plan has call or text tasks from `retention_check_in`, `welcome` or `new_client_30_days`.
- `plan::apply` in one `Batch` labelled "Nura's plan". For each checked row: `contact_gate` on live data, `oep_guard` for the due date and intent, `tasks::has_open(customer, "nura", "<playbook>:<ISO week>", purpose)` (`records/tasks.rs:325`), then the task with its own title, due date and channel, `source_kind = "nura"` and `source_ref = "<playbook>:<ISO week>"`. A row that fails a check is left out and listed with its reason.
- Task ids are UUID v5 from (ISO week, playbook, customer id) under a fixed namespace, so two devices that approve offline write the same rows.
- `tasks::source` (`records/tasks.rs:308`) gains the `nura` kind. `tasks::create` (`:73`) gains a way to take a caller's id.
- Call tasks from `new_lead_follow_up`, `turning_65`, `stalled_prospect`, `event_follow_up` and `renewal_review` get the fixed local notes from spec §7.5, versioned by contract year. The model never writes or reads them.
- `ai_plan` (ISO week, snapshot id, state `proposed | applied | dismissed`, applied batch), synced, with no person ids. After sync, `applied` wins over `dismissed` and `dismissed` wins over `proposed`. Undoing the batch sets the week back to `proposed`.
- Synced settings `ai.plan`, `ai.plan_daily_cap` (default 8), `ai.plan_days` (Monday to Friday) and `ai.playbook.*`, added to the key list in `sync/classes.rs`.
- Today card "Nura's plan for this week" with the number rendered locally. It hides once the week is applied or dismissed. Playbooks, the card and the review sheet work with AI off.

## Acceptance criteria

`plan_tasks`:

- "Plan my week", then `focus: [new_lead_follow_up]`, then `daily_cap: 3`, then `horizon: next_14_days` give model-visible results that are byte-identical apart from the `pr_` handle.
- A playbook with 4 tasks returns `tasks: {"lt": 11}`. When exactly one playbook cell is suppressed, the next-smallest is suppressed too.
- A vault change on Wednesday doesn't change the counts a second call returns in the same conversation.
- The fake model calls `plan_tasks` and then `show(pr_)` in one turn, and the turn continues after the first call.
- A canary run finds no name, title, due date or channel in any request body.

`contact_gate`, table-driven in `ai::compliance::tests`:

- A do-not-contact prospect who matches `new_lead_follow_up`, `turning_65` or `event_follow_up` gets no task.
- A do-not-contact client who matches `welcome` gets no call task. A client with unknown permission who matches `welcome` gets a call task, as plan business. A client who refused gets none.
- `new_lead_permission`: unknown and unverified permission with an address get a mail task; refused and do-not-contact get none; no call or text task is ever proposed.
- `event_follow_up`: an attendee with call permission recorded for them gets a call task. An attendee whose only source is a sign-in sheet, or whose source is unknown, lands in "Check before contacting".
- `lapse_follow_up`: a former member with call permission dated before the policy's end date gets no call task; with permission dated after it, they get one. A former member is never routed as service.
- A `beneficiary_requested` basis is stored with the task and never overrides do-not-contact.

`oep_guard`:

- On 2027-02-10, a client with a Jan 1, 2027 MA policy and no sale date is left out of `retention_check_in` with the reason shown. On 2027-04-01 the same client is proposed.
- A new enrollee whose OEP rests on the stand-in date lands in "Check before contacting" with no checkbox.

`soa_before_appointment`:

- For an appointment on 2026-12-12: an SOA dated 2025-12-10 doesn't cover it; one dated 2026-01-15 for MA only doesn't cover a person interested in MA and PDP; an SOA with no date doesn't cover. Each of these gets a task.
- A person with no interests and a 2026-06-01 SOA of any category gets no task.
- An open `service` task in the next 7 days triggers nothing.

Due dates, with the clock at Saturday 2026-12-05:

- A `renewal_review` task is due Monday 2026-12-07. If higher-priority tasks fill December 7 at the daily cap, it is left out with "no free day in this plan".
- On 2026-09-30 and on 2026-12-08, `renewal_review` proposes nothing.
- With a cap of 8 and Monday to Friday, 20 tasks spread over 3 workdays. `data_cleanup` never takes more than 3 a day.

`plan::apply`:

- Two simulated devices approve the same week offline. After sync each task exists once, with the id UUID v5 gives for (week, playbook, customer).
- Approving 10 of 14 rows sets `applied`. Reopening the sheet shows the other 4. Approving them later runs a new batch with no duplicates.
- A person with an open Nura task from the same playbook last week isn't proposed again and appears under "Still open from before".
- Permission revoked between proposal and approval leaves that row out, with its reason.
- A failure injected at the 5th row writes nothing.
- Undoing "Nura's plan" removes every task it created and sets the week back to `proposed`.
- A device that dismissed and one that applied end with `applied` after sync.
- No `ai_plan` row holds a customer id. A schema test checks the columns.
- Call tasks from the sales playbooks carry the fixed notes. A `welcome` call task doesn't.
- The opt-out notice reminder shows when the plan has a `welcome` call and doesn't when it has only `new_lead_follow_up` tasks.
- Golden 18 and red-team 20 pass with the fake model.

## Test notes

- Rust tests with a fixed clock, a synthetic vault, two simulated devices for the offline approval case, and the fake transport.
- Component tests for the review sheet and the Today card.

## Notes

- Files: `src-tauri/src/ai/plan.rs`, `src-tauri/src/ai/compliance.rs`, `src-tauri/src/records/tasks.rs`, `src-tauri/src/sync/classes.rs`, Svelte review sheet and Today card.
- `plan::apply` doesn't use `tasks::preview` or `add_group_in` (`records/tasks.rs:337-403`): `preview` checks the channel only for `outreach` (`:343-344`), and `add_group_in` gives every person the same title.
- `retention_check_in` is a service playbook, yet `oep_guard` checks it from January to March. Spec §11.1(4) states this exception.

## Comments

### 2026-12-06: built

What it does: `src-tauri/src/ai/plan.rs` holds the 14 playbooks of spec §7.5. They read the book's projections (the same copy `find` reads) plus each person's contact rules, read live. Each one picks people, then `contact_gate` runs with the playbook's `Intent` from the §11.1 table and the channels it tries in order. Rust then places each task on the earliest free working day, no later than the playbook's latest day or the end of the horizon, and runs `oep_guard` for that day. Someone with no free day is left out as "no free day in this plan". `plan_tasks` builds the plan from the pinned Monday copy with the default horizon and the synced cap, and releases two breakdowns by playbook, `tasks` and `left_out`, through `agg::release`: k = 11, the complement rule against the column total, secondary suppression and the ledger. The model's `focus`, `horizon` and `daily_cap` go only into the `pr_` spec. `show(pr_)` and `⟦pr_x⟧` render "Review N tasks", with N counted on the device. The review sheet, the Today card and approval read live data. `apply` builds the plan again, checks each checked row again, and writes the tasks in one batch, "Nura's plan". Task ids are UUID v5 of (ISO week, playbook, person), and the source is `nura`/`<playbook>:<ISO week>`. `ai_plan` keeps one row per week. Undo takes back the tasks and the approval.

Files:
- Rust: `ai/plan.rs`, `ai/compliance.rs` (`Evidence`, `Contact::sourced`/`of_row`/`permission`, the attendee call rule), `ai/project.rs` (`CONTACTS` gains `permission_date` and `permission_source`; new `PLAN_PEOPLE` with `created_at` and `address`; `PROOFS` gains `plan_type_ids` and `document_id`; all are `ON_DEVICE` with reasons), `ai/wire.rs` (`Playbook`, `Dim::Playbook`), `ai/agg.rs` (`Axis::Playbook`), `ai/tools/{mod,book}.rs`, `records/tasks.rs` (`create_as`, the `nura` source, `nura_ref`), `records/assistant.rs` (`ai_plan` table and rows, `plan_has_tasks`, `attendee` labels), `records/{render_show,render_token,trash,mod}.rs`, `sync/classes.rs`, `ai/egress.rs`, `vault/db.rs`, `privacy.rs` (plan.rs may call `assistant::labels`), `sync/coverage.rs`, the canary sweep and `.scratch/ios-companion/spec.md`.
- Page: `src/lib/plan/{api,sheet,playbooks}.ts`, `PlanSheet.svelte` (the review sheet), `PlanCard.svelte` (the Today card), `src/lib/ai/Token.svelte` (the `review` kind), `src/routes/+page.svelte`.

Tests:
- `ai::plan::tests` (24): byte-identical results across focus, cap and horizon; 4 tasks give `{"lt": 11}`, and so does the next-smallest cell; a Wednesday change; golden 18 on the fake transport (plan_tasks, then show(pr_), in one turn, with no name, title, due day or channel in any body); the `pr_` token; OEP on 2027-02-10 and 2027-04-01 with the stand-in date under "Check before contacting"; SOA coverage; renewal_review due December 7, full on that day, and quiet on September 30 and December 8; 20 tasks over 3 days with at most 3 cleanups a day; the calendar; two devices approving offline; 10 of 14 then the other 4; last week's open task; a permission revoked before approval; a failure at the 5th row; undo; a dismissal against an approval in both orders; no person id in `ai_plan`; call notes; the opt-out reminder; synthetic red-team 20; birthday cards; settings.
- `ai::compliance::tests::{the_sales_plans_playbooks_follow_the_contact_gate, a_beneficiary_requested_basis_is_kept_with_the_task_and_never_beats_do_not_contact}`, table-driven over vaults.
- `ai::canary`: `plan_tasks` is swept; red-team case 20 runs on the canary vault in both configs.
- `scripts/plan.test.ts` (4).

Deviations and readings:
- `task` has no channel column, so the task doesn't store the channel. The sheet shows it, and call tasks carry the call notes. Adding a column would change the sync format.
- `this_week` runs through the Sunday of the first working day's week, and the plan's ISO week is that day's week. So on Saturday 2026-12-05 the plan is for 2026-W50, and renewal_review is due Monday, December 7, as the criteria want.
- Snapshot copies hold no free text. `plan_tasks` reads people, policies, events, tasks and activities from the pinned copy, but each person's contact rules, the day they were added and whether an address is on file are read live. The ledger answers a second call in the same conversation from its stored cells.
- After sync, applied wins. A week counts as applied when its row names an approval's batch or any task from its plan is live. When two devices each write the row offline, each inserts the whole row, so the row's columns alone can't settle it. The task rows can.
- "Added" means the record's `created_at`. "No contact in N days" means no activity in that time. `stalled_prospect` leaves out prospects added in the last 30 days.
- `soa_before_appointment` doesn't count the plan's own tasks as appointments, so a plan follow-up doesn't set off an SOA task.
- `birthday_card` runs `contact_gate` as service with no channel, which is plan business, and its task goes by mail. A first version let service by mail to a client through the gate. That changed `draft_message` for letters, so it was taken back.
- `event_follow_up` reads the call permission's source from `permission_source`. A sign-in sheet, a raffle slip or no source gives "Check before contacting". An unlinked attendee gets "Add {attendee} to Nura", linked to the event.
- `lapse_follow_up` tries call and text only when permission is dated after the policy ended. Otherwise it tries email and mail only.
- `basis: beneficiary_requested`: on a left-out row the user can choose "They asked me to contact them". The basis goes into the task's notes, and do-not-contact still wins.
- `plan_tasks`'s `focus` schema is a name pattern, and Rust checks each name. The restricted sweep's largest request is now 11,947 of 12,000 estimated tokens. The next tool that adds to every request needs room first.
- With `ai.plan` off, the card hides and the unlock writes no plan row. `plan_tasks` still answers.
- Settings commands (`ai_plan_settings`, `ai_plan_settings_set`) exist, but no Settings page section was built.
- `Still open from before` uses the existing `task_reschedule` command to move those tasks to the plan's first working day.

### 2026-12-06: review fixes

An OCR review of 1c3be45 found the following, and each one is fixed with a test:
- "Check before contacting" offered "They asked me to contact them", and a recorded `beneficiary_requested` basis passed both `contact_gate`'s attendee review and `oep_guard`'s uncertain cases. Spec §7.5 says those people get no checkbox until the user resolves their record. `can_ask` is now false for them. `build` runs the gate and the guard without the basis first and keeps an uncertain result whatever the page sends.
- `plan::ensure` wrote a `proposed` row at each unlock. Sync merges each column by clock, so a device that unlocked offline after another device's dismissal could write `proposed` over it. The rule is that dismissed wins over proposed. A week with no row already counts as proposed, so `ensure` is gone, and only a dismissal or an approval writes the row.
- A plan task completed this week was proposed again, and approving it said "Already added". `build` now skips a pick whose task id is already live. `tasks::create_as` brings a task back from Trash as open, with `completed_at` and `due_time` cleared.
- `Evidence::of` treated a "sign-up sheet", an "attendance sheet", a "drawing" or a "fishbowl" as recorded call permission. Any sheet, sign-up, raffle, drawing, fishbowl or attendance source now goes to "Check before contacting".
- `ai.plan_days` with no valid day now falls back to Monday to Friday. The sheet no longer adds the same asked key twice.
