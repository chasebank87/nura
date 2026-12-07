# Tasks

## 1. Totals

- [x] 1.1 Add `Policy::starts`, `money::sold_commission` and `money::first_residual`; `a_policy_set_to_start_counts_before_its_effective_date` covers a scheduled, ended, cancelled-before-start, never-started, pending, stand-in and undated policy

## 2. Report

- [x] 2.1 Add `records/reports/enrollment.rs` with the membership rule; `aep_needs_a_sale_in_the_window_and_a_january_start` and `oep_needs_only_a_sale_in_the_window` cover each case
- [x] 2.2 Build the figures; `the_open_aep_counts_policies_that_start_next_year`, `a_closed_aep_compares_whole_windows_and_shows_who_is_in_force` and `oep_years_and_an_empty_book` pass, and `every_report_reproduces_its_figures` includes both reports
- [x] 2.3 Keep future-dated sales and last year's left-outs straight in comparisons; `early_in_the_window_last_year_still_compares_at_zero` and the open AEP test's `sold_later` and `change.left_out` checks pass
- [x] 2.4 Refuse partial and unopened windows; `a_window_must_be_whole_and_started` passes
- [x] 2.5 Name and explain each formula; `scripts/app.test.ts` "every formula has a name in words" passes
- [x] 2.6 Print both reports to PDF; `every_report_prints_its_figures_and_formulas` passes

## 3. Interface

- [x] 3.1 Add `src/lib/reports/seasons.ts`; `scripts/seasons.test.ts` passes
- [x] 3.2 Add AEP and OEP to the reports page with a year picker and `Enrollment.svelte`; `bun run check` passes
- [x] 3.3 Show the sale date and a year breadcrumb on the records list for these reports; `bun run check` and `scripts/links.test.ts` pass
- [ ] 3.4 With the owner, open AEP 2026 on their book and check the scheduled count against the policy list filtered to sale dates October 15 to December 7
