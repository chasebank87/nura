# The fill review screen, phone first

Status: ready-for-agent
Blocked by: 05, 06
Spec: ../spec.md ("The review screen")

## Goal

On an iPhone the user sees what will fill, answers the "Is this the same person?" questions, checks doubtful values, looks at differences, and fills everything with one button.

## Scope

- New `src/lib/scan/Fill.svelte` (Svelte 5 runes), used by the scan route when `status.mode === "fill"` in place of Review and People.
- Sections in this order: summary card, "Is this the same person?", "Check these values", "Changed since you scanned", "Ready to fill", "Nothing to fill" (collapsed), and a sticky bar with "Fill N customers" and "More" (Discard scan, Leave for later).
- Data from `scan.fillReview()`. Actions call `scan.fillDecide`, `scan.settle`, `scan.edit`, and reload the plan after each, keeping scroll position and focus on the next open item.
- Paper evidence with the existing `Crop.svelte` and `Pictures` cache (at most 6 pictures held, as Review does).
- Differences read-only with a "Use paper" toggle (`aria-pressed`). Conflicts as two toggles.
- The apply dialog with the existing `Ask`: "Fill N customers?", the keep-the-rest and keep-pages choices from `Finish.svelte`, then `scan.fillApply`. On success, `changed` event and `offerUndo(receipt, "N customers filled", "Fill in missing info")`. On `reopened`, a note and a scroll to "Changed since you scanned".
- Long lists show 50 Ready rows, then "Show 50 more".
- Layout: one column under 900pt, two columns (questions and checks left, ready list right) from 900pt. Pebble shapes (`--pebble-1..4`) on cards and Nura's spot, the beluga press on every button, plain copy as written in the spec.
- Phone rules: no horizontal overflow at 402pt, 16px side gutters, every target at least 44pt, every input at 16px or larger, the sticky bar inside `env(safe-area-inset-bottom)`.
- Don't touch `Join.svelte`, `Devices.svelte` or the focus sizes in `app.css` (PR #10 owns them).

## Acceptance criteria

- With a plan of 3 Ready, 2 questions, 1 check and 12 skipped, the summary reads "Nura can fill 3 customers.", lists the fields, shows chips for 2 questions and 1 value to check, and "12 rows skipped: ...".
- Tapping "Same person" moves that person to Ready and the button count goes up by one. "Not them" moves it to skipped.
- "Looks right" on a checked ZIP moves it into its customer's fills.
- "Use paper" on a phone difference adds "Phone" to that customer's fills and to the summary.
- "Fill 3 customers" opens the dialog, applies, offers undo, and shows the done screen (ticket 08).
- At 402pt wide (iPhone 17 Pro) and 375pt, no element scrolls horizontally (`document.documentElement.scrollWidth <= innerWidth`), and the sticky bar clears the home indicator.
- Keyboard on the Mac: Tab reaches every button in order, Return on a focused question card confirms its only candidate.
- VoiceOver reads each question as "Is this the same person? Ruth Alvarez on paper. Ruth Alvarez in Nura, same ZIP."

## Tests

- `bun run check` clean, and the Svelte MCP autofixer reports no issues for `Fill.svelte`.
- A `bun test` unit test for the pure helpers the component uses (summary text, field list text, plural forms), in the style of `scripts` tests.
- Screenshots at 375pt, 402pt, 820pt and 1366pt with invented data, attached under `## Comments`.
