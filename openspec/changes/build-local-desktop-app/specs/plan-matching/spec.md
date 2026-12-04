# Spec Delta

## Purpose

Helps the agent find plans offered in a customer's county using public data and without sending customer location away.

## ADDED Requirements

### Requirement: Local CMS import

The app SHALL import plan, premium and service-area files for a chosen plan year from disk, and SHALL show their source name, release and import date.

#### Scenario: Valid files
- **WHEN** headers and IDs pass checks
- **THEN** the app previews counts and replaces that year's dataset only after confirmation

#### Scenario: Unknown layout
- **WHEN** required headers are absent
- **THEN** the app names them and leaves the existing dataset unchanged

#### Scenario: Interrupted import
- **WHEN** import fails partway
- **THEN** the earlier complete dataset remains available

#### Scenario: Bad rows
- **WHEN** rows fail validation
- **THEN** the preview reports the count and reasons before confirmation

### Requirement: Coverage identity

Matching SHALL use contract, plan, segment, plan year, state and county as given by CMS.

#### Scenario: Similar IDs
- **WHEN** two plans share a contract but have different segments
- **THEN** they do not match each other

#### Scenario: Same county name
- **WHEN** a county name exists in two states
- **THEN** only the customer's state is used

### Requirement: Local matching

Matching SHALL run offline and SHALL send no customer ZIP, county or plan choice outside the app.

#### Scenario: Find plans
- **WHEN** the Mac is offline and a dataset exists
- **THEN** the app lists matching plans for the customer's county and plan year

### Requirement: Match state

A plan SHALL be available when its full ID and the county are in that year's data, not available when its full ID is there but the county is not, and unknown otherwise. The reason and dataset date SHALL be shown.

#### Scenario: Plan without ID
- **WHEN** a Medicare Advantage plan has no CMS ID
- **THEN** the result is unknown

#### Scenario: Missing segment
- **WHEN** a plan has no segment and several segments exist
- **THEN** the result is unknown

#### Scenario: County unknown
- **WHEN** the customer has no county
- **THEN** the result is unknown

#### Scenario: Absent ID
- **WHEN** the full ID is not in that year's data
- **THEN** the result is unknown

#### Scenario: Regional drug plan
- **WHEN** CMS lists a drug plan by region
- **THEN** the region's counties are used

#### Scenario: Type without coverage data
- **WHEN** the plan is Medicare Supplement or Long-Term Care
- **THEN** the result is unknown, not unavailable

#### Scenario: No dataset
- **WHEN** no dataset exists for that year
- **THEN** matches are unknown and the app offers import

### Requirement: Visible alternatives

Matching SHALL rank and label catalog plans but SHALL NOT hide any plan permanently.

#### Scenario: Show all
- **WHEN** the user chooses Show all
- **THEN** every active plan for the year or with unknown year appears with its match state

#### Scenario: Sell an unmatched plan
- **WHEN** the user picks a plan that is not available or unknown
- **THEN** the app warns and records the user's reason

### Requirement: Add from CMS

The user SHALL be able to add a CMS plan to the catalog without overwriting local edits.

#### Scenario: Existing local plan
- **WHEN** the CMS plan ID is already in the catalog for that year
- **THEN** the app shows differences and applies only chosen fields

#### Scenario: Commission
- **WHEN** a plan is added
- **THEN** commission and residual stay unknown until the user enters them

### Requirement: Data age

The app SHALL show when its plan dataset has no data for the selected year or is over 12 months old.

#### Scenario: Old dataset
- **WHEN** the dataset is 13 months old
- **THEN** a notice shows its age next to every match
