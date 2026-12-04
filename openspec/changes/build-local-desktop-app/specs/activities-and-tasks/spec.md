# Spec Delta

## Purpose

Records contact with customers and keeps future work from being missed.

## ADDED Requirements

### Requirement: Activity record

The app SHALL store type, local date, optional time, notes, optional customer, optional event and optional policy.

#### Scenario: Quick log
- **WHEN** the user logs a call from a customer page
- **THEN** the customer is filled and the form saves with type, date and notes

#### Scenario: Edit activity
- **WHEN** the user changes the date
- **THEN** the same activity changes and no duplicate is made

### Requirement: Activity types

The app SHALL support user-defined activity types with a name, icon, color and active state.

#### Scenario: Starting types
- **WHEN** a new vault opens
- **THEN** Call, Email, Meeting, Event, Follow-up and Consultation exist

#### Scenario: Rename used type
- **WHEN** a type is renamed
- **THEN** past activities show the new name

#### Scenario: Delete used type
- **WHEN** an activity uses the type
- **THEN** the app refuses and offers to make it inactive

### Requirement: Log and follow up

The app SHALL let one form save an activity and a follow-up task together.

#### Scenario: Save both
- **WHEN** the user logs a call and sets a follow-up
- **THEN** both are saved, or neither is

### Requirement: Task record

The app SHALL store title, notes, due date, optional time, priority, purpose, source record, optional links, completion time and follow-up mark. Purpose SHALL be Service, Outreach, Follow-up or Other.

#### Scenario: Keep notes
- **WHEN** the user saves task notes
- **THEN** the notes appear after restart

#### Scenario: Clear link
- **WHEN** the user removes the customer
- **THEN** the stored link is empty

### Requirement: Task states

A task SHALL be Open, Completed or Cancelled, and changes SHALL be reversible.

#### Scenario: Complete
- **WHEN** the user completes a task
- **THEN** completion time is recorded and every list updates

### Requirement: Local due state

A task with no time SHALL be due all day and overdue only after that local day. A timed task SHALL be overdue after its time.

#### Scenario: Due today
- **WHEN** an untimed task is due today
- **THEN** it is not overdue today in any time zone

#### Scenario: Two tasks on one date
- **WHEN** one task is complete and one is open
- **THEN** each shows its own state

### Requirement: Task views

Tasks SHALL be grouped into overdue, today, next 7 days, later and completed, with counts from the full set.

#### Scenario: Dashboard order
- **WHEN** several tasks are open
- **THEN** overdue and soonest tasks come first

### Requirement: Batch tasks

The app SHALL preview batch tasks and SHALL block duplicates with the same customer, source and purpose while one is open.

#### Scenario: Retry
- **WHEN** a batch is submitted twice
- **THEN** only one open task exists for each customer, source and purpose

### Requirement: Reminders

The app SHALL offer Mac reminders for timed tasks, events and a daily count, and SHALL honor snooze.

#### Scenario: Permission denied
- **WHEN** Mac notifications are denied
- **THEN** tasks still work and settings explain the state

#### Scenario: Task completed
- **WHEN** a reminded task is completed before its time
- **THEN** its reminder is removed

#### Scenario: App not running
- **WHEN** a reminder was scheduled and the app quits
- **THEN** macOS still shows the generic reminder

#### Scenario: Snooze while locked
- **WHEN** the user snoozes a notification
- **THEN** the generic notification is rescheduled without opening the vault
