# Phone layouts for dense pages

Status: ready-for-human
Blocked by: 16
Milestone: M4

## Goal

The pages that don't collapse on their own work at 390 pt.

## Scope

- Plan compare (`src/routes/plans/compare/+page.svelte`): label column about 6.5rem, one plan per screen with scroll-snap and a sticky label column; 44 pt remove buttons. Keep "Lowest" and "differs" markers.
- Events Month (`src/lib/events/Month.svelte`): an agenda or dots-plus-day-list view on compact widths.
- Activities (`src/routes/activities/+page.svelte:144-145`): cards instead of the table.
- Customer Merge (`src/lib/customers/Merge.svelte:80-94`): stacked per-field choices.
- Customer profile tabs (`src/lib/customers/Profile.svelte:91`): a scrolling segment.
- PDF preview (`src/lib/documents/Pdf.svelte`): pinch zoom, swipe between pages, full-screen view.

## Acceptance criteria

- Comparing 4 plans at 390 pt shows one full plan beside its labels and pages between plans by swipe.
- The events month at 390 pt shows every event name for the selected day.
- Merging two customers at 390 pt lets the user pick each field and finishes the merge.
- A 30-page PDF pinch-zooms and swipes on the iPhone Simulator.
- Screenshots of each page at 390, 744 and 1366 pt are attached to the ticket's Comments.

## Notes

Files listed in Scope. Scan Mark, Match and People wait for open question 10 and live in ticket 18.
