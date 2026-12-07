# Insights page, local digest and the Today card

Status: resolved
Blocked by: 05, 06
Phase: 0
Spec: `spec.md` §10.3, §10.4

## Goal

Every device builds a weekly digest of findings in Rust and shows it on a new Insights page and on Today. It works with the assistant off and with no network.

## Scope

- `src-tauri/src/ai/insights.rs` with deterministic detectors. Each finding has a stable finding id, figures, a chart and a set where relevant, and a list of the actions it allows:
  1. Carrier concentration over 40% of in-force policies.
  2. Renewal exposure next year in the book's counties.
  3. Turning 65 in the next 6 months, by county.
  4. Lapses last month against the trailing 3-month average.
  5. Follow-up backlog: overdue tasks and clients with no contact in 180 days.
  6. Scopes of Appointment expiring in 30 days, and clients without contact permission.
  7. Event return: cost per new policy.
  8. Calendar: AEP approaching, OEP outreach limits, clients entering their Initial Enrollment Period.
  9. New plans rated 4.5 stars or more entering the book's counties.
  10. MA penetration and enrollment shifts (reports nothing before ticket 17).
  11. New Federal Register rules and CMS releases tagged with the book's states (reports nothing before ticket 17).
- Building: every unlocked device builds the week's digest from the completed-week snapshot when none exists for the current week. Works with AI off. If two builds differ because one device hadn't synced yet, the later build wins field by field, as with any synced row.
- Release: findings meant for narration go through `agg::release()` with the digest's own weekly ledger in `ai_release`.
- Without AI, the detectors' template text is the digest, ranked by a fixed score.
- `/insights` route in the Work group: `places` (`src/lib/app/places.ts:2-5`), an icon (`Shell.svelte:34`), `groups`, and a `data-section` colour in `src/app.css`. Holds this week's digest, earlier digests, saved insights and the chart library.
- Today: a "Nura's week" card in the `.split` grid inside `Section`. Up to 3 findings with one action each. Button labels from local templates, such as "See the {n} people". Never shows names. A finding's list opens on tap.
- Empty state: "Nothing stood out this week." The card is hidden only when the user turns insights off.
- "Insights on/off" in the synced setting `ai.insights`.
- Notification, if reminders are allowed: "Nura's weekly insights are ready." No names, no counts.
- On iPhone, Insights is in More and the card is on Today.

## Acceptance criteria

- Each detector has a firing and a non-firing synthetic case. Detector 1 fires at 40.1% and not at 40.0%.
- With AI off and no network, unlocking a vault with no digest for this week writes one `ai_digest` row.
- Two devices with the same synced data build byte-identical digest rows. When they differ, the later build wins field by field after sync.
- Detectors 10 and 11 produce no finding before ticket 17.
- The Today card shows at most 3 findings and no customer name in its DOM.
- With `ai.insights` off the card is hidden on every device. With insights on and no findings it shows the empty state.
- The notification text equals "Nura's weekly insights are ready." exactly.
- `bun run check` passes and the route renders at 375 px and 1280 px.

## Test notes

- Rust tests in `ai::insights::tests` with synthetic fixtures. Component tests for the card states.

## Notes

- Files: `src-tauri/src/ai/insights.rs`, `src/routes/insights/+page.svelte`, `src/lib/app/places.ts`, `src/lib/app/Shell.svelte`, `src/app.css`, the Today page.
- Notification rule: `openspec/changes/build-local-desktop-app/specs/network-privacy/spec.md:75`.
- Narration is ticket 18.
- Ticket 24 adds the second Today card, "Nura's plan for this week", and builds the week's plan beside the digest.
- Saved insights (ticket 15) store plain text with no tokens. Outside the chat, the card and notifications render any handle only as a kind label, such as "a client" (`tools.md` §3.4 item 5).

## Comments

### 2026-12-05: built

What was built:
- `src-tauri/src/ai/insights.rs`: the weekly digest. `ensure` runs at each unlock (`Vault::clean_up`) and on every `insights_get`. When `ai.insights` is on and no digest exists for this ISO week, it keeps this device's copies (`agg::keep_copies`, now also with the assistant off), reads the Monday copy (`agg::own_copy`) and runs the 11 detectors. Each finding has a stable id (its detector's name), a fixed score, a template sentence, exact figures, a chart, the record ids it is about, the actions it allows and the button label for the first one. Its counts also go through `agg::release` with the digest's weekly ledger in `ai_release`, stored in the finding as `released` for the narration ticket. The row is written with `create_automatic` under `digest_id(week)`, so two devices write one row and sync merges it field by field.
- The detectors: carrier concentration (strictly over 40%, checked in whole numbers), renewal exposure (leaves the client's county, changes type, raises premium or MOOP, or drops stars in next year's CMS data), turning 65 in 6 months by county, lapses last month against the 3 months before, follow-up backlog (overdue tasks, clients with no activity in 180 days), consent and scope (SOAs expiring in 30 days, clients without granted permission), event return (cost per new policy over the last 3 months), the calendar (AEP in 30 days or open, the MA OEP, IEPs starting in 30 days), new plans rated 4.5 stars or more in the book's counties, and detectors 10 and 11, which report nothing before ticket 17. From January 1 to March 31, detectors 2 and 8 lose `compare_plans` and `create_tasks`.
- Commands: `insights_get` (builds if missing, returns this week, 12 earlier weeks and saved insights), `insights_set` (writes the synced `ai.insights`), `insights_members` (the names behind a finding, read on the device when its list opens).
- `src-tauri/src/reminders.rs`: one notice "Nura's weekly insights are ready." a minute after this week's digest was written, when it has findings, insights are on and at least one reminder kind is on.
- `src-tauri/src/ai/project.rs`: `CUSTOMERS` reads `permission` and `do_not_contact`; new `ACTIVITIES` (date, customer and policy links) and `PROOFS` (customer link and the SOA date, listed in `ON_DEVICE`) are in the Monday copy.
- `src-tauri/src/ai/tools/book.rs`: `Book` and the fields the digest reads are visible inside `src/ai/`; `Held.label` keeps the carrier as typed.
- `src-tauri/src/records/assistant.rs`: digest rows (`has_digest`, `add_digest`, `digest`, `digests`), saved insights listing, `labels` for a finding's list. Digest ledger rows get an id from their week and key.
- Frontend: `/insights` in the Work group (places, Lightbulb icon, `data-section` colours in both themes; in More on iPhone), `src/routes/insights/+page.svelte` (on/off switch, this week, earlier weeks, saved insights, chart library with a table for each chart, a finding's list opening in place), `src/lib/insights/{api.ts,card.ts,WeekCard.svelte}`, and the "Nura's week" card in Today's `.split` grid inside its own `Section`.

Tests:
- `ai::insights::tests::{the_share_rule_fires_above_40_percent_only, carrier_concentration_fires_at_40_1_percent_and_not_at_40_0, renewal_exposure_fires_when_next_years_premium_rises_and_not_when_it_stays, renewal_exposure_needs_next_years_data_and_counts_a_plan_that_leaves_the_county, turning_65_fires_for_a_birthday_within_6_months_by_county, lapses_fire_when_last_month_beats_the_3_months_before, the_backlog_fires_for_overdue_tasks_and_quiet_clients, consent_fires_for_an_expiring_scope_and_a_client_without_permission, event_return_fires_for_events_with_costs_in_the_last_3_months, the_calendar_fires_for_an_initial_enrollment_period_and_is_quiet_in_june, the_calendar_warns_before_aep_and_drops_outreach_in_the_ma_oep, renewal_exposure_has_no_outreach_action_from_january_to_march, a_new_plan_rated_4_5_stars_in_a_book_county_fires_and_others_do_not, detectors_10_and_11_report_nothing_before_the_market_feeds, findings_rank_by_their_fixed_score_and_name_no_customer, every_count_goes_through_the_release_policy_with_the_digests_ledger, with_ai_off_and_no_network_an_unlock_writes_one_digest_row, with_insights_off_nothing_is_built_and_the_page_hides_the_week, an_empty_book_gets_a_digest_with_no_findings, a_findings_list_opens_with_names_on_the_device, two_devices_with_the_same_data_build_the_same_row_and_the_later_build_wins_after_sync}`.
- `reminders::tests::the_weekly_insights_notice_has_fixed_text_and_only_comes_with_reminders_on`. `sync::coverage` runs the three new commands. Project SQL tests updated for the two new customer columns.
- `scripts/insights.test.ts`: the card's hidden, empty and findings states (at most 3), button targets, a check that the card's markup renders only template text, the section and colour wiring, and the card's place in Today's split grid. `scripts/contrast.test.ts` now counts 9 sections and checks the new colours.
- The route was rendered in a browser with a mocked Tauri bridge at 1280 px and 375 px (no horizontal scroll), and the Today card at 375 px showed 3 findings with no names.

Readings and deviations:
- The digest reads the Monday copy and uses the Monday as its day for every window, so two devices agree whatever day they unlock. With insights off nothing is built.
- One finding per detector, so the finding id is the detector name.
- Outreach actions are `compare_plans` and `create_tasks`.
- In phase 0 every button opens the finding on the Insights page (its list, when it has one), except `compare_plans`, which opens the compare page for the county with the most matches.
- "If reminders are allowed" is read as: at least one reminder kind is on in Settings, and the system permission decides delivery as for any notice. The notice is timed a minute after the digest's `created_at`, so only a device whose clock is before that time schedules it.
- Event return releases only the count of new policies. Costs are money and stay on the device.
- "No contact" means no activity linked to the customer or one of their policies. "Without contact permission" means a client whose permission isn't `granted`.
- New top-rated plans compare the newest loaded plan year (this year or next) with the year before, by county area rows. Without the year before, it reports nothing.
- The chart library shows the digests' charts. Saved insights list their title and body; their chart copies render when ticket 15 defines their shape.
- The insights on/off switch is on the Insights page. Ticket 13 adds it to the Nura settings page as well.


2026-12-06, phase 0 review fixes:
- The weekly insights notice is set for the digest's minute plus 2, so it is at least a minute ahead while the unlock purges Trash and plans the reminders.
- Renewal exposure counts "leaves" only when this year's CMS data has the plan. A CMS id that matches no plan this year counts nowhere.
- Detector 6 uses `proof_state`. Undated scopes now count as `date_unknown`, not as no scope.
- `assistant::labels` leaves out a policy whose customer is in Trash.
