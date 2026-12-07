# Design

## Context

`records/reports` turns a request (report name, from, to) into figures. Each figure names its formula, lists the records it counted and the records it left out, and `/reports/records` rebuilds the figure to list them. `records/money` does every money total. Its `commission` counts a policy only once its effective date has come, and `pipeline` counts only Pending policies, so an Active policy that starts next January 1 is in no total today. The page refuses a `from` after today.

## Decisions

**Membership comes from the sale date, set by the owner.** AEP of Y needs a sale date in October 15 to December 7 of Y and an effective date of January 1 of Y+1. OEP of Y needs only a sale date in January 1 to March 31 of Y, because each OEP change takes effect the first of the next month. The sale date is optional on a policy, so a policy that starts on the period's start day without a sale date is left out by name rather than guessed in.

**A window is a request's from and to.** AEP 2026 is `report=aep&from=2026-10-15&to=2026-12-07`. The records page, the PDF and `href()` already carry those three values, so they work unchanged. Rust refuses days that are not one whole window, and the existing period check refuses a window that has not opened.

**New totals, not changed ones.** `money::sold_commission` and `money::first_residual` count a policy that has started or is set to start (`Policy::starts`). The existing `commission`, `residual`, `pipeline` and the overview keep their meaning; the AEP report says in its notes that scheduled policies count here.

**Comparisons reuse `Figure::against`.** While the window is open, the earlier year is cut at the same day a year back. The earlier year's statuses are today's, which the formula text says.

**One component.** `Enrollment.svelte` draws the year picker (links to each year), the figure cards, the status strip, week, carrier, plan type and year tables. `Table` takes column names for the week table.

## Risks

- Many policies may have no sale date. They show as left out with a list to fix them, so the counts are honest but may look low until the dates are added.
- The OEP left-out rule (no sale date, starting February 1 to April 1) also catches other mid-year starts. It is a list to check, not a count.
