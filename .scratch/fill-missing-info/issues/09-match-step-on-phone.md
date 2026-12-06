# Matching columns in fill mode and at phone width

Status: ready-for-agent
Blocked by: 01, 04
Spec: ../spec.md ("Entry points and flow", "Column guessing")

## Goal

The user can say which column is which on an iPhone, and fill mode asks only about customer columns.

## Scope

- `src/lib/scan/Match.svelte` takes a `mode` prop.
  - In fill mode: hide the Policy group in the field choices, don't show the carrier, status-word and product questions, and don't require them to enable "Use this matching". Show the line "Match the columns that identify people (name, birth date, phone, address, ZIP) and the ones you want to fill." above the columns.
  - Under 700pt: each column becomes a stacked card (heading and samples, then the choice full width), selects at 16px and 44pt tall, the "Use this matching" button full width. The columns preview (`Columns.svelte`) shows one page at a time with a swipe or Next.
- Backend: `records::matched` in a fill scan accepts a mapping with policy fields and ignores them. Nothing about the carrier is required (the requirement already lives only in the add path).
- Don't change `app.css` focus sizes (PR #10).

## Acceptance criteria

- At 402pt, a 9-column spreadsheet print matches without horizontal scrolling, and every select opens the native picker.
- In fill mode no policy choice appears, and a remembered layout with policy columns still confirms with one tap.
- In the add mode on the Mac and iPad, Match looks and works as before.

## Tests

- `bun run check` clean, Svelte autofixer clean for `Match.svelte`.
- Bench test `fill_mode_ignores_policy_columns`: a drawn page with Name, Zip and Policy Number columns, fill scan, `matched` with all three mapped, plan fills the ZIP and nothing about policies.
- Screenshots at 375pt and 402pt under `## Comments`.
