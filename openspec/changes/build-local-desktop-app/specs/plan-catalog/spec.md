# Spec Delta

## Purpose

Maintains the insurance plans the agent sells, including changes from year to year.

## ADDED Requirements

### Requirement: Plan record

The app SHALL store name, type, carrier, plan year, optional contract, plan and segment IDs, monthly premium, coverage, description, document link, default commission and default residual.

#### Scenario: Unknown amount
- **WHEN** the user leaves premium empty
- **THEN** the app shows unknown, not $0

#### Scenario: Zero premium
- **WHEN** the user enters 0
- **THEN** the app shows $0

#### Scenario: Invalid money
- **WHEN** the amount is negative or not a number
- **THEN** the field explains the problem and is not saved

### Requirement: Plan types

The app SHALL start with Medicare Advantage, Medicare Supplement, Prescription Drug Plan and Long-Term Care, and SHALL support user-defined types.

#### Scenario: Rename type
- **WHEN** the user renames a used type
- **THEN** plans and interests keep their link and show the new name

#### Scenario: Delete used type
- **WHEN** a type has plans or interests
- **THEN** the app refuses and offers to make it inactive

#### Scenario: Inactive type
- **WHEN** a type is inactive
- **THEN** it is hidden from new choices and remains on existing records

### Requirement: Plan years

The app SHALL keep plan years separate and SHALL let the user copy a plan to a new year for review.

#### Scenario: New year
- **WHEN** the user copies a 2026 plan to 2027
- **THEN** the 2027 plan can change without altering 2026 or its policies

#### Scenario: Same plan and year
- **WHEN** a plan ID already exists for that year and type
- **THEN** the app warns before another is saved

#### Scenario: Unknown year
- **WHEN** a plan has no year
- **THEN** it appears in an Unknown year group in lists and pickers

### Requirement: Plan details

A plan page SHALL show details, service area, interested customers, policies and documents.

#### Scenario: Open plan
- **WHEN** the plan has policies in three statuses
- **THEN** each status is counted separately

### Requirement: Retirement

The app SHALL let the user retire a plan with a date and reason. Retired plans SHALL not appear for new policies.

#### Scenario: Retire used plan
- **WHEN** the plan has policies
- **THEN** the app shows affected customers, report and task actions before confirmation

#### Scenario: Reactivate
- **WHEN** the user reactivates a plan
- **THEN** it can be selected again and earlier history remains

### Requirement: Retirement follow-up

Retirement tasks SHALL include at most one task per affected customer and plan, and SHALL leave out ended policies. They SHALL be service tasks due in 30 local days unless the user changes that.

#### Scenario: Several policies
- **WHEN** one customer has two active policies on the plan
- **THEN** one task is created

#### Scenario: Do Not Contact
- **WHEN** an affected customer is Do Not Contact
- **THEN** the preview shows the warning and lets the user leave the customer out

#### Scenario: Run again
- **WHEN** the same batch is run twice
- **THEN** no duplicate open task is created

### Requirement: Retirement report

The app SHALL produce a PDF of affected policies after the user selects which contact, date of birth and activity fields to include.

#### Scenario: Default fields
- **WHEN** the user accepts defaults
- **THEN** date of birth, notes and activities are left out

#### Scenario: Long text
- **WHEN** notes span several lines
- **THEN** the PDF contains all selected text without overlap
