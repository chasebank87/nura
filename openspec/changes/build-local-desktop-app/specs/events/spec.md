# Spec Delta

## Purpose

Plans outreach events, records who took part, and connects events to customers and policies.

## ADDED Requirements

### Requirement: Event record

The app SHALL store name, type, description, status, date, times, location, capacity, registration need, costs and notes.

#### Scenario: Edit event
- **WHEN** the user edits an event from any screen
- **THEN** that event changes and no duplicate is made

#### Scenario: End time before start
- **WHEN** times conflict
- **THEN** the app explains the problem and does not save

#### Scenario: Clear capacity
- **WHEN** the user clears capacity
- **THEN** the event has no limit

### Requirement: Event status

Status SHALL be Planned, In progress, Completed or Cancelled.

#### Scenario: Cancel event
- **WHEN** the user cancels an event
- **THEN** it is not shown as past due and its reminders are removed

### Requirement: Attendees

The app SHALL keep one attendee list per event with name, contact details, role, registered state and date, attended state, notes, source and optional customer link.

#### Scenario: Check in
- **WHEN** the user marks a person as attended
- **THEN** attendance updates without changing customer status

#### Scenario: Same customer
- **WHEN** the customer is already on the list
- **THEN** the app opens the existing entry and adds no duplicate

#### Scenario: Capacity reached
- **WHEN** registered attendees reach capacity
- **THEN** the app warns and asks before adding another

### Requirement: Convert attendee

The app SHALL let the user link an attendee to an existing customer or create one after a duplicate check.

#### Scenario: Create customer
- **WHEN** the attendee has no match
- **THEN** the new customer keeps entered contact values and permission stays unknown

### Requirement: Policy links

The app SHALL link policies to events as direct, follow-up or referral, with source and notes. A policy SHALL have at most one primary event.

#### Scenario: Create and link
- **WHEN** the user creates a policy from an event
- **THEN** both the policy and link are saved, or neither is

#### Scenario: Second event
- **WHEN** a policy has a primary event
- **THEN** another event can be listed as secondary without money credit

### Requirement: Event outcome

The app SHALL keep one outcome with prospect, lead, client and attendance overrides, rating, notes and follow-up. Counts SHALL come from attendees unless the user overrides them with a reason.

#### Scenario: Open existing outcome
- **WHEN** an outcome exists
- **THEN** every stored value appears before editing

### Requirement: Event follow-up

Saving a required follow-up SHALL create or update one linked task with a due date.

#### Scenario: Save again
- **WHEN** the outcome is saved twice
- **THEN** one follow-up task exists

### Requirement: Cost and result

The app SHALL total costs exactly and show attendees, linked policies and expected money beside cost.

#### Scenario: Zero cost
- **WHEN** total cost is zero
- **THEN** ratios show not available

#### Scenario: Expected value
- **WHEN** policies have the event as primary
- **THEN** their started expected commission and current monthly residual are shown separately

### Requirement: Calendar view

The app SHALL offer list and month views and SHALL list events that overlap.

#### Scenario: Overlap
- **WHEN** two timed events overlap
- **THEN** both remain visible and the conflict is named
