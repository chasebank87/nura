# Spec Delta

## Purpose

Gives the user a fast, consistent and accessible way to find, read and edit records.

## ADDED Requirements

### Requirement: Navigation

The app SHALL provide Today, Customers, Policies, Plans, Activities, Tasks, Events, Documents, Reports and Settings, and SHALL restore the last view after unlock.

#### Scenario: Open related record
- **WHEN** the user opens a policy from a customer and goes back
- **THEN** the customer returns at the same tab and position

#### Scenario: Missing record
- **WHEN** a link refers to a purged record
- **THEN** the app says it no longer exists and keeps navigation usable

### Requirement: One vocabulary

The interface SHALL use Customer for a person, Policy for a sale, and Plan for a product in every screen and export.

#### Scenario: Customer status
- **WHEN** a Customer has the Client status
- **THEN** the word Client refers only to that status

### Requirement: Command palette

The app SHALL open a command palette with Command-K that searches records, document names and commands.

#### Scenario: Find customer
- **WHEN** the user types part of a name, email or phone
- **THEN** matching customers appear grouped by type

#### Scenario: Punctuation
- **WHEN** the search has commas, quotes or parentheses
- **THEN** it is treated as text and does not fail

#### Scenario: No match
- **WHEN** nothing matches
- **THEN** the palette says so and offers relevant create commands

#### Scenario: Protected value
- **WHEN** the user types an SSN or Medicare ID
- **THEN** search does not reveal that a match exists

### Requirement: Complete lists

Lists SHALL cover every matching record, with sorting, filtering, search, saved views and selection. Totals SHALL use the full filtered set.

#### Scenario: Large list
- **WHEN** there are 10,000 customers
- **THEN** the 10,000th can be found, sorted and opened

#### Scenario: Empty and filtered
- **WHEN** no record exists, or none match filters
- **THEN** the app distinguishes the two and offers create or clear-filter

#### Scenario: Bulk selection
- **WHEN** the user selects all matches
- **THEN** the app states the exact count before an action and acts on no other record

### Requirement: Safe editing

A save SHALL change only fields the user changed, and SHALL support clearing every optional field.

#### Scenario: Protected field untouched
- **WHEN** the user edits a phone number
- **THEN** SSN and Medicare ID stay unchanged

#### Scenario: Clear value
- **WHEN** the user clears a birth date
- **THEN** the stored date becomes empty

#### Scenario: Failed save
- **WHEN** a save fails
- **THEN** the form keeps the input, names the problem and allows retry

#### Scenario: Concurrent edit
- **WHEN** two windows edit the same record
- **THEN** the second save shows the conflict and does not overwrite silently

### Requirement: Unsaved changes

The app SHALL keep encrypted drafts of changed forms and SHALL ask before discarding them.

#### Scenario: Close form
- **WHEN** the user closes a changed form
- **THEN** the app offers keep editing, keep draft or discard

#### Scenario: Relaunch
- **WHEN** the app quits unexpectedly
- **THEN** the draft is offered after unlock

### Requirement: Dialogs

Dialogs SHALL trap and restore focus, close with Escape, have accessible names, and never open on top of another dialog.

#### Scenario: Create a related record
- **WHEN** the user needs a new plan while adding a policy
- **THEN** the app uses an inline step or page and keeps the policy input

#### Scenario: Backdrop click
- **WHEN** the user clicks outside a changed dialog
- **THEN** input is not lost

### Requirement: Feedback

The app SHALL show loading, empty, success and error states in place, and SHALL NOT use browser alert or confirm boxes.

#### Scenario: Failed section
- **WHEN** one section fails to load
- **THEN** other sections stay usable and the failed one offers retry

#### Scenario: Slow action
- **WHEN** an action takes over 300 milliseconds
- **THEN** progress appears and the action can't be submitted twice

### Requirement: Keyboard

Every action SHALL work from the keyboard, with standard Mac shortcuts for new, find, save, undo, close and settings.

#### Scenario: Keyboard only
- **WHEN** the user adds a customer, policy and task without a pointer
- **THEN** all three can be completed with visible focus

### Requirement: Accessibility

The interface SHALL meet WCAG 2.2 AA, support VoiceOver, text zoom to 200 percent and reduced motion, and never use color alone.

#### Scenario: Screen reader
- **WHEN** VoiceOver reads a table, form error and toast
- **THEN** each has a useful name and status

#### Scenario: Themes
- **WHEN** the Mac uses light or dark mode
- **THEN** text, controls and focus meet the contrast limits

### Requirement: Honest interface

The app SHALL show only working controls and values computed from stored data.

#### Scenario: Unavailable value
- **WHEN** a figure lacks required data
- **THEN** it says what is missing instead of showing zero or an estimate

#### Scenario: Unbuilt feature
- **WHEN** a feature does not exist
- **THEN** it has no control, sample result or coming-soon message

### Requirement: Cards and tables

Record lists SHALL offer a card view and a table view with the same records, filters and actions, and SHALL remember the choice for each list.

#### Scenario: Switch view
- **WHEN** the user switches from cards to table
- **THEN** filters, sort and selection stay the same

### Requirement: Companion character

The app SHALL show a beluga character, Nura, whose pose and words reflect a real app state. The same state SHALL always appear as text. Nura SHALL also be the assistant: an Ask Nura panel opened with ⌘J, and an Insights section with the weekly digest. Both report only figures the app computed.

#### Scenario: Ask Nura
- **WHEN** the user presses ⌘J
- **THEN** the Ask Nura panel opens on the right of the current page, and Escape or ⌘J closes it

#### Scenario: Insights
- **WHEN** the user opens Insights with the assistant off
- **THEN** the weekly digest's findings show, built on the device

#### Scenario: Reflect state
- **WHEN** a backup fails
- **THEN** Nura looks worried and the text names the failure

#### Scenario: Finish a task
- **WHEN** the user completes a task
- **THEN** Nura reacts once without blocking input or delaying undo

#### Scenario: Serious action
- **WHEN** the user deletes, exports or handles damage
- **THEN** the text is plain and no celebration plays

#### Scenario: While locked
- **WHEN** the app is locked
- **THEN** Nura sleeps and shows no record data

#### Scenario: Turn off
- **WHEN** the user hides Nura or turns off celebrations
- **THEN** every feature and status still works

#### Scenario: Screen reader
- **WHEN** VoiceOver reads a status
- **THEN** the character is skipped and the text is read once

### Requirement: Playful motion

Feedback motion SHALL last under 500 milliseconds and celebrations under 1.5 seconds. No motion SHALL delay input, and all motion SHALL stop when Reduce Motion is on.

#### Scenario: Reduce Motion
- **WHEN** the Mac setting is on
- **THEN** blinking, bouncing, following the pointer, scenery and celebrations stop

#### Scenario: Hidden window
- **WHEN** no window is visible
- **THEN** scenery and character motion stop

### Requirement: Performance

On the oldest supported Mac with 10,000 customers and 50,000 activities, lists and search SHALL respond within 200 milliseconds at the 95th percentile.

#### Scenario: Performance test
- **WHEN** the synthetic dataset is searched, sorted and opened 100 times
- **THEN** at least 95 responses finish within 200 milliseconds

### Requirement: Local settings

Settings SHALL cover security, backup, appearance, types, plan data, export and storage use, and SHALL apply without an account.

#### Scenario: Open settings
- **WHEN** the user opens Settings
- **THEN** every listed section works and none refers to users, roles, sessions or debugging
