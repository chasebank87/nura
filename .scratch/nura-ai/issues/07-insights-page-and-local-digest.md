# Insights page, local digest and the Today card

Status: needs-triage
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
