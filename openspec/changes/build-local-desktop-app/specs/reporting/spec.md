# Spec Delta

## Purpose

Shows what needs attention and reports results from stored data using defined calculations.

## ADDED Requirements

### Requirement: Today

Today SHALL show overdue and due tasks, follow-ups, upcoming events, records needing review and backup warnings, with actions in place.

#### Scenario: Complete task
- **WHEN** the user completes a task from Today
- **THEN** it leaves the open list and undo is available

#### Scenario: Nothing due
- **WHEN** no item needs attention
- **THEN** the page says so without filler figures

### Requirement: Dashboard figures

The app SHALL show customers by status, policies in force, pending policies, expected commission and monthly residual run rate.

#### Scenario: Open figure
- **WHEN** the user selects a figure
- **THEN** the list opens with exactly the records counted

#### Scenario: Missing data
- **WHEN** policies lack dates or money
- **THEN** each affected figure shows the count left out

### Requirement: Comparisons

A change SHALL appear only when both periods use the same formula and the earlier period has data.

#### Scenario: No earlier data
- **WHEN** no value exists for the earlier period
- **THEN** the app shows no percentage

#### Scenario: Earlier zero
- **WHEN** the earlier value is zero
- **THEN** the app shows the absolute change and no percentage

#### Scenario: Period to date
- **WHEN** the user views a partial year
- **THEN** it is compared with the same days of the earlier year

### Requirement: Formula details

Every figure SHALL offer its formula, period, included records and last calculated time.

#### Scenario: Open details
- **WHEN** the user opens figure details
- **THEN** the shown records reproduce the value

### Requirement: Trends

Reports SHALL show started and ended policies, policies in force, expected commission and expected residual by month.

#### Scenario: Empty month
- **WHEN** a month has no policies
- **THEN** it appears as zero beside the count of undated policies

#### Scenario: Local month
- **WHEN** a policy starts on the first
- **THEN** it appears in that month in every time zone

### Requirement: Status funnel

Reports SHALL use status history to show customers who entered each status in a period and the share that later became Client.

#### Scenario: Direct client
- **WHEN** a Lead becomes Client without Prospect
- **THEN** the customer counts in Lead to Client and not in Prospect entries

#### Scenario: Time to client
- **WHEN** the starting status date is known
- **THEN** median days use actual dates and exclude unknown starts with a count

### Requirement: Plan mix

Reports SHALL group policies by plan type, carrier or plan for a chosen status and period, and percentages SHALL use that same set.

#### Scenario: Retired plan
- **WHEN** policies use a retired plan
- **THEN** they remain in the mix

### Requirement: Retention

Customer and policy retention SHALL take those in force on the first day and count those in force on the day after the period ends, or today for a partial period. Policies must be the same; customers need any in-force policy on both days.

#### Scenario: Several policies
- **WHEN** a customer has three policies
- **THEN** customer retention counts the customer once

#### Scenario: Year-end loss
- **WHEN** every policy ends on December 31
- **THEN** policy retention for the year is 0 percent

#### Scenario: Replacement
- **WHEN** one policy ends on December 31 and another starts on January 1
- **THEN** the customer is retained and the first policy is not

#### Scenario: Unknown dates
- **WHEN** a policy lacks a needed date
- **THEN** it is left out with a count

#### Scenario: Empty start
- **WHEN** nobody was in force at the start
- **THEN** the result is not available

### Requirement: Event report

Reports SHALL compare event cost with linked policies and expected money under the event rules.

#### Scenario: Several events
- **WHEN** a policy has a primary and secondary event
- **THEN** money is counted once, under the primary event

### Requirement: Accessible charts

Every chart SHALL have labels, keyboard access and a table with the same values.

#### Scenario: Screen reader
- **WHEN** the user opens a chart
- **THEN** the values are available as a table

### Requirement: Data export

The app SHALL export lists as CSV and reports as PDF, and SHALL leave out SSN and Medicare ID unless a fresh unlock check permits them.

#### Scenario: Spreadsheet formula
- **WHEN** text begins with a formula character
- **THEN** the CSV stores it as text

#### Scenario: Filtered export
- **WHEN** the user exports a filtered list
- **THEN** the file has exactly those records and the chosen columns, unless it is a mailing export

### Requirement: Data import

The app SHALL import customers from CSV with column mapping, preview, duplicate review and undo.

#### Scenario: Bad row
- **WHEN** a row fails validation
- **THEN** the preview shows its reason and valid rows can be imported separately
