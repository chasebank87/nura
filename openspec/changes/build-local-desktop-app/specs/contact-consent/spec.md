# Spec Delta

## Purpose

Records how a customer may be contacted and prevents outreach that conflicts with that record.

## ADDED Requirements

### Requirement: Consent record

The app SHALL store permission as unknown, granted, denied or unverified, with its date, source and allowed channels. Channels SHALL be call, text, email and mail.

#### Scenario: New customer
- **WHEN** no permission was recorded
- **THEN** permission is unknown

#### Scenario: Grant permission
- **WHEN** the user grants permission
- **THEN** a date, source and at least one channel are required

#### Scenario: Withdraw permission
- **WHEN** the user changes granted to denied
- **THEN** the form and all later views show denied and history keeps the earlier entry

### Requirement: Do not contact

Do Not Contact SHALL override permission for every channel.

#### Scenario: Conflicting flags
- **WHEN** Do Not Contact and permission are both set
- **THEN** outreach is blocked and the app explains which rule applies

### Requirement: Individual contact

The app SHALL block phone and email links for Do Not Contact or denied customers, and SHALL warn for unknown or unverified permission.

#### Scenario: Blocked call
- **WHEN** the user selects a blocked phone link
- **THEN** no phone app opens

#### Scenario: Warned call
- **WHEN** permission is unknown
- **THEN** the app warns and opens only after confirmation

#### Scenario: Channel denied
- **WHEN** permission covers email and the user selects phone
- **THEN** the phone link is blocked

#### Scenario: Unverified refusal
- **WHEN** a denial is unverified
- **THEN** contact is blocked until the user reviews it

### Requirement: Bulk outreach

Outreach task batches and mailing exports SHALL leave out customers whose record does not grant permission for that channel.

#### Scenario: Review batch
- **WHEN** the user prepares 50 tasks
- **THEN** the app lists included and excluded counts with reasons before it creates them

#### Scenario: Mailing export
- **WHEN** the user makes a mailing export of a filtered list
- **THEN** the file has only customers who allow mail and the app shows excluded counts

#### Scenario: Service task
- **WHEN** the task is marked as service and not outreach
- **THEN** Do Not Contact shows a warning but does not block the task

### Requirement: Proof of Appointment

The app SHALL record Proof of Appointment entries with date, plan types and an optional linked document.

#### Scenario: Add proof
- **WHEN** the user adds a dated entry and document
- **THEN** the customer shows its date, scope and document

#### Scenario: Undated proof
- **WHEN** an entry has no date
- **THEN** the app says that the date is missing and asks for it

### Requirement: Visible consent

Customer headers, lists and pickers used for outreach SHALL show consent in words as well as color.

#### Scenario: Pick customer
- **WHEN** the user picks a Do Not Contact customer for outreach
- **THEN** the picker shows the restriction before selection
