# Spec Delta

## Purpose

Lets the agent compare plans sold in a customer's county side by side, and choose one for that customer.

## ADDED Requirements

### Requirement: Plans for a place and year

The app SHALL list the stored CMS plans sold in a chosen county for a chosen plan year. The county comes from a customer or is picked directly.

#### Scenario: Customer with county
- **WHEN** the agent opens comparison from a customer whose county is set
- **THEN** the list shows plans sold in that county for the sales year

#### Scenario: Customer without county
- **WHEN** the customer has a ZIP but no county
- **THEN** the app offers the ZIP's candidate counties and lists nothing until one is picked

#### Scenario: ZIP in several counties
- **WHEN** the ZIP touches two counties
- **THEN** both are offered and neither is picked for the agent

#### Scenario: No dataset
- **WHEN** no dataset exists for the year
- **THEN** the app says so and offers import, or download if the setting is on

#### Scenario: No plans
- **WHEN** the dataset has no plans for that county
- **THEN** the app says no plans were found for that county and year, and shows the dataset date

#### Scenario: Offline
- **WHEN** the Mac is offline
- **THEN** the list and comparison work the same

### Requirement: Filters and sorting

The agent SHALL be able to filter by plan type, drug coverage, carrier, highest premium, highest MOOP and lowest star rating, and to sort by total premium, MOOP or star rating. Plans with an unknown value SHALL sort last and SHALL NOT be removed by a value filter.

#### Scenario: Unknown under a filter
- **WHEN** the agent sets a highest MOOP and a plan's MOOP is unknown
- **THEN** that plan stays in the list, marked unknown

#### Scenario: No MOOP limit under a filter
- **WHEN** the agent sets a highest MOOP and the Landscape says a medical plan's MOOP is "Not Applicable", which means it has no limit
- **THEN** that plan is left out, and the grid shows its MOOP as "No limit"

### Requirement: Special Needs Plans hidden by default

The list SHALL hide Special Needs Plans until the agent turns on "Show Special Needs Plans", and SHALL say how many are hidden.

#### Scenario: Hidden count
- **WHEN** a county has 12 plans, 5 of them SNPs
- **THEN** the list shows 7 and says 5 Special Needs Plans are hidden

#### Scenario: Shown
- **WHEN** the agent turns the switch on
- **THEN** SNPs appear, each labeled with its type

### Requirement: Side by side

The app SHALL show up to four chosen plans side by side, one row per figure, grouped by costs, doctor visits, hospital, drugs, extras and ratings. Each value SHALL show its source, and an unknown value SHALL say "Unknown".

#### Scenario: Fifth plan
- **WHEN** four plans are chosen and the agent picks a fifth
- **THEN** the app asks which one to replace

#### Scenario: Lowest cost
- **WHEN** every plan in a cost row has a single known value of the same kind and period (all dollar amounts a month, say), and the values differ
- **THEN** the lowest is marked

#### Scenario: Values that can't be ranked
- **WHEN** a cost row mixes dollar amounts and percents, holds a range, or has a value such as "No limit" or "Not applicable"
- **THEN** no value in that row is marked lowest

#### Scenario: Unknown in a row
- **WHEN** any plan in a cost row is unknown
- **THEN** no value in that row is marked lowest

#### Scenario: Same values
- **WHEN** the agent hides rows that are the same
- **THEN** rows where every plan has the same value are collapsed and counted

#### Scenario: Data age
- **WHEN** the dataset is over 12 months old
- **THEN** the comparison shows its age above the grid

### Requirement: Choose for a customer

From a comparison opened for a customer, the agent SHALL be able to choose a plan. The app SHALL add it to the catalog if it is not there, open the sale form with it, and record an activity on the customer.

#### Scenario: Plan already in catalog
- **WHEN** the chosen plan's CMS ID and year are already in the catalog
- **THEN** the sale form opens with that catalog plan, and the catalog plan is not changed

#### Scenario: New to the catalog
- **WHEN** the plan is not in the catalog
- **THEN** it is added with commission and residual unknown, and the sale form opens with it

#### Scenario: Timeline record
- **WHEN** the agent chooses a plan
- **THEN** the customer's timeline gets an activity with the year, county, compared plans and the figure values shown

#### Scenario: Cancel the sale
- **WHEN** the agent closes the sale form without saving
- **THEN** no policy is saved, and the activity and any added catalog plan can be undone

#### Scenario: Comparison without a customer
- **WHEN** the comparison was opened for a county only
- **THEN** "Choose" asks for a customer first

### Requirement: CMS plans in the sale form

When the agent records a new policy, the plan picker SHALL list, in a group "From CMS data, not in your catalog yet" below the catalog plans, the CMS plans sold in the customer's county for the plan year that are not in the catalog. Each SHALL show name, carrier, plan type, total premium, in-network MOOP and overall stars, or "Unknown". Choosing one SHALL add it to the catalog through the same step as "Choose" in the comparison and select it. Editing a policy SHALL NOT change.

#### Scenario: Plan not in the catalog
- **WHEN** a CMS plan sold in the customer's county is not in the catalog for that year
- **THEN** it is listed in the CMS group, and choosing it adds one catalog plan with commission and residual unknown, selects it, and its match is "Available"

#### Scenario: Plan already in the catalog
- **WHEN** the catalog already has a plan with the same contract, plan, segment and year
- **THEN** the plan is listed only with the catalog plans, and the catalog plan is used and not changed

#### Scenario: Catalog plan with no year
- **WHEN** the catalog has a plan with no year and the same contract, plan and segment
- **THEN** it counts as the plan already in the catalog, and no second one is made

#### Scenario: Plan retired in the catalog
- **WHEN** the plan's catalog plan is retired
- **THEN** it is left out of both groups, the CMS group says how many are left out for this reason, and choosing it in the comparison is refused

#### Scenario: Same plan from the comparison
- **WHEN** the agent chooses a plan in the comparison that the sale form added, or the other way round
- **THEN** both use the same catalog plan, and no second one is made

#### Scenario: Added twice at once
- **WHEN** the same CMS plan is chosen twice before the first add finishes
- **THEN** one catalog plan is made, and both choices select it

#### Scenario: Special Needs Plans
- **WHEN** the agent has not turned on "Show all"
- **THEN** Special Needs Plans are left out of the CMS group, and the group says how many are hidden

#### Scenario: Long list
- **WHEN** the CMS group has 8 or more plans
- **THEN** a search box narrows them by name, carrier or CMS ID

#### Scenario: Nothing to list
- **WHEN** no customer is chosen, the customer has no county, or there is no dataset for the year
- **THEN** the CMS group lists nothing and says which of these is the reason

#### Scenario: Undo and cancel
- **WHEN** the agent chooses a CMS plan and then saves the policy, or closes the form without saving
- **THEN** adding the plan is one step that can be undone and saving the policy is another, as for any other change. Closing the form keeps the catalog plan, and it stays in the list of changes that can be undone until the app locks
