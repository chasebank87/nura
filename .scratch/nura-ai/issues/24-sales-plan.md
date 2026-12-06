# Sales plan: playbooks, contact gate and approval

Status: needs-triage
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
