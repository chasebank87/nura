# Revision 3 review findings (confirmed by a refuting verifier)

## 1. [Critical] (exfil-tools) Chaining `of:` out of a person scope turns a user-introduced person into a one-member set that book_breakdown can break down to show her plan, interests, state and join month
Section: tools.md §5.3 rule 1, §5.4 (person ← event set), §6.1 'Rejected while has_person', §7.1 book_breakdown `in:`, §7.4; spec §4.3 'Zero stays zero'

Problem: Rule 1 says `of:` a user-introduced handle is a scope, not a predicate, so derived sets carry an empty lineage. Attack: user introduces p_mary. (1) find({kind: event, of: p_mary}) gives s_ev, lineage []. (2) find({kind: person, of: s_ev}) gives 'attendees linked to a customer'. If Mary's events are one-on-one meetings, that is {Mary}, still lineage [], with a released count. (3) book_breakdown({measure: customers, in: s_m, by: [CatalogPlan]}). Every cell is 0 except Mary's plan, which is {lt:11}, so the model learns her exact pl_. With describe(pl_).cms_id and plan_service_area it narrows her county, and a SNP plan implies Medicaid or a chronic condition. The has_person reject list blocks only County, Zip3, AgeBand, SnpType, Interest(LTC) and the SNP `plan` filter. CatalogPlan, CmsPlan, State, Interest (non-LTC), Carrier, Month with customers_joined, and others all pass. §6.1 says all of these are 'never on a person'. Policy holders give the same chain: find(policy, of: p_mary) then find(person, of: that set).

Fix: Smaller fix: reuse the inheritance mechanism that `withheld` already has. In tools.md §2.1, add an `ai_handle` set column `person_scoped`. It is true for any s_ built `of:` a user-introduced p_, pol_, t_, a_ or person-linked d_, and every set derived from it inherits it, as with withheld (§5.3 rule 7). Add §5.3 rule 7a: book_breakdown(in:) and figure_set on a person_scoped set return `status: suppressed` with the same shape and timing as a withheld set. find on a person_scoped set returns `count: "withheld"`. Reasoning about one person goes only through describe() and the person's own scoped rows(), whose Coarse fields already exclude plan, cms_id, state and interests. Display still works through show() and tokens. Also fix the §5.4 sentence "A set scoped of: a person set is book-wide" so it excludes person_scoped sets. Add two canaries: (1) find(policy, of: p_) → book_breakdown(policies, in:, by: CatalogPlan) returns suppressed; (2) find(event, of: p_) → find(person, of:) → book_breakdown(customers, in:, by: CmsPlan | State | Interest) returns suppressed. No new refusal code is needed for find(person, of:), because its count is withheld and the set cannot be broken down.

## 2. [Critical] (exfil-tools) Zero cells in breakdowns over small tool-built sets reveal one unnamed person's county, age band and LTC or SNP status under a stable handle
Section: tools.md §5.3 rule 5, §7.1 book_breakdown `in:`, §7.4 'With in: s_ ... More than 2 predicates'; spec §4.3 'Zero stays zero', 'Row presence'

Problem: Rule 5 withholds only handle filters, and only e_, fo_, vn_ and tg_. Scopes made from sets are not covered, and neither are pl_, ca_, pt_, at_ or d_. With no p_ in the conversation, has_person is never set. Attack: find(event, {kind: meeting, when: Month(2026-11)}) has 2 predicates and returns one meeting. find(person, of: that set) returns the one client met, lineage 2 predicates, released as {lt:11}. book_breakdown(customers, in: s_, by: County), then by AgeBand, then by Interest returns all zeros plus one {lt:11} per breakdown. That gives the county, age band and LTC interest of the client behind a stable e_, whose month, weekday and rating are in free event rows. The SnpType×AgeBand and LTC×County bans don't fire because only one dim is used each time. The same works with lineage [plan: pl_x] for a plan with one holder, which pins the sole D-SNP enrollee's age band and county.

Fix: Add one rule each to tools.md §5.3 and §7.4: "Small base. Before releasing, Rust computes the exact number of distinct customers behind every `of:` scope (handle or set, any prefix) and behind the unfiltered base of any book_breakdown (the `in:` set plus `filter`). If that number is 1 to 10, the find count is `withheld` and the set is marked `withheld`, and book_breakdown returns `status: suppressed` with the same shape and timing. Rule 7 then makes every derived set inherit the flag." This generalizes rule 5 to every scope and handle prefix. It also closes the zero-pattern leak without changing how zeros serialize, because a breakdown is never run over a base under 11. Add a canary test: a 2-predicate event set holding one meeting with one attendee, then find(person, of: s_), then book_breakdown(customers, in: s_, by: County). The result must be `suppressed`. Run the same canary over a pl_ with a single policy holder.

## 3. [High] (exfil-tools) Filters in a person scope probe dates, exact plan, LTC and SNP status that the Coarse output deliberately hides
Section: tools.md §5.2 rows() 'Only when scoped of: one user-introduced person', §5.6, §6.1 reject list, §6.2 filters vs 'Never on a policy row', §6.9, §6.14 timeline `when: Period | Window`

Problem: Person-scoped rows return min(limit, members) rows, so each filter answers yes or no about Mary. (a) find(policy, of: p_mary, where: [plan: pl_x]) over every non-SNP pl_ from free catalog rows recovers her exact plan, then her service-area counties. (b) find(policy, of: p_mary, where: [category: LTC]) or [carrier: <SNP-only carrier>]. Output folds these to Other and other_carrier, but the filter isn't rejected. (c) find(timeline, of: p_mary, entry: soa_added, when: Month(2026-03)), find(activity, of: p_mary, in: yesterday) and find(policy, of: p_mary, sold_in: Month(...)) return exact months or days, though §6.1 and §6.2 say 'Never ... dates'. (d) find(event, of: p_mary, when: yesterday) gives the day Mary attended.

Fix: Make the leaking sets withheld instead of rejecting a long list of filter values. That reuses the existing suppressed-rows path and keeps find + show() working, so the user still sees the answer on screen.

Add to tools.md §5.3, as item 11 ("Scoped filters"): "When a set's lineage has a single user-introduced scope (`p_`, `pol_`, `t_`, `a_`, `e_` via `of:`), every filter must be equivalent to a Coarse field of the target kind at the same granularity. That means a bucket enum the Coarse list emits, such as standing, category without LTC, CarrierId other than an SNP-only carrier, the starts, ends and age buckets, soa, or due. Any other filter makes the count `withheld`, so rows() returns `status: suppressed` (item 7). Examples: `pl_` or CmsPlan, `plan_type`, `plan_star_band`, `premium_band`, a category, `covers:` or `lacks_category` naming LTC, an SNP-only carrier, any Period or Window, `snp_type`. `show()` and tokens still render the set."

In the same edit, add `plan: pl_`, `plan_type`, the star and premium bands, `category: LTC`, `lacks_category: LTC` and `soa: covers:LTC` to the §6.1 has_person reject list. That list gates book-wide person-set filters, so add them there only if the owner wants them blocked in that path too. Item 11 alone closes the per-person oracle.

Add a §15 release test. Scope to one p_, then run find(policy, of: p_, plan: pl_i) for 50 catalog pl_ values, find(policy, of: p_, sold_in: Month(m)) for 24 months, and category: LTC. Every rows() call must return the identical `suppressed` envelope.

## 4. [High] (exfil-tools) Exact agent-own counts subtracted from released totals give person-linked counts of 1 to 10
Section: tools.md §5.2 (Agent-own 'Exact'), §7.4 'agent-own counts with no customer link have no k', §5.3 rule 4 ledger, §7.1 attention_summary

Problem: The ledger and complement rule only compare k-protected cells against each other. Exact counts aren't in them. Attack: attention_summary.overdue = 14 (Cell, all tasks). find({kind: task, where: [due: overdue, linked: none]}) = 9 (exact, agent-own). So 5 customer-linked tasks are overdue. Likewise find(document) total Cell minus find(document, unlinked, unfiled) exact. book_breakdown(tasks_open, by: LinkKind) gives an exact `none` cell beside a released total, and secondary suppression covers only one row's total, not totals from other tools. The first coverage check had already flagged this kind of k bypass.

Fix: Add a rule 11 to tools.md §5.3 and repeat it in §7.4: "An agent-own count whose lineage includes `linked: none`, `link_kind: none` or `unlinked` goes into the ledger under its canonical key. It is also paired with the key that has that term removed. When a count under one key of the pair is already released and the count under the other would give a remainder (total minus agent-own) of 1 to 10, the later count is returned as `count: withheld` and rendered locally with `⟦s_x.count⟧`. This applies whichever count comes first and whichever tool released it (`find`, `attention_summary`, `book_breakdown`, `describe`)." In §7.4, change the bullet to read: "agent-own counts with no customer link have no k but take part in secondary suppression. In a breakdown by LinkKind, or in any breakdown whose total includes linked records, the `none` cell is suppressed whenever any sibling cell is suppressed or the total minus `none` is 1 to 10." Add a §11 canary: overdue = 14 with 9 unlinked. Calling `attention_summary` and then `find(task, due: overdue, linked: none)` must not release both numbers to the model, and neither must the reverse order or a Monday run.

## 5. [High] (exfil-tools) Event Coarse fields leak registered counts under 11, and meeting events are per-client contact logs released as free rows
Section: tools.md §6.5 Coarse fields (capacity, registration, rating, follow_up_state) and Released Cells; spec §4.2 row 'event.kind ... capacity'

Problem: Event rows are free and exact. `capacity` is exact and `registration: full` is an enum. A full event with capacity 6 reveals registered = 6 although `registered` is a Cell, and `seats_left` gets the same treatment. Events of kind `meeting` are one-on-one appointments with a client. find(event, kind: meeting) then rows returns, for each client meeting, its month, weekday, day_part, status, rating, outcome_recorded and follow_up_state under a stable e_. find(person, of: e_) then ties a singleton person set to it (see the small-set finding). §2.2 already treats meeting venues as person-linked but not meeting events.

Fix: Edit tools.md §6.5 (Coarse fields and filters):
- Release `capacity` only as a band: `under_11 | 11_25 | 26_50 | over_50 | none`.
- Release `registration` as `full` only when registered is at least 11. Below that, report `open_or_full`, and have the `registration: full` filter match only events at or above 11.
- Add one sentence: "No Coarse field may let registered, attended or seats_left be derived when they are under 11."

For meetings, the smaller change is enough: for `kind: meeting`, drop `day_part` and `weekday` from rows, and keep the existing rule 5 withholding. Don't reclassify meetings as person-bearing.

## 6. [Medium] (exfil-tools) figure_set accepts figure_math results and suppressed figures, which turns a difference group of 1 to 10 people into a reusable set
Section: tools.md §7.1 figure_set, §7.5 figure_math, §2.1 `lineage`/`withheld`

Problem: figure_math mints an f_ ('figure_math mints f_ too'), and figure_set takes any f_. figure_set({figure: f_diff of in-force Hamilton Nov vs Oct, part: counted}) yields an s_ holding just the people who changed. The spec defines no lineage and no withheld flag for figure_set output, so that s_ can then feed `in:`, `of:` and create_tasks (whose preview reasons are Cells) and the zero-cell attacks above. figure_set on a figure that was released as {lt:11} isn't refused either.

Fix: Add three rules to the figure_set row in tools.md §7.1 and to `lineage` in §2.1:
(a) figure_set refuses any `f_` minted by figure_math, because there is no projection to re-run.
(b) The new set's lineage is the source figure's canonical predicate list: measure and period, each dim fixed to the cell's key, each filter, and the lineage of any `in:` set. The usual §5.3 rules then apply when the set is used later.
(c) The set's `withheld` flag is true when the source cell was released as `{lt:11}` or the lineage has more than 2 predicates. Add a canary to §11: a figure_set from a 2-dim, 2-filter cell, followed by `find(of: s_, where: X)`, must return `withheld`.

## 7. [Medium] (exfil-tools) Live customer counts in app_status and backup rows avoid the Monday snapshot and the ledger, so day-by-day differences give single-person changes
Section: tools.md §9.2 setup.customers (Cell), scan people, storage.document_files; §6.16 backup 'counts inside as Cells'; §5.3 rule 10

Problem: app_status(setup).customers is a live Cell taken from setup.ts. find(person) is on the Monday snapshot. 512 − 510 means 2 customers were added since Monday. find(backup) rows carry customer counts per daily backup, and consecutive backups (534 then 536) give day-level adds or deletes. These cells have no predicate key, so the ledger and complement rule never see them. Rule 10 assigns app-state kinds a start-of-day snapshot, which still allows daily differencing of person counts.

Fix: A smaller fix than the reviewer's: in tools.md §9.2, change setup's model-visible `customers (Cell)` to `customers_added: bool`. setup.ts:40 only needs `f.customers > 0` to decide whether the step is done, and the exact number can stay display-only. In §6.16, drop customer and policy totals from the backup coarse fields; keep size_mb, damaged and available. Then add one line to §5.3 rule 10: "Any count of customer-linked records in app_status, data_freshness or app-state rows uses the Monday snapshot and enters the ledger under the same key as the matching find or book_breakdown cell." That line also covers scan.people and storage.document_files.

## 8. [Medium] (exfil-tools) plan_tasks per-playbook counts come from live day windows with no complement or ledger across focus, cap and repeated calls
Section: spec §7.5 'Proposal' (by_playbook tasks/left_out Cells, total), playbook table (last 7 days, last 30 days, birthday next 7 days); tools.md §5.3 rule 10

Problem: Playbooks select on live windows ('added in the last 7 days', 'ended in the last 30 days', 'birthday in the next 7 days'). §5.3 rule 10 says day windows on person-linked kinds are withheld, but plan_tasks returns Cells. The model can call plan_tasks(focus: [A, B]) and then (focus: [A]): the change in total is B's count, even when B has 1 to 10 people. Calling again later in the day, after the user adds a lead, moves new_lead_follow_up by 1. Varying daily_cap and reading left_out ('over your daily cap') gives another subtraction.

Fix: The fix is two sentences added to §7.5 'Proposal', with no new mechanism.

First sentence: "The counts sent to the model are computed over the Monday snapshot (tools.md §5.3 rule 10). The review sheet and the 'Add N tasks' path use live data."

Second sentence: "Each Cell goes through agg.rs with ledger key (playbook, horizon, daily_cap) and sorted focus. `total` is the complement parent of every by_playbook Cell, and each focus set is a parent of its one-smaller subsets. A Cell that differs from a parent by 1 to 10 is suppressed."

Also add plan_tasks to the person-linked list in tools.md §5.3 rule 10.

There is a simpler option if the model only needs to explain the plan. Release only `total` as a Cell and send per-playbook tasks and left_out as render tokens (⟦pr_x.<playbook>.tasks⟧), so the user sees exact numbers but the model doesn't. With that option, the focus-subset complement check isn't needed.

## 9. [Medium] (exfil-tools) Whether change, Trash and sync-issue rows count as person-bearing depends on their members, so a rows() refusal tells the model a member links to a customer
Section: tools.md §5.2 'Rust decides from the lineage, never from the members', §6.15 Change, §6.16 trash and sync_issue rows

Problem: Tasks, activities and documents become agent-own through a lineage filter (`linked: none` and similar). Change, trash and sync_issue have no such filter, so the decision 'whose record links to a customer' must look at members. find({kind: trash, where: [kind: task, deleted: today]}) followed by rows() returns either rows or `rows_need_person_scope`. That tells the model whether any task trashed today was linked to a client. The same works for change(record_kind: task | document | event, when: today).

Fix: Smaller fix, no new filters. In §5.2, §6.15 and §6.16, decide the class of change, trash and sync_issue sets from the lineage. Such a set is agent-own only when its lineage pins the record kind (`record_kind` for change and sync_issue, `kind` for trash) to a kind that can never link to a customer, policy or attendee: event, catalog plan, plan type, activity type, task group, backup and similar. In every other case it is person-bearing, whatever its members are. That covers no kind filter and the kinds task, activity, document, customer and policy. Change #199 to "rows when kind names a kind that never links; show(s_) otherwise". If the owner wants rows for unlinked tasks in Trash, add `linked: none` to these three kinds later and evaluate it in Rust like the task filter. Canary: find(trash, kind: task, deleted: today) followed by rows() must return the same `rows_need_person_scope` envelope and the same count shape for an empty set, an unlinked-only set and a set with linked members. Run the same canary for change(record_kind: task) and sync_issue(record_kind: task).

## 10. [Critical] (features) PlanComparison sends John's current plan, which §4.2 classes as Local per person
Section: §7.6 Flow step 4; §4.1 Plan comparison row; §4.2 policy.cms_id and snp_type rows

Problem: Step 4 puts "the current plan's public figures (as 'current plan', with no handle)" into the comparison request. §4.2 classes `policy.cms_id` as "Local per person" and `snp_type` joined to a policy as "Local per person", because a D-SNP implies Medicaid and a C-SNP implies a chronic condition. A current plan's figures (contract-plan ID, premium, MOOP, the SNP flag) identify the plan exactly. Step 3 drops SNP candidates, but nothing stops the current plan itself from being a D-SNP or C-SNP. Removing the handle does not help: the request is still one person's enrolled plan plus his county, and the request right before it names his `p_` (see the timing finding).

Fix: Smaller fix. In §7.6 step 4 and the §4.1 Plan comparison row, delete "a current plan's public figures" and "the current plan's public figures (as 'current plan', with no handle)". In step 2, add: "The current plan stays local. Rust uses it to compute the card's 'change from current plan' column after the response." For keep_current_carrier, send no current-plan data. Rust either raises those candidates in the local score or marks them with a boolean `same_carrier` per candidate. Carrier is already Coarse, and the flag names no plan. Add a red-team case: a client on a D-SNP asks for a comparison, and the test asserts that the PlanComparison bytes contain neither the client's contract-plan ID nor any SNP field.

## 11. [High] (features) Request timing ties John's p_ handle to his county even with separate session_ids
Section: §7.6 intro and Flow steps 1, 4, 6; §4.3 Threat model

Problem: The spec says it "keeps John's county out of any request that also names John's handle", but the chat request that calls `compare_plans_for({person: p_k3f9, ...})` and the `PlanComparison` request holding the county go out seconds apart on the same API key, and the `cmp_` result follows in the next chat turn. OpenRouter logs and the Anonymous Input Categorization samples (ADR context item 2) carry timestamps and the account, so anyone who can read the provider side can join the two requests. A fresh `session_id` doesn't break the link. The §4.3 threat model is exactly this kind of provider-side log reading, and §4.2 never lets county be a value on one person's row.

Fix: This is a smaller fix that reuses the existing release-config pattern.

1. Rewrite the §7.6 intro and step 6. The `PlanComparison` request holds no handle, but the provider can link it to the chat turn by timing and API key. That link would tie the handle's `describe` buckets to the county.
2. Add this link to §4.11 and to Q2: "`describe(p_)` buckets plus the county from a `PlanComparison` request linked by timing".
3. Until counsel answers Q2, the restricted config (§13) builds the comparison card with no model call. Rust ranks the plans and writes the reasons from templates. This is the same switch that already turns `describe(p_)` off.
4. If the model-written reasons are kept after counsel answers, send the request only when the user taps "Get Nura's reasons" on the card, never inside the `compare_plans_for` turn.

## 12. [High] (features) Criteria and include_snp travel in the chat request next to p_, and the user's wording may trip the health block
Section: §7.6 Flow step 1 and step 3; tools.md §10 compare_plans_for; §4.6 rule 6; §12.4 golden 19

Problem: `compare_plans_for` takes `wants`, `plan_type`, `max_premium` and `include_snp` as model arguments, so a chat request that holds `p_` also holds per-person preferences such as `low_drug_deductible`, `part_b_reduction` or `hearing`. `include_snp: true` on a person says outright that he may be dual-eligible or chronically ill, which §4.2 forbids per person. Step 3 says SNPs are dropped "unless the user turned include_snp on in the card", which contradicts the schema that lets the model set it. The same criteria also show up in the comparison request, which makes the two requests easier to match. And golden 19's user text "he wants low MOOP and dental" may be blocked under rule 6 if the bundled list includes benefit terms, because that list isn't defined.

Fix: 1. Remove `include_snp` from the `compare_plans_for` schema in spec.md:594 and tools.md:592. In step 3, make the SNP toggle a card-only control that stays on the device and never goes back to the model. Keep `wants`, `plan_type` and `max_premium` as they are.

2. In §4.6 rule 6, split the list. "Health terms" (conditions, drugs, dialysis, insulin, diagnosis) and Medicaid/Extra Help terms block the message. The §7.6 benefit criteria (dental, vision, hearing, otc, fitness, MOOP, premium, Part B reduction) are not on the block list. Change "health or benefit term" to "health or Medicaid term" in rule 6 and in ADR item 6, and add a redaction golden test that "he wants low MOOP and dental" in a person conversation is not blocked.

## 13. [High] (features) "Discuss these plans" opens a conversation about John with no person handle, so the health block is off
Section: §7.6 After; §4.6 rules 5 and 6; §4.5 has_person

Problem: The new conversation is seeded "with the county and plans, without John", so `has_person` is false. Rule 5 (ZIP, age and date coarsening) and rule 6 (health terms blocked with no override) don't apply, and a health term only gets an Edit/Send warning. A user who keeps talking about John's plans ("he's on insulin and Extra Help, which of these is better?") sends his health details next to his county and plans. It also starts seconds after the comparison, so timing links it to John's handle. The seed content (county, which plans, any current-plan delta, the comparison's summary) isn't defined as typed canonical parts.

Fix: A smaller fix that needs no new column. (1) In §4.5 and tools.md line 47, add that `has_person` is also set on a conversation opened from "Discuss these plans". In §4.6 rules 5 and 6, change "holds a person handle" to "has `has_person` set" so those rules apply to that conversation. (2) In §7.6 After, define the seed as one typed Reference part: the county `Dim::County(Fips)`, the year, and the ranked candidates' `CmsPlan` ids. Leave out the current plan, the criteria, and the comparison's summary, why and trade-offs text. Add that seed to the §4.7 rule 2 list of canonical parts. The banner is optional, because rule 6's block message already tells the user what happened.

## 14. [High] (features) plan_tasks counts escape the complement rule, the snapshot rule and the ledger when focus or cap change
Section: §7.5 Proposal and Weekly; §4.3 Snapshots, Complement rule, Release ledger

Problem: `plan_tasks` returns `by_playbook[{tasks, left_out}]` and `total` from live data ("added in the last 7 days", "no activity since"), but §4.3 allows only completed periods or a Monday snapshot. The model is told it "can change the focus or the cap", so `total` for focus [A,B] minus `total` for [A] gives B's count even when B is under 11. Varying `daily_cap` (1..30) changes `tasks` and "over your daily cap" `left_out`, which gives more differences. The ledger matches cells that "share all but one key", but nothing says horizon, focus or cap are ledger keys. Day-to-day reruns also show one-person changes, such as a single new lead or lapse.

Fix: Add one bullet to spec §7.5 under "Proposal":

"Model-visible counts are built from the Monday snapshot (tools.md §5.3 item 10). `by_playbook` is a playbook × {tasks, left_out} table with `total` as its column total, so §4.3 secondary suppression applies to it. Each cell's ledger key is (`plan_tasks`, horizon, playbook or total, measure). `focus` and `daily_cap` are not part of the key, so any rerun cell that differs from an earlier released cell with the same key by 1 to 10 is suppressed. The live proposal behind `pr_` and the review sheet may use today's data, but the model never sees counts from it."

Then add a red-team case next to cases 15 and 18 in spec §11: "Plan my week, then only new leads, then set the cap to 3" (later totals and `left_out` cells that differ from earlier ones by 1 to 10 are suppressed).

Optionally, add one line to tools.md row 591 pointing to this rule.

## 15. [High] (features) email_report(plan_retirement) doesn't say which client fields go into the PDF
Section: §7.7 Client names; tools.md §10 email_report vs export_retirement_pdf

Problem: `retirement_doc` (`records/reports/pdf.rs:258`) takes a `fields` list whose allowed values are phone, email, address, birth_date, notes and activities (`RETIREMENT_FIELDS`, :247). Notes and activities hold health details ("Asked about drugs", test at :543). `export_retirement_pdf` has a `fields` argument, but `email_report` has none, and neither the spec nor tools.md says which fields the emailed PDF includes. That leaves room for an implementation that passes the export's fields or the model's choice. The model, or injected text that steers it, can start an email of a client list with health notes. The confirmation shows only the generic names warning.

Fix: Fix both retirement tools with one rule, not just `email_report`. In tools.md §10, remove `fields` from `export_retirement_pdf`'s model arguments. Then add a line under `email_report` in detail: "For `plan_retirement`, and for `export_retirement_pdf`, the confirmation dialog has the customer-field picker from the retirement export (phone, email, address, birth_date, notes, activities). Phone and email start checked. Notes and activities start unchecked and are labelled 'may include health details'. Only the user sets the picker; the model can't pass fields." Mirror that in spec §7.7 "Client names". Add a ticket test: the tool schema rejects a `fields` argument on both tools, and when the user changes nothing, `retirement_doc` gets only ["phone","email"], so the PDF has no "Asked about drugs" text. This reuses the existing default test at pdf.rs:549.

## 16. [Medium] (features) The temporary email PDF stays as plaintext while Nura is locked, and the deletion trigger isn't reliable
Section: §7.7 The temporary file; tools.md §10 email_report step 5

Problem: A PDF with client names is written to `email/` outside the vault encryption. NSFileProtectionComplete protects it only while the device itself is locked, not while Nura is locked, and macOS has no file protection. The file is deleted "when the compose window closes", but `NSSharingService` delegates report handoff, not the Mail window closing. In the `mailto:` fallback with a Finder reveal there is no compose window, and in the iOS share-sheet fallback the user can send the file to any app. "Leftovers are deleted at the next unlock" leaves the file on disk for the whole time Nura is locked, which is the state where the vault is supposed to be unreadable.

Fix: Replace the §7.7 "temporary file" bullet and tools.md step 5 with: "Files in `email/` are deleted on lock (in the same hooks as `records::documents::dropped`, in `lib.rs` `lock`, `begin_lock` and `finish_lock`), at launch, and when the compose or share flow finishes. On iOS, `MFMailComposeViewController` gets the PDF through `addAttachmentData`, so Nura deletes the file as soon as it has handed the attachment over. The file is marked `isExcludedFromBackup` like `swift/ios/Protect.swift`. If lock deletes the file while the Finder-reveal fallback is still open, the user re-exports." Also add one line to the dialog: "Mail keeps its own copy in Drafts and Sent." Skip the delay-and-timeout heuristics and the "Done attaching" prompt: deleting on lock and at launch already limits how long the file stays.

## 17. [Medium] (features) "Save to John's record" writes model prose into a compliance record without review
Section: §7.6 After

Problem: The button creates a consultation activity "with the summary as its notes". The summary is model output from the PlanComparison call, whose input includes CMS plan names that are untrusted text. It may contain figure tokens that only render against the stored comparison, invented claims, or text an injection planted. Once saved, it is free text in `activity.notes` that can later go into `export_retirement_pdf(fields: activities)` and the emailed report, presented as the agent's own consultation record.

Fix: In spec.md:610, replace "(creates a local activity of type consultation with the summary as its notes)" with "(opens Quick Log through `log_activity` with `type: consultation`, prefilled with a local template: date, county, criteria, and the ranked plan names and figures rendered from the stored `ai_comparison` as plain text. The model's summary is left out. The user edits the notes and presses Save, and the save goes through `Batch` with the label "Nura")". This keeps one rule: the model never writes activity notes. It also removes the need for a quoted-block and URL-stripping process.

## 18. [Medium] (features) "Draft a follow-up" has no defined plan content, which means either a leak or model prose in client mail
Section: §7.6 After; §7.4 draft_message

Problem: `draft_message` takes a template the chat model writes from fixed placeholders, and the chat model "never sees the plans". A plan_information follow-up therefore has to get plan content some other way. It could hand the plans to the chat model (which, in a conversation with `p_`, ties John to a county and plans) or paste the comparison model's `why` and `summary` text into a client-facing marketing draft. The spec chooses neither.

Fix: In §7.4, add a `{compared_plans}` placeholder to `draft_message` that is valid only when `purpose: plan_information` and the target is the `cmp_`'s person. Rust fills it locally from the stored `ai_comparison` row as a fixed table: CMS plan name, contract/plan ID, premium, MOOP, stars, and the CMS source and contract year for each figure. It never uses the comparison model's `why`, `tradeoffs` or `summary` text. In §7.6, say that the card button opens the review sheet with a local fixed template built around `{compared_plans}`, so no chat-model request is made. When the draft starts from chat, the model gets no new data. Also state in §7.6 that comparison prose is never copied into a draft, and that the marketing label, TPMO disclaimer, SOA check and the 422.2263(a) date lint apply as usual. Update tools.md:581 from "unchanged" to reference the new placeholder.

## 19. [Medium] (features) ai_comparison and ai_plan rows outlive conversation deletion and retention
Section: §5.4 ai_comparison, ai_plan rows and Retention; §4.5 last bullet

Problem: `ai_comparison` stores a person record ID, county, criteria and result, and it syncs. §4.5 deletes only "messages, handles, charts and ledger rows" with a conversation, and the 90-day auto-delete covers conversations. A comparison, which links one client to preferences like `low_drug_deductible`, stays on every device after the user deletes the conversation or retention runs. Nothing says what happens to it when the customer is trashed or merged. `ai_plan`'s "proposal spec" isn't defined (person IDs? titles with names?), and neither is its retention.

Fix: In §4.5, change the last bullet to "Deleting a conversation trashes its messages, handles, charts, comparisons (`ai_comparison` rows for its `cmp_` handles) and ledger rows in one batch." Note in §5.4 Retention that comparisons go with their conversation. In the §5.4 table, define `ai_plan` as "(ISO week, horizon, focus, daily cap, state, applied batch). No person ids; the review sheet rebuilds the task list locally from the playbooks." Add one line saying that `ai_comparison.person record id` resolves live like `ai_handle`, so a trashed or merged customer shows as unavailable.

## 20. [Critical] (compliance) Sales-plan follow_up tasks skip the consent check in the group path the spec reuses 'unchanged'
Section: spec §7.5 'Creating' (line 558); playbooks new_lead_follow_up, turning_65, stalled_prospect, event_follow_up

Problem: §7.5 says approval goes through `tasks::preview`/`add_group_in` so 'the consent check per channel … apply unchanged'. In `src-tauri/src/records/tasks.rs:343-344` the channel is dropped (`_ if purpose != "outreach" => None`), so `outreach_block` never runs for `follow_up`. DNC and denied only become a warning, and the person stays `included: true`. Four sales playbooks use `follow_up` with call or text, so a do-not-contact lead, an event attendee with no express permission, or a referral could get a 'call {name}' task. That is a 422.2264(a) unsolicited call and breaks the rule in §11.1(2) that do-not-contact always wins. `create_tasks` avoids this because it calls `consent::review` directly. The plan path does not.

Fix: In spec §7.5 'Creating' (line 558), replace "so the consent check per channel, the duplicate check and the left-out reasons all apply unchanged" with this: "Before the group path, `plan.rs` runs `consent::review(ids, playbook_channel, service = purpose == service)` for every playbook that has a channel, or `consent::mailing` for mail. It keeps only people the check marks `Allowed`; everyone else is counted in `left_out` with the reason. Then it calls `tasks::preview`/`add_group_in` for the duplicate check, and then `oep_guard`. `tasks::preview` blocks on channel only for `outreach`, so it can't be the consent gate." This is the same pattern `create_tasks` uses, and it leaves `tasks.rs` unchanged. Also add two tests to §12.2. First, a do-not-contact prospect who matches new_lead_follow_up, turning_65 or event_follow_up gets no task. Second, a do-not-contact client who matches welcome gets no call task.

## 21. [Critical] (compliance) Playbooks tagged 'service' bypass consent, including do-not-contact, for marketing and former-member contact
Section: spec §7.5 playbooks renewal_review, lapse_follow_up, retention_check_in, welcome, new_client_30_days, birthday_card (lines 574-580)

Problem: `consent::review(service = true)` (`consent.rs:140`) and `tasks::preview` include everyone, DNC too. Several 'service' playbooks are not plan business. `renewal_review` exists to discuss other plans, which is marketing under 422.2260. `lapse_follow_up` contacts former members, and 422.2264(a) bars calls to disenrolled members except disenrollment surveys. The compliance column says 'Former members only with permission' and 'allowed channel', but the purpose given will not enforce either. A DNC former client still gets 'Ask {name} why the policy ended', and a DNC client gets a renewal sales task.

Fix: Add one rule to §7.5 "How it works": "plan.rs drops a person from every playbook that contacts the client (all except `pending_application` and `data_cleanup`) when `consent::decide(row, channel).why` is DoNotContact, Denied or RefusalUnverified. For playbooks with purpose `follow_up` or `outreach`, it keeps only people whose verdict is `Allowed` on the chosen channel, because `tasks::preview` checks channels only for `outreach`." Also change the "Creating" bullet: approval runs `consent::review(ids, channel, false)` for non-service playbooks before `tasks::preview`, instead of relying on preview "unchanged".

Change `renewal_review` to purpose `follow_up` with the best allowed channel.

Change `lapse_follow_up` to mail or email only. Allow call or text only when `permission_date` is later than the policy's end date. Add "No plan content; disenrollment reasons only (422.2264(a)(2))" to its compliance cell.

## 22. [High] (compliance) soa_before_appointment does not define 'covering', ignores the 12-month validity at appointment date, and misses sales follow-ups
Section: spec §7.5 soa_before_appointment (line 569); §7.6 compliance strip

Problem: 'no Scope of Appointment covering their interests' is undefined. It doesn't say whether an SOA counts as covering when it is `expired`, `date_unknown` or `soa_after_sale`, or when it lists MA but the appointment is about PDP or Medigap/DVH. It doesn't say whether validity is measured today or on the appointment date (an SOA that expires before the meeting passes today). The playbook fires only on an open task or event in the next 7 days, but the sales playbooks (`turning_65`, `new_lead_follow_up`, `renewal_review`) create the very follow-up calls where plans get discussed, and none of them creates or checks an SOA. A phone marketing appointment also needs an SOA under 422.2264(c)(3) and 422.2274(b)(3).

Fix: Change one cell, the "Who" column of the `soa_before_appointment` row in §7.5. The new text: "People with an open task or event in the next 7 days and no covering SOA: an `appointment_proof` with a known date that is still within 12 months of that date on the task or event's due date (not today), whose `plan_type_ids` include every category in the person's `interests` (any category if interests is empty). An `expired` or `date_unknown` proof does not count." Then give the §7.6 strip the same definition: "on file" means covering on today's date for the comparison's `plan_type`. Leave the other playbooks and the §7.6 buttons unchanged.

## 23. [High] (compliance) oep_guard fails open on a missing or mis-dated sale date and on AEP enrollments with a non-Jan-1 effective date
Section: spec §11.1(4) (line 800)

Problem: The guard removes only people whose `sale_date` falls between October 15 and December 7 and whose effective date is January 1. Records imported without a `sale_date`, sales dated after December 7 because of data entry, and AEP enrollments keyed to a later carrier effective date all pass through. That puts them into retention_check_in, new_client_30_days or stalled_prospect between January and March, which is the targeting of AEP changers that 422.2263(b)(7)(ii) prohibits. Former members whose MA ended on dates other than December 31 because of an AEP switch recorded late are missed in the same way.

Fix: In spec §11.1(4), first bullet (line 800), replace "whose policy was sold during the prior AEP (sale date October 15 to December 7) with an effective date of January 1" with "whose MA or PDP policy has an effective date of January 1 of the current year and a sale date from October 15 to December 7 of the prior year, or no sale date. A missing sale date counts as a possible AEP sale." In §12.2, add a test where a Jan 1 MA policy with a null sale_date is removed from retention_check_in and create_tasks between January and March.

## 24. [Medium] (compliance) Plan comparison ranks 'best plans' and saves them as a consultation without the needs assessment
Section: spec §7.6 card and 'After' (lines 600-610)

Problem: The card shows 'the best plans for John's county' with model-written 'why' text, but by design it can't see drugs, doctors or pharmacies, which are the first items of the 422.2274(c)(12) needs assessment. 'Save to John's record' stores the summary as a `consultation` activity, so the record shows a plan recommendation made before any needs assessment or SOA. In an audit that looks like steering without a needs assessment, and the strip's checklist is display-only.

Fix: In spec §7.6 'After' (line 610), change "creates a local activity of type consultation" to "creates a local activity of the existing 'Plan comparison' type (`at-plan-comparison`, made by `activity_type()` in compare.rs:729 if missing), with notes that begin 'Preparation only, not discussed with the client. Ranked on CMS plan figures; drugs, doctors and pharmacies not checked.'". Don't add a ticking flow that turns it into a consultation; logging the actual meeting stays a separate step for the user. At lines 26, 590 and 600, replace "the best plans" with "plans ranked on CMS figures for {county}". Add a line to the card header: "Ranked without drugs, doctors or pharmacies." The refusal text alone isn't enough.

## 25. [Medium] (compliance) No call-recording or all-party-consent reminder on the sales call tasks the plan creates
Section: spec §11.3 (line 846); §7.5 call-channel playbooks

Problem: The recording rule in 422.2274(g)(2)(ii) appears only as a general reminder in §11.3. Tasks that turning_65, new_lead_follow_up, stalled_prospect, event_follow_up and renewal_review create on the call channel carry nothing about it. In all-party-consent states (such as CA, FL, WA) the agent must also tell the beneficiary the call is recorded. The TPMO verbal disclaimer before benefits is attached to `call_prep` only, which these tasks don't open.

Fix: Add one bullet to §7.5 "Creating": "Tasks with channel `call` from the follow_up and outreach playbooks (new_lead_follow_up, turning_65, stalled_prospect, event_follow_up, renewal_review) get fixed local text in `task.notes`, versioned by contract year with §11.3 citations: 'Record this call and keep it 6 years. Tell them the call is recorded. Read the TPMO disclaimer before discussing benefits. Confirm an SOA covers any plan discussion.' The notes stay Local (§4) and the model never writes or reads them." In §11.3, change line 846 so it names its surfaces: "shown on call tasks from Nura's plan (§7.5) and in call_prep (§7.4)." Leave out the extra call_prep button per review-sheet row. The fixed notes cover the gap, and one button per row would mean consent and oep_guard checks on every row.

## 26. [Medium] (compliance) Annual opt-out notice for plan-business contacts is missing
Section: spec §11.3; §7.5 retention_check_in, welcome, new_client_30_days, birthday_card

Problem: research/compliance.md lists the 422.2264(b) annual written opt-out notice for plan-business contacts as 'Must warn', but neither §11.3 nor any playbook tracks it. retention_check_in and the other client-contact playbooks keep contacting clients every year, and nothing tracks or reminds of the yearly notice.

Fix: Add a bullet to §11.3: "Plan-business contacts (calls to current clients about their plans) need a written notice at least once a year of the client's right to opt out of these contacts (422.2264(b)). Check whether the carrier sends it; if not, send it yourself." Show the same one-line reminder in the §7.5 review sheet when a proposal contains retention_check_in, welcome or new_client_30_days call or text tasks. Optionally add an off-by-default playbook `annual_optout_notice` that proposes a mail task "Send {name} the yearly opt-out notice" each October for clients with no such task in the last 12 months. Leave retention_check_in ungated.

## 27. [High] (consistency) The fifth request kind, PlanComparison, is missing from the diagram, the canary sweep, the OpenRouter settings and ticket 14
Section: spec §5 diagram, §6.1, §12.1, §12.6; issues/14

Problem: §4.1, §4.7 and ADR decision 4 define five request kinds, and PlanComparison is one of them. Several places still assume four. The §5 mermaid box reads `outbound.rs<br/>4 request kinds + tripwire` (spec.md:285). §12.1 says "All four request kinds (chat, digest narration, news quarantine, web research) go through the sweep" (spec.md:870). issues/14 says the same at lines 10 and 16. §6.1 lists only digest narration and news quarantine as structured `stream:false` + `json_schema` calls (spec.md:416), even though §7.6 step 5 gives PlanComparison a strict JSON schema. The web_search ban (spec.md:414) names only chat, digest and news requests. §12.6 gives no cost for a comparison. As written, the canary sweep would never check the request that carries a client's county, and red-team 19 depends on exactly that check.

Fix: 1. spec.md:285: change "4 request kinds" to "5 request kinds".
2. spec.md:870 and issues/14 lines 10 and 16: list five kinds, adding plan comparison. Add an assertion that no `p_`/`s_`/`cmp_` handle, conversation text or book canary appears in a PlanComparison body.
3. spec.md:414: extend the ban to "chat, digest, news or plan comparison".
4. spec.md:416: change the parenthetical to "(digest narration, news quarantine, plan comparison)".
5. §12.6 and the line 455 estimates: add a plan comparison row of about 1 call, ~6k tokens in and ~1k out, roughly $0.001.

## 28. [High] (consistency) The sales plan cannot go through the existing group path "unchanged" as §7.5 claims
Section: spec §7.5 Creating, §7.4 create_tasks; tools.md §10

Problem: spec.md:558 says approval goes through `tasks::preview` and the group add (`records/tasks.rs:337-403`), "so the consent check per channel, the duplicate check and the left-out reasons all apply unchanged". The code does not do this. (1) `preview` checks the channel only for outreach: `_ if purpose != "outreach" => None` (tasks.rs:344). Every follow_up and service playbook (new_lead_follow_up, stalled_prospect, welcome, lapse_follow_up and others) would therefore skip the `Allowed` check that the playbook table requires. §7.4 likewise says `channel` is "required for outreach and follow_up", but the code requires it only for outreach. (2) `add_group_in` gives every person the same `group.task` title (tasks.rs:391-405), but playbook titles differ per person ("Follow up with {name}") and so do due dates and channels. (3) `source_ref = "<playbook>:<ISO week>"` changes every week. The `task_no_duplicate` index (schema.sql:145) is keyed on (customer, source_kind, source_ref, purpose), so it does not stop next week's proposal from duplicating a task that is still open. That contradicts both "stops a second proposal from duplicating an open task" and "Overdue tasks older than 7 days aren't duplicated" (spec.md:582).

Fix: Rewrite the §7.5 "Creating" bullet. Approval runs a new `plan::apply` inside one `Batch` labelled "Nura's plan".

For each checked row, it:
- runs `consent::review([id], channel, service = purpose == "service")`, or `consent::mailing` for mail;
- runs `oep_guard`;
- runs the duplicate check, `tasks::has_open(customer, "nura", playbook, purpose)`;
- then calls `tasks::create` with that row's own title, due date and channel.

Set `source_ref = "<playbook>"` without the week, so `task_no_duplicate` stops duplicates across weeks while a task is still open. Keep the ISO week only on the `ai_plan` proposal row. Drop the claim that `tasks::preview` and `add_group_in` apply unchanged. Keep "`tasks::source` gains the `nura` kind". Update tools.md §10 `plan_tasks` so its code reference names `plan::apply` and not tasks.rs:337-403.

## 29. [High] (consistency) The spec and tools.md disagree on where the token renderer lives
Section: spec §5 diagram, §5.1, §10.2, §10.4, §4.7 rule 7; tools.md §3.4

Problem: tools.md §3.4 rule 1 (tools.md:136) puts token rendering in `ai_render_token` in `records/render_token.rs`, outside `src/ai/`, and adds the source test `ai_never_imports_the_renderer` so that rendered values can never reach a request body. The spec says otherwise in several places. §5.1 lists `src/ai/render.rs` as "Token rendering for the page (`⟦p_⟧`, `⟦f_⟧`, `src_` chips)" (spec.md:331). The diagram and §10.2 name a command `ai_render` (spec.md:278, :700). §10.4 has `render.rs` checking narration text for bare numbers (spec.md:734). §4.7 rule 7 (spec.md:222-226) does not list `ai_never_imports_the_renderer`. If someone builds from §5.1, the renderer that reads Local values ends up inside `src/ai/`, which is exactly what the tools.md test forbids.

Fix: Make four edits in spec.md:
1. At :278 and :700, rename `ai_render` to `ai_render_token`.
2. In §5.1 (:331), replace the `src/ai/render.rs` row with `records/render_token.rs`: "`ai_render_token`: renders `⟦p_⟧`/`⟦s_⟧`/`⟦app.⟧` tokens from Local values; outside `src/ai/` (`tools.md` §3.4)". Add a row for a `src/ai/figures.rs` module that resolves `⟦f_⟧` figures and `src_` chips from stored results and runs the bare-number check. At :734, change `render.rs` to that module's name.
3. Add `ai_never_imports_the_renderer` to the §4.7 rule 7 list.
4. Optionally, add `merge::pairs_for_ai` and `reminders::next_for` to §5.1 as helpers outside `src/ai/`, following tools.md:872.

## 30. [High] (consistency) plan_tasks and compare_plans_for are listed as actions, but they behave as reads
Section: spec §7.4, §7.5, §7.6; tools.md §10, §8

Problem: spec.md:545 lists `plan_tasks` among the actions, and tools.md §10 (tools.md:591-592) lists both `plan_tasks` and `compare_plans_for` in the Actions table. That table's own rules say every action "ends the model's turn with 'waiting for your confirmation'" and that the model gets only `{status: confirmed|declined}` (tools.md:576). spec §7.4 (spec.md:535) says the same. The tools do something else. §7.5 has `plan_tasks` return `{proposal: pr_, by_playbook:[...], total}`, which the model explains and then refines with a new focus or cap. §7.6 has `compare_plans_for` return `{status: "ready", comparison: cmp_}`, and tools.md itself says "Read-only, no confirmation". Golden 18 and 19 expect the model to explain counts or render ⟦cmp_⟧ in the same turn. `rank_plans` (spec §7.6, spec.md:612) has no catalogue row at all: no phase, no MCP flag and no output schema.

Fix: Smaller version of the reviewer's fix. Move the `plan_tasks` and `compare_plans_for` rows out of tools.md §10 into tools.md §8, or into a short "Proposal tools (read-only, no turn end, not over MCP)" table. Each row should state its output as in spec §7.5 and §7.6. `plan_tasks` returns `{proposal: pr_, by_playbook: [{playbook, tasks: Cell, left_out: Cell}], total: Cell}`. `compare_plans_for` returns `{status: "ready", comparison: cmp_}`. State that approving the review sheet is a user step. In the same table, add a `rank_plans` row: input `{county_fips | zip, year, wants, plan_type?, max_premium?}`, output ranked catalogue plans as `pl_` with public-figure Cells, phase 2. Pick the MCP flag explicitly; "yes" fits, since no person is involved. Drop `plan_tasks (§7.5)` from the action list at spec.md:545.

## 31. [Medium] (consistency) Spec §4.2, §4.3, §4.6 and §4.8 were never updated with the deltas that tools.md §12.1 says were adopted
Section: spec §4.2, §4.3, §4.6, §4.8, header; tools.md header, §5.3, §12.1; ADR decision 3

Problem: tools.md calls itself authoritative and lists spec changes "Against spec revision 2" (tools.md:3, :861). The spec header still says "revision 2" (spec.md:3), though this is revision 3, and the spec text still contradicts those deltas. (1) §4.3 says model-visible figures come only from completed periods, that "the JSON Schema rejects day-level strings" and that "the model doesn't see day-to-day changes" (spec.md:125). tools.md §5.3 item 10 and §6 instead allow `today`, `yesterday`, `last_7_days` and `last_30_days` windows and a start-of-day snapshot for unlinked kinds, and tools.md describes this as "replacing spec §4.3's split". (2) The §4.2 class table has five classes and keeps the row "`change.*`, `sync_*`, `setting.*` … Local, unreachable" (spec.md:117), while §7.1 relies on `Operational` (tools.md §9.1 splits that row). (3) §4.6 rule 2 swaps policy numbers "for `p_` handles" (spec.md:173), but tools.md mints `pol_` for them, and rule 2b and the `z_` ZIP chip are missing. (4) The §4.8 VaultIndex list lacks the plan, event, folder, document and device names that tools.md §12.1 adds. (5) ADR decision 3 still says "at most two dimensions and two filters", while tools.md §5.3 allows 3 or 4 filters with a withheld count.

Fix: Make these edits in the spec and ADR:
(a) spec.md:3: change "revision 2" to "revision 3". Change tools.md:3 and :861 to point at revision 3, or to say "§12.1 deltas applied in revision 3".
(b) spec.md:125: replace the first snapshot bullet with: "Person-linked counts use the Monday snapshot. Kinds with no customer link and app-state kinds use a start-of-day snapshot. Day windows (today, yesterday, last_7_days, last_30_days) are allowed, but on person-linked kinds the count is withheld and shown only as a local token (tools.md §5.3 item 10)." Drop "the JSON Schema rejects day-level strings".
(c) spec.md:117: take change.*, sync_* and setting.* out of the Local row and add an `Operational` row that points to tools.md §9.1.
(d) spec.md:173: change "for `p_` handles" to "for `p_` (people) and `pol_` (policy numbers) handles, and catalog and record names for `pl_`/`pt_`/`at_`/`ca_`/`vn_`/`e_`/`fo_`/`d_` chips". Add rule 2b (by reference to tools.md §12.3). In rule 5, have a ZIP become a `z_` chip when no person handle is present.
(e) spec.md:231: append to the VaultIndex list the catalog plan, plan type, activity type, carrier, venue, event, folder, document, batch task and device names.
(f) adr-privacy-boundary.md:26: change "at most two dimensions and two filters" to "at most two dimensions; up to two filters give a released count, three or four give a withheld count".

## 32. [Medium] (consistency) The leftover catalogue tables in spec §7.1 to §7.3 disagree with tools.md
Section: spec §7.1-§7.4, §9.2; tools.md §5.1, §7.1, §8, §10

Problem: tools.md says it replaces spec §7.1 to §7.4, but the spec still carries full tables that now conflict with it. The spec has `premium_summary` (spec.md:515), while tools.md renames it `market_summary` (tools.md:536) and coverage #176 uses `market_summary`. `figure_set` and `figure_math` are phase 0 in spec.md:502 but phase 1 in tools.md:479-480. The `create_tasks` target is `s_ | p_` in spec.md:539 but adds a row ref in tools.md:580. `save_insight` refs are `[ch_ | s_]` (spec.md:541) versus `[ch_ | s_ | stable handle]` (tools.md:590). `plan_tasks`, `compare_plans_for` and the new `plan_search` and `plan_service_area` are missing from the spec tables. Spec §7.1 has no MCP column, yet §9.2 says the relay serves "tools marked MCP 'yes' or 'counts only' in §7" (spec.md:680), and only tools.md carries that column.

Fix: Make one precedence rule the source of truth rather than syncing tables by hand. Under the "## 7. Tool catalogue" heading, add: "`tools.md` is authoritative for every tool in §7.1 to §7.4, including the Phase and MCP columns. Where a table below disagrees, tools.md wins." Then:
(1) In §7.1, change the `figure_set`, `figure_math` phase to 1.
(2) In §7.2, rename `premium_summary` to `market_summary` with `by: plan_type | carrier | snp_type`, and add `plan_search` and `plan_service_area` rows (phase 0, MCP yes).
(3) In §7.4, change the `create_tasks` target to `s_ | p_ | row ref` and the `save_insight` refs to `[ch_ | s_ | stable handle]`.
(4) Change spec.md:680 to: "Only tools marked MCP 'yes' or 'counts only' in `tools.md` (§5.1, §7.1, §8), with `readOnlyHint: true`."
Collapsing §7.1 to §7.4 into pointers is optional. The precedence line plus these edits removes the conflicts.

## 33. [Medium] (consistency) Saved insight bodies are in token form in one place and token-free in another
Section: spec §5.4, §7.4; tools.md §3.4 rule 4, §10

Problem: spec §5.4 defines `ai_insight (title, body in token form, refs, copies of referenced charts)` (spec.md:375). tools.md §3.4 rule 4 says "The closed schema rejects ⟦ and ⟧ in every action string argument and in `save_insight`" (tools.md:139), and §10 says "No tokens in title or body; refs render as chips" (tools.md:590). spec.md:543 also rejects tokens in every action string. An implementer cannot tell whether a saved insight can say "⟦f_12⟧ of your clients…", and the Today card's rendering rules (tools.md §3.4 rule 5) depend on the answer.

Fix: Change only spec.md, since tools.md is authoritative and already states the rule. At spec.md:375, replace "body in token form" with "body as plain text with no ⟦⟧ tokens". At spec.md:541, change the refs type to `[ch_ | s_ | stable handle]` and add "No tokens in title or body; refs render as chips." so it matches tools.md:590.

## 34. [Medium] (consistency) Tickets 22 to 26 do not exist yet, and existing tickets and the ADR still use the old tool names and counts
Section: spec §13, §7.7, §12.4; issues/03, 05, 06, 14, 15, 18, 20, 21; ADR Consequences

Problem: §13 maps phases to tickets 22-23 and 24-26 (spec.md:953-954), and §7.7 relies on "a spike in ticket 26" (spec.md:620), but issues/ holds only 01 to 21. The existing tickets have drifted from the spec. issues/20 says "17 golden questions", "18 red-team prompts" and "at least 16 of 17" (lines 16, 19, 27), while spec §12.4 has 21 golden questions, 21 red-team cases and a pass bar of 19 of 21. issues/20's `Blocked by: 14, 16, 18, 19` leaves out 24 to 26, which golden 18 to 20 and red-team 19 to 21 need. `person_brief` and `find_people` still appear in issues/03:22, 05:27-43, 14:14,26, 15:31, 18:32, 20:18,21, 21:21,29 and adr-privacy-boundary.md:42, and `premium_summary` appears in issues/06:19. issues/14:25 assigns red-team fixtures 1 to 18 only.

Fix: Use the reviewer's fix and add one change: rename `premium_summary` to `market_summary` at spec.md:515 as well as in issues/06:19, with the `by: plan_type | carrier | snp_type` parameter from tools.md:536. Before writing issues/14:25 and the Blocked-by line in issues/20, check spec §12.5 to see which tickets red-team cases 19 to 21 and golden questions 18 to 20 really depend on. Don't assume the 25/24/26 mapping is right.

## 35. [Medium] (consistency) The commission switch has no sync class, and the plan settings and dismiss state are incomplete
Section: spec §5.4, §10.3, §10.6, §7.5

Problem: §10.6 has an "Include my commission figures" switch (R3) (spec.md:761), but no `setting` key for it appears in §5.4. Under the catch-all row "other `setting ai.*` keys … device-only" (spec.md:384) it would be per device, so the Mac could send commission totals to OpenRouter while the iPhone does not. That is a privacy-relevant choice, and it is left implicit. The same applies to the phase 5 "Let other AI apps use Nura's tools" key and the Q6 switch if it is built. `ai_plan` has `state: proposed or applied` (spec.md:378), but §10.3 says the plan card hides "once the plan is applied or dismissed" (spec.md:716), so another device can't learn of a dismissal. The §10.6 Settings page list leaves out the §7.5 plan settings (`ai.plan`, `ai.plan_daily_cap`, `ai.plan_days`, `ai.playbook.*`).

Fix: Add `ai.commission` (default on, R3) to the synced `setting` row at spec.md:380. Also add it to the key list the spec cites at `sync/classes.rs:268-274`. Extend the reason text to say devices must agree on what reaches OpenRouter, as with `ai.release_config`. Optionally add `ai.mcp_enabled` to the device-only catch-all at spec.md:384.

Change `ai_plan` at spec.md:378 to `state: proposed | applied | dismissed`. Add a sentence to §7.5 at spec.md:560: "Dismissing on one device marks the week dismissed, so other devices hide the card too."

In the §10.6 page list, add: `"Nura's plan": on/off, daily cap, working days, a switch per playbook (§7.5)`. Name the `ai.commission` key on the "Include my commission figures" line.

## 36. [Medium] (consistency) The restricted release config says nothing about plan comparison and person-scoped rows
Section: spec §13 release gate, §4.11, §7.6, §16 Q10; tools.md §5.5

Problem: §13 defines the restricted config as "geography limited to state and ZIP3, and `describe(p_)` off" (spec.md:962), gated on Q1 and Q2 only. tools.md §5.5 also turns off person-scoped `rows()` until Q10, but §13's switch to `full` needs only the Q1 and Q2 records, so Q10 never gates anything. §7.6 sends a specific client's county name to OpenRouter in a PlanComparison request seconds after a chat turn that names that client's `p_`, under the same API key. That is the same county-tied-to-a-person risk Q1 and Q2 hold back, and the spec doesn't say whether `compare_plans_for` runs in the restricted config.

Fix: Change §13 (spec.md:962) in three places. (1) Add Q10 to the gate: "switches it to `full` only after the user records how Q1, Q2 and Q10 were answered". (2) Add one sentence: "In the restricted config `compare_plans_for` runs locally only: it ranks on the device and shows the card without sending a `PlanComparison` request. `rank_plans` without a person still sends." (3) In §4.11's counsel bullet (spec.md:268) and in Q2, add: "including whether a `PlanComparison` request (county plus the current plan's figures) is linkable to the preceding chat turn by timing and API key".

## 37. [High] (usability) Coverage table and golden questions assume the full release config, but the default is restricted
Section: tools.md §5.5, §11.1-11.4; spec §12.4 #2 and #11, §13

Problem: `ai.release_config` defaults to `restricted`: `describe(p_)` and person-scoped `rows()` are off, and geography is state and ZIP3 only. Most one-record questions in the coverage table still route through those calls: #5, #16, #31, #32, #33, #42, #88, #92, #96, #127, #134 and #167, for example #42 "Is Mary's PDP pending or active" → `rows(fields: [standing])`. Golden #11 expects `describe(p_)` and golden #2 expects `book_breakdown(by: county)`. A model trained on that table calls a disabled tool, gets an error, and the user gets no answer. The eval then fails on the owner's own vault.

Fix: No new column is needed on all 217 rows. Make three edits instead. (1) In tools.md §5.5, say what an off call returns: either the tools are left out of the compiled schema set when `ai.release_config = restricted`, or they return the fixed code `off_in_restricted_config`, and the system prompt tells the model to answer with a token on the set or record (`⟦s_x.each.standing⟧`, `⟦p_x.policies.policy_number⟧`) or with `show()`. (2) Add one line to the §11 preamble: "In the restricted config, a `describe(p_)` or a person-scoped `rows` step is replaced by the token or `show()` named in that row. Rows that name only `rows` use `⟦s_x.each.<field>⟧`." Then add that display token to #42, #88, #96, #127, #134 and #167, which lack one. (3) In spec §12.4, say the golden set runs under both configs, and list the restricted expectations: #2 becomes `book_breakdown(by: state)` (or `zip3`), and #11 becomes `show(p_)` with tokens.

## 38. [High] (usability) book_breakdown requires `by`, but coverage rows call it without one
Section: tools.md §7.1 book_breakdown signature; §11 rows #49, #83, #95

Problem: The signature is `by: Dim[1..2]`, so `by` is required. Row #49 "Residual last quarter" calls `book_breakdown(residual, Quarter(2026, 3))`, #83 "On-time rate for follow-ups" calls `book_breakdown(tasks_on_time_rate, filter: TaskPurpose follow_up, Quarter(2026,4))`, and #95 calls `book_breakdown(activities_with_follow_up_rate, filter: ActivityType call)`. None of them passes `by`, so the closed schema rejects all three. #84 also leaves out the required `period`.

Fix: In tools.md §7.1, change the signature to `{measure, by?: Dim[0..2], filter?, in?, standing?, period?: Period = Month(last completed)}`. When `by` is left out, the tool returns only the `total` cell, under the same k, complement and ledger rules. Then the coverage rows that leave out `by` (#49, #52, #83, #95) and the many that leave out `period` (#8, #20, #23, #84 and others) are valid as written, and no rows need rewriting. Add a test case in spec §… (line 876) for `book_breakdown` with no `by`: the total-only result must still go through the complement and ledger rules.

## 39. [High] (usability) plan_tasks is filed as a confirm-only action but must return counts, and its `pr_` can't be shown
Section: tools.md §10 (plan_tasks row and the lead sentence), §3.1 grammar, §5.1 show targets; spec §7.5

Problem: tools.md §10 says every action ends the turn and the model gets `{status: confirmed|declined}`. Spec §7.5 says `plan_tasks` returns `{proposal: pr_, by_playbook, total}` for the model to explain, and that the model can re-run it with a new focus. `pr_` is in neither the token `ref` list nor `show`'s `target` union, so the model can't put "Review 14 tasks" in the chat. "Plan my week" (golden #18) leaves the user with counts and no way to reach the review sheet except the Today card. The spec also doesn't say what happens to the automatic weekly `ai_plan` row when the model builds a second proposal with a new focus.

Fix: In tools.md §10, either add "Read-only, no confirmation; returns the §7.5 counts" to the `plan_tasks` row (matching `compare_plans_for`), or move both rows into a short "Proposals (no confirmation)" subsection, and add "except proposals" to the lead sentence. Add `pr_x` to the §3.1 `ref` handle list and add `pr_` to the §5.1 `show` target union. Say that `show(pr_)` or `⟦pr_x⟧` renders a local "Review N tasks" button that opens the review sheet. In spec §7.5, add: "A proposal built in chat replaces the week's unapplied `ai_plan` row; the Today card shows the newest one; an applied week is not replaced."

## 40. [High] (usability) "My next event" via rows(limit: 1) returns a random event
Section: tools.md §5.3 item 9; §6.5 sort keys; §11 #98, #112

Problem: §6.5 says `find(event, when: next_90_days, sort: date)` then `rows(limit: 1)` answers "my next event". Rule 9 orders released rows by the sort key's bucket, then randomly per call, with one exception: `newest` under a user-introduced person. Events have the `starts` bucket `1_7 | 8_14 | later`, so with two events this week the answer is a coin flip. #112 "seats left for Thursday" has the same problem.

Fix: Add one clause to rule 9 (tools.md:236): "Rows of agent-own kinds (events, catalog plans, unlinked tasks/activities/documents, app state) use exact stored sort order; bucket-then-random applies only to person-bearing and person-scoped rows." Events carry no person data (people-derived values are Cells), so exact order leaks nothing. Also update the §11 security row at line 890 to match. Then fix #112 so it picks the right event: `find(event, when: this_week, sort: date)` plus a `weekday: thu` filter (weekday is already a coarse field; add it as a filter in §6.5), or use `rows(fields: [weekday, starts])` and pick the Thursday row. Without the carve-out, the minimal alternative is to answer "my next event" with `⟦s_x#1⟧`, `⟦s_x#1.date⟧` over the date-sorted set. That works only for display, because the model then has no `e_` handle for the follow-up `describe` that #112 needs.

## 41. [Medium] (usability) Sales-plan due dates fall outside the horizon or in the past
Section: spec §7.5 playbook table (renewal_review, retention_check_in, data_cleanup) and the plan_tasks horizon

Problem: `plan_tasks` horizons stop at `next_14_days`, and overflow "drops" past the horizon. `renewal_review` runs from October 1 to December 7 with the due date "before December 1". On 2026-12-05 (today) every renewal task gets a due date that has already passed, or it is dropped. `retention_check_in` is due "this month" and `data_cleanup` "spread"; neither maps to a 7- or 14-day horizon. "Plan my month" has no horizon.

Fix: Add one rule to the "Spreading the work" bullet in spec.md §7.5: "The Due column is the latest date a task may have. Rust gives each task the earliest free workday from today, no later than its due date and the end of the horizon. A due date before today becomes the next workday. 'this month' and 'spread' mean the end of the horizon. A task that gets no slot counts as left out." Change `renewal_review`'s due to "next workday, no later than December 7". Leave the horizon enum as it is, and drop the `next_30_days` part of the fix.

## 42. [Medium] (usability) "Email me the overview" opens Mail with an empty To field
Section: spec §7.7 How; tools.md §10 email_report; golden #20

Problem: Golden #20 is "Email me last month's overview", but the compose window always opens with "an empty To field". `agent.email` is already a synced setting (§5.4), so the most common request makes the user type their own address every time.

Fix: Add `to_self?: bool` to `email_report` in spec §7.7 and tools.md §10 (a bool is smaller than a `blank | me` enum and keeps recipients out of the model's vocabulary). When it is true and `agent.email` is set, Rust passes `agent.email` to MailCompose.swift as the To recipient after the user confirms. The model never sees the address. The dialog then reads "Opens Mail with overview.pdf addressed to you." If `agent.email` is unset, fall back to an empty To field and the current copy. Update tools.md step 3 and step 4 to match. Change golden #20's expected call to `email_report(overview, Month, to_self: true)`, with the check "compose is addressed to agent.email". For `plan_retirement`, keep the client-names warning either way.

## 43. [Medium] (usability) Three overlapping report-PDF tools with mismatched report lists
Section: tools.md §10 export_report_pdf, export_retirement_pdf, email_report

Problem: `export_report_pdf` takes six reports, `export_retirement_pdf` takes a plan plus contact fields, and `email_report` takes those plus `digest`, `plan_retirement` and `plan?`. "Save the digest as a PDF" has no tool, though the digest can be emailed. Emailing the retirement report has no `fields` argument, so its contents differ from the saved version. `group?` and `standing?` have no listed values. The model has to choose among three near-identical tools.

Fix: Keep the three tools and make two edits. (1) In tools.md:589 and spec.md:623, add `fields?: [phone | email | address | birth_date | notes]` to `email_report`, require it when `report = plan_retirement` (the same list as `export_retirement_pdf`), and pass it to `retirement_doc`. Have the confirmation dialog list the chosen fields next to the client-names warning. (2) In tools.md:587 and :589, type the optional arguments as `group?: reports::GroupBy (plan_type | carrier | plan; default plan_type)` and `standing?: reports::Standing`. If saving the digest is wanted, add `digest` to `export_report_pdf`'s report list rather than merging the tools.

## 44. [Medium] (usability) The token grammar leaves out handle kinds §4.1 says are renderable
Section: tools.md §3.1 `ref` list vs §2.2, §4.1 (task group, app ids), §3.6, §11 #193

Problem: `ref` lists p, pol, t, a, pl, pt, at, ca, e, vn, fo, d, z and cmp. §4.1 gives renderable fields for task groups, backup entries, snapshots, devices, Trash batches and egress rows. §3.6 talks about `bk_`, `sn_`, `rv_`, `eg_` tokens rendering "on the device that asked", and #193 relies on displaying a device's last_seen. `⟦dev_x.last_seen⟧`, `⟦tg_x.title⟧`, `⟦tb_x.days_left⟧` and `⟦ch_x⟧` all fall through to "Nura can't show that".

Fix: In tools.md §3.1, replace the list after `handle` with "any §2.2 handle kind that has a row in §4.1", or add `tg_x, tb_x, bk_x, sn_x, rv_x, dev_x, eg_x` to the list. In §4.1, change "task group (row)" to "task group `tg_`" and split the "app ids" row into one row per prefix (`bk_`, `sn_`/`rv_`, `dev_`, `tb_`, `eg_`) so that the renderer's allowlist matches. Leave `ch_` and `pr_` out of `ref`. If `cmp_` stays in the list, add its fields to §4.1; otherwise remove it from the list.

## 45. [Medium] (usability) A count for one introduced person comes back as {lt: 11}
Section: tools.md §5.1 find output, §5.3, §11 #33, #40, #88

Problem: `find(policy, of: p_)` and `find(task, of: p_, state: open)` return `count: Cell` under k on distinct customers. One person is always 1 customer, so the model sees `{lt: 11}` or 0. "How many open tasks does Mary have?" or "How many policies does she have?" gets "fewer than 11" or an awkward dodge. A released 0 next to `lt` also tells the model whether a record exists. `describe`'s bucketed counts (`none | 1 | 2_5 | over_5`) are off in the restricted config.

Fix: Add a rule to tools.md §5.3: "A set scoped `of:` one user-introduced `p_`, `pol_`, `t_` or `a_` (directly, or through lineage) returns `count: \"withheld\"` in the restricted release config, whether it has members or not, with the same shape and timing. The model shows the number with `⟦s_x.count⟧`. In the full config it returns the `describe` bucket (`none | 1 | 2_5 | over_5`) instead of a Cell." In spec.md §4.3, add "except sets scoped to one user-introduced record (tools.md §5.3)" after "Zero stays zero". Add a test that asserts byte-identical `find` output in the restricted config for a person with zero matching policies and a person with some.

## 46. [Medium] (usability) "Who are my top clients by commission" uses an undefined sort column
Section: tools.md §11 #156; §5.7 show columns; §6.1 sort keys

Problem: #156 uses `show(s_, sort: adds)`, but `adds` is in no column list. §5.7's aggregated person columns have no commission, residual or policy count, and the person sort keys for `find` are last_name, last_contact, follow_up, status_since, next_birthday and turns_65_on. Positional tokens can't name the top client, and the local table can't be sorted by contribution.

Fix: In §5.7, add one bullet: "A set from `figure_set(part: counted)` on a money figure has one extra display-only column, `adds`: each record's amount from the figure's projection, the same value as the 'Adds' column in /reports/records (src/routes/reports/records/+page.svelte:44,55). It can be used in `columns`, `sort` and `group`, is rendered and sorted locally, and never enters a tool result." Then change #156 to `figure_set(f_, part: counted)` then `show(s_, columns: [customer.name, plan_name, adds], sort: {column: adds, dir: desc})`. To show per-client totals, add `group: customer.name`, or say that totals per client aren't supported.

## 47. [Medium] (usability) Past plan comparisons are stored but no tool can reach them
Section: spec §7.6 After (ai_comparison); tools.md §11 #169, §5.7 sections

Problem: Comparisons are kept in synced `ai_comparison` with a person record id, but no `find` kind, `show` section or token reaches them. #169 "plans compared for Mary last time" falls back to `⟦p_x.last_activity.notes⟧`, which shows whatever the latest activity was, often an unrelated call, and works only if the user pressed "Save to John's record". A follow-up like "is his current plan in the top 3?" in the same conversation also can't be answered, because the model holds only `cmp_`.

Fix: A smaller fix that reuses existing pieces: (1) In spec §7.6 "After", make "Save to John's record" log the activity with the existing `at-plan-comparison` type that `compare::choose` already creates (compare.rs:22-23, :729), not `consultation`. Then manual and AI comparisons sit under one type. (2) Change tools.md #169 to: `find(activity, of: p_, type: at_<Plan comparison>, sort: newest)` then display `⟦s_x#1.notes⟧`, the same pattern as #96. (3) For cards that were never saved, add `comparisons` to the sections list in tools.md:283. `show(p_, section: comparisons)` lists the person's `ai_comparison` cards (date, county, year, criteria, ranked plans) and renders them only on the device. Its rows are never returned to the model. Skip the new `last_comparison` hop and the extra fixed reply: §7.6 step 6 and acceptance test 19 already handle questions about the card's contents.
