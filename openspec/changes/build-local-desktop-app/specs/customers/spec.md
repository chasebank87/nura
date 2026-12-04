# Spec Delta

## Purpose

Keeps an accurate record of each person the agent serves and how the relationship changed over time.

## ADDED Requirements

### Requirement: Customer record

The app SHALL store name, emails, phones, address, ZIP, county, birth date, SSN, Medicare ID, current coverage as free text, plan interests, notes and join date. Only name and status SHALL be required.

#### Scenario: Minimal customer
- **WHEN** the user enters a name only
- **THEN** the app saves a Lead with no invented contact, birth or permission values

#### Scenario: Invalid value
- **WHEN** the user enters an invalid email, future birth date or malformed Medicare ID
- **THEN** the field explains the problem and nothing is saved

#### Scenario: Review a marked value
- **WHEN** a flagged value is untouched in an edit
- **THEN** the user can save other fields and the value stays flagged

### Requirement: Full customer view

The app SHALL show details, policies, tasks, documents, events and one dated timeline on a single customer page.

#### Scenario: Open customer
- **WHEN** the user opens a customer from any list
- **THEN** the same page opens with the newest timeline entries first

#### Scenario: Find related work
- **WHEN** the timeline has many entries
- **THEN** the user can filter it by type and date

### Requirement: Derived age

The app SHALL derive age from birth date and the local date, and SHALL show it as unknown without a birth date.

#### Scenario: Birthday
- **WHEN** today is the customer's birthday
- **THEN** the age increases today in every time zone

### Requirement: Status

Customer status SHALL be Lead, Prospect, Client or Inactive, and SHALL start as Lead.

#### Scenario: Change status
- **WHEN** the user picks a status
- **THEN** history gains the old value, new value, time and manual reason

### Requirement: Automatic status

When a customer gains a first in-force policy, status SHALL become Client. When a Client loses the last one, status SHALL become Inactive. A pinned status SHALL not change, and choosing a status SHALL NOT pin it.

#### Scenario: Prospect becomes Client
- **WHEN** the user set Prospect and a policy comes into force
- **THEN** the customer becomes a Client

#### Scenario: Last coverage date
- **WHEN** a policy is cancelled on June 5 with last coverage on June 30
- **THEN** the customer stays a Client through June 30 and becomes Inactive on July 1

#### Scenario: Undated policy
- **WHEN** an Active policy has no effective date
- **THEN** automatic rules leave the customer unchanged until it is dated

#### Scenario: Policy moved
- **WHEN** the last in-force policy moves to another customer
- **THEN** both customers are evaluated

#### Scenario: Pinned status
- **WHEN** the user pins a status
- **THEN** automatic rules do not change it until it is unpinned

#### Scenario: Unpin
- **WHEN** the user unpins a status
- **THEN** an in-force policy gives Client, a former Client with none gives Inactive, and otherwise the status stays

#### Scenario: Date reached
- **WHEN** a policy's effective or end date arrives
- **THEN** status is evaluated at the next unlock or date change

### Requirement: Status history

The app SHALL record the starting status and every later change, including automatic changes.

#### Scenario: New customer
- **WHEN** a customer is created
- **THEN** history has an entry for the starting status

### Requirement: Duplicate detection

The app SHALL warn on a likely duplicate by normalized name with birth date, email, phone or Medicare ID, and SHALL NOT merge without confirmation.

#### Scenario: Similar customer
- **WHEN** a new customer matches an existing email
- **THEN** the app offers open existing, continue or review merge

#### Scenario: Merge
- **WHEN** the user confirms a merge
- **THEN** all links move, conflicting fields are chosen by the user, and undo restores both records

### Requirement: Location

The app SHALL keep the county with its state, and SHALL require a choice when a ZIP can cover several counties.

#### Scenario: One county
- **WHEN** a ZIP has one candidate
- **THEN** the app suggests it and lets the user change it

#### Scenario: Several counties
- **WHEN** a ZIP has several candidates
- **THEN** no county is saved until the user chooses

#### Scenario: Same-named counties
- **WHEN** two states have a county with the same name
- **THEN** the state makes the choice distinct

#### Scenario: Unknown ZIP
- **WHEN** a ZIP has no candidate
- **THEN** the app saves it, marks county unknown and does not guess

### Requirement: Interests

The app SHALL record interests in plan types, and SHALL allow finding customers by interest.

#### Scenario: Replace interests
- **WHEN** the user edits the list
- **THEN** saved interests match the final choices with no duplicates

### Requirement: Follow-up date

A customer's next follow-up SHALL be the earliest open task marked as a follow-up for that customer.

#### Scenario: Complete follow-up
- **WHEN** the user completes the earliest follow-up task
- **THEN** the next open follow-up date appears, or none
