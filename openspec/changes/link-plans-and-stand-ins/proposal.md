## Why

Policies added from a printout carry a short product name such as "LPPO" or "HMO POS" and aren't linked to
a plan in the catalog. That leaves them without the plan's real name, year and CMS ID, and their commission and
residual stay unknown because the printout doesn't list them. Reports then leave most of the book out of
every money figure.

Two terms also read the way the hosted app said them, not the way agents say them: "Proof of Appointment"
is a Scope of Appointment (SOA), and "Contact permission" is Permission to Contact (PTC).

## What Changes

- A wizard at Policies → Link to plans groups policies that have no catalog plan by carrier, printed product,
  plan type and year, biggest group first. For each group it suggests plans of the same carrier and type from
  the catalog and from imported CMS data. It understands printed shorthand (LPPO, HMO POS, SNP DE, HNR), and
  says in how many customers' counties each plan is sold. The user can search for any other plan, uncheck
  policies that have another plan, and skip a group.
- Linking is one undoable step. Each policy takes the plan's name, carrier, type, year and CMS ID, and the
  plan's commission and residual where the policy has none. A CMS plan that isn't in the catalog is added
  first. When the customer's county can't confirm the plan, the policy is marked with a reason.
- Each plan type can have a stand-in commission and monthly residual, set on Settings → Plan types. Money
  totals use the policy's own amount, then its plan's, then the type's stand-in. Stand-ins are never saved on
  a policy. Every figure, policy total, event result and PDF says how many policies were estimated.
- The interface says "Scope of Appointment (SOA)" and "Permission to Contact (PTC)".

## Impact

- `plan_type` gains `stand_in_commission` and `stand_in_residual`. Migration `STAND_INS`.
- `money::Total` and report figures gain the estimated policies.
- New commands `link_groups`, `link_search` and `link_plans`.
