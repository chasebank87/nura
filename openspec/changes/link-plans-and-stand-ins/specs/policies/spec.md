# Spec Delta

## ADDED Requirements

### Requirement: Link policies to plans in bulk

The app SHALL list policies that have no catalog plan in groups of the same carrier, product, plan type and
year, and SHALL suggest plans of that carrier and type from the catalog and from CMS data on this Mac. The user
SHALL be able to link a whole group, or the policies they choose, to one plan in a single step that can be
undone.

#### Scenario: Printed product
- **WHEN** 48 policies from a printout say carrier "HUMANA" and product "LPPO" for 2027
- **THEN** they are one group, and Humana PPO plans of 2027 come first, before Honor and special needs plans

#### Scenario: Link a group
- **WHEN** the user links the group to a plan
- **THEN** each policy takes the plan's name, carrier, type, year and CMS ID, and the plan's commission and residual where the policy has none

#### Scenario: CMS plan
- **WHEN** the chosen plan is only in CMS data
- **THEN** it is added to the catalog in the same step, and undo removes it again

#### Scenario: County not known
- **WHEN** a customer has no county, or the plan isn't listed for it
- **THEN** the policy is still linked and is marked with the reason

#### Scenario: Mixed group
- **WHEN** the user unchecks some policies of a group
- **THEN** only the checked ones are linked, and the rest stay in the group
