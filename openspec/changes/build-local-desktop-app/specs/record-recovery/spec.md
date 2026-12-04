# Spec Delta

## Purpose

Protects the user from accidental changes and deletion while still allowing data to be removed for good.

## ADDED Requirements

### Requirement: Undo

The app SHALL offer undo for edits, status changes, links, bulk actions and deletion until the app locks.

#### Scenario: Undo bulk edit
- **WHEN** the user undoes a status change on 20 tasks
- **THEN** all 20 return to their former values

#### Scenario: Conflict
- **WHEN** a record changed again after the action
- **THEN** undo explains the conflict and does not overwrite the later change

### Requirement: Trash

Deletion SHALL move records to Trash for 30 days and SHALL remove them from lists, search, totals and reminders.

#### Scenario: Restore
- **WHEN** the user restores a customer
- **THEN** the customer, the records deleted with it and their links return

#### Scenario: Link target missing
- **WHEN** a link target was purged
- **THEN** restore keeps the record and reports the missing link

### Requirement: Deletion preview

The app SHALL show exact related counts and effects before deleting a record that has links.

#### Scenario: Delete customer
- **WHEN** a customer has policies, tasks, activities and documents
- **THEN** the preview says which go to Trash and which only lose their link

#### Scenario: Count fails
- **WHEN** related counts can't be read
- **THEN** deletion is blocked

### Requirement: Related records

Deleting a customer SHALL trash their policies, tasks and activities. It SHALL keep events and any document linked to another live record.

#### Scenario: Shared document
- **WHEN** a document is linked to the customer and a plan
- **THEN** it stays available from the plan

#### Scenario: Event attendee
- **WHEN** the customer attended an event
- **THEN** the event keeps an attendee entry with no customer link

### Requirement: Plans in use

The app SHALL NOT delete a plan that has policies, and SHALL offer retirement instead.

#### Scenario: Delete used plan
- **WHEN** a policy refers to the plan
- **THEN** the app refuses and offers retirement

### Requirement: Permanent deletion

The app SHALL purge expired Trash while unlocked, and SHALL require a fresh unlock check to purge sooner.

#### Scenario: Purge document
- **WHEN** a document is purged
- **THEN** its file and key are removed from the live vault

#### Scenario: Backups
- **WHEN** the user purges data
- **THEN** the app says that earlier backups, exports, replaced vaults and migration snapshots can still contain it

### Requirement: Change history

The app SHALL keep a local history of record changes with time, action and changed field names, without protected values.

#### Scenario: Change SSN
- **WHEN** the user changes an SSN
- **THEN** history says it changed and contains neither value
