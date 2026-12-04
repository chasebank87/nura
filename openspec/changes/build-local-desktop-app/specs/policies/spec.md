# Spec Delta

## Purpose

Tracks each policy sold, its status and dates, and the money the agent expects from it.

## ADDED Requirements

### Requirement: Policy record

The app SHALL store customer, plan, sale date, effective date, end date, status, carrier policy number, expected commission, monthly residual and notes.

#### Scenario: Add policy
- **WHEN** the user selects a customer and active plan
- **THEN** known plan amounts are copied as editable starting values

#### Scenario: Missing plan amount
- **WHEN** the plan has no commission
- **THEN** the policy amount stays unknown

#### Scenario: End before start
- **WHEN** the end date is before the effective date
- **THEN** the app explains the conflict and does not save

### Requirement: Policy snapshot

A policy SHALL keep the plan name, type, carrier, ID, year and amounts from the time of sale.

#### Scenario: Plan edited
- **WHEN** the plan's residual changes
- **THEN** the policy keeps its own residual

### Requirement: Status

Policy status SHALL be Pending, Active, Cancelled or Ended. A status menu SHALL require the dates needed for the new status.

#### Scenario: Activate
- **WHEN** the user changes Pending to Active
- **THEN** an effective date is required

#### Scenario: Allowed changes
- **WHEN** the user opens the status menu
- **THEN** Pending offers Active or Cancelled, Active offers Cancelled or Ended, and other changes require a correction reason

#### Scenario: Automatic end
- **WHEN** an Active policy's end date passes
- **THEN** its status becomes Ended

#### Scenario: Cancel active policy
- **WHEN** the user cancels an active policy
- **THEN** a last coverage date and reason are required

#### Scenario: Cancel pending policy
- **WHEN** the user cancels a policy that never started
- **THEN** a cancellation date is required and no coverage period is created

#### Scenario: Future activation
- **WHEN** an active policy has a future effective date
- **THEN** it is shown as Scheduled and is not counted as in force

### Requirement: Status history

The app SHALL keep every policy status change with its effective date, recorded time and reason.

#### Scenario: Corrected date
- **WHEN** the user corrects an end date
- **THEN** totals use the corrected date and history keeps the earlier value

### Requirement: In force

A policy SHALL have started when it has ever been Active and its effective date has come. A started policy SHALL be in force through its end date, inclusive. An open end date SHALL continue only while its status is Active.

#### Scenario: Last day
- **WHEN** today is the last coverage date
- **THEN** the policy is in force today and not tomorrow

#### Scenario: Never started
- **WHEN** a policy was cancelled before its effective date
- **THEN** it is never in force

#### Scenario: Pending with a date
- **WHEN** a Pending policy's effective date has passed
- **THEN** it is not in force

#### Scenario: Cancelled while pending
- **WHEN** a Pending policy is cancelled after its planned effective date
- **THEN** it was never in force

#### Scenario: End unknown
- **WHEN** a started policy is Cancelled or Ended with no end date
- **THEN** its dated state is unknown and it is left out with a count

### Requirement: Expected commission

Expected commission for a period SHALL be the sum of commission for policies whose effective date is in that period and that started.

#### Scenario: Pending policy
- **WHEN** a policy is pending
- **THEN** its commission appears only in pending pipeline

#### Scenario: Later cancellation
- **WHEN** a started policy is cancelled
- **THEN** its commission remains in the period where it started

#### Scenario: Unknown commission
- **WHEN** a started policy has no commission
- **THEN** it is left out and counted as missing

### Requirement: Expected residual

Expected residual SHALL count a policy's monthly amount once for each calendar month in which it is in force on the first day.

#### Scenario: Midmonth start
- **WHEN** a policy starts on March 15
- **THEN** its first residual month is April

#### Scenario: First-day end
- **WHEN** the last coverage date is June 1
- **THEN** June is included and July is not

#### Scenario: Monthly run rate
- **WHEN** the user views the current run rate
- **THEN** it is the sum of residual for policies in force today

### Requirement: Residual changes

The app SHALL let the user change a policy's residual from a chosen month without changing earlier months.

#### Scenario: Dated change
- **WHEN** residual changes from $10 to $12 in January 2027
- **THEN** December uses $10 and January uses $12

### Requirement: Money labels

Every total SHALL be labeled expected and SHALL state its period, included statuses, undated policies in the filtered set, and missing amounts in that period.

#### Scenario: Year to date
- **WHEN** the user views year-to-date commission
- **THEN** only effective dates from January 1 through today are included

### Requirement: Policy list

The app SHALL list policies by customer, plan, carrier, status and dates, with totals for the full filtered set.

#### Scenario: More than 100 policies
- **WHEN** filters match 250 policies
- **THEN** totals use all 250
