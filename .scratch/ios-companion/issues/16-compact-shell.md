# Compact shell and DataList cards for iPhone

Status: ready-for-human
Blocked by: 14
Milestone: M4

## Goal

Nura is navigable at 390 pt width, and every list page works as cards.

## Scope

- Below 700 px window width: a bottom tab bar (Today, Customers, Tasks, Search, More). More is a sheet with the other groups from `src/lib/app/Shell.svelte:140-145` and Lock.
- A visible Quick Log action. QuickLog as a bottom sheet with a keyboard-safe height.
- The Island collapses to the Nura face; its panel opens as a sheet.
- Palette becomes a full-screen search sheet on compact widths.
- Dialogs as bottom sheets on compact widths.
- DataList on compact widths: cards forced, a sort sheet, scrolling filter pills, a sticky selection bar. Card snippets for policies, documents, reports/records and settings/trash.
- iPad Split View at compact width uses the same layout.

## Acceptance criteria

- At 390 pt, every route in the per-route table of `spec.md` can be reached in at most two taps from a tab.
- No page scrolls sideways at 390 pt (scripted check over all routes).
- Every DataList page shows cards at 390 pt with sort, filter and multi-select working.
- iPad in a one-third Split View shows the tab bar.

## Notes

Files: `src/lib/app/Shell.svelte`, `src/lib/app/Island.svelte`, `src/lib/app/Palette.svelte`, `src/lib/activities/QuickLog.svelte`, `src/lib/app/DataList.svelte`, `src/routes/{policies,documents,reports/records,settings/trash}/+page.svelte`, `src/lib/components/ui/dialog/`.
