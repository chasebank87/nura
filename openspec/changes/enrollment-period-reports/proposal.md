# Proposal

## Why

The agent's year turns on two sales windows. In the Annual Enrollment Period (AEP, October 15 to December 7) they sell the plans that start on January 1. In the Medicare Advantage Open Enrollment Period (OEP, January 1 to March 31) members switch plans, and each switch starts the first of the next month. The agent wants to see each window on its own, for every year that has policies, and above all the AEP that is open now.

The current reports can't show that. Every money total counts a policy only once its effective date has come, and the pending pipeline counts only policies whose status is Pending. A policy sold this AEP and marked Active with an effective date of next January 1 is in no total until January. The date filters also stop at today, so no report can show what starts next year.

## What Changes

- Add two reports, AEP and OEP, next to the current ones. Each shows one year at a time and lists every year that has policies in that window.
- A policy belongs to AEP of year Y when it was sold from October 15 to December 7 of Y and takes effect January 1 of Y+1. It belongs to OEP of year Y when it was sold from January 1 to March 31 of Y. A policy that lacks a date one of these rules needs is listed as left out, with a list the agent can open and fix.
- For the chosen year the report shows policies sold, where they stand today (pending, scheduled, active, cancelled, ended), expected commission of the policies that have started or are set to start, the commission still pending, and the monthly residual they bring when they start. Amounts come from the policy, then its plan, then its plan type's stand-in, and each figure says how many it estimated.
- While a window is still open, each figure is compared with the same window a year earlier up to the same day. After it closes, the comparison is with the whole earlier window.
- A table compares every year side by side. A week-by-week table compares the chosen year with the year before. Tables by carrier and plan type show what sold.
- Every figure opens its records at `/reports/records`, and the report saves as a PDF, both through the paths the other reports use.

Out of scope: other election periods (IEP, SEP, Medigap open enrollment), paid commission, and changes to the existing reports' formulas. The overview still leaves scheduled policies out of its totals; this change only states that in its notes.

## Capabilities

### Modified Capabilities

- `reports`: two enrollment period reports

## Impact

- **Rust.** `records/reports` gets an enrollment module and two report names. `records/money` gets two totals that count a policy set to start, not only one that has started.
- **Svelte.** The reports page gets AEP and OEP pills and a year picker in place of the date fields for them. The records page shows the sale date for these reports.
- **No storage change.** Everything comes from `policy.sale_date`, `effective_date`, `end_date`, `status`, `ever_active` and the existing amounts.
