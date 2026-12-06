# Spec Delta

## Purpose

Limits where private data can go, so that using the app does not quietly send, log or store readable customer data.

## ADDED Requirements

### Requirement: Offline use

Every feature SHALL work without a network connection, except the assistant's chat and web research, which need one. Insight cards and the weekly digest's local findings SHALL work offline.

#### Scenario: No network
- **WHEN** the Mac is offline
- **THEN** the user can unlock, search, edit, report, back up and restore

#### Scenario: Assistant offline
- **WHEN** the Mac is offline and the user asks Nura a question
- **THEN** nothing is sent, the panel says Nura can't reach OpenRouter, and the insight cards still update

### Requirement: No silent connections

The app SHALL make no analytics, update, font, map or plan request. AI requests SHALL go only to `openrouter.ai`, and public feed requests only to the feed hosts, under the egress boundary in `.scratch/nura-ai/adr-privacy-boundary.md`, and only after the user turns the assistant on. No other feature SHALL open a network connection.

#### Scenario: Normal session
- **WHEN** network traffic is recorded while the user uses every feature with the assistant off
- **THEN** the app makes no connection

#### Scenario: Assistant on
- **WHEN** traffic is recorded while the user chats with Nura
- **THEN** the only connections are HTTPS requests to `openrouter.ai`, and no request holds a value the egress boundary keeps on the device

#### Scenario: Canary sweep
- **WHEN** a vault whose private values are all canary tokens goes through every tool and every request kind in the test suite
- **THEN** no captured request holds a canary, a sealed value or its last four characters, and two vaults that differ only in those values give byte-identical requests

#### Scenario: Network code
- **WHEN** the app's source and locked dependencies are checked
- **THEN** network calls appear only in the Swift files the privacy test lists, each names only its listed hosts, and a macOS build has no HTTP or TLS client

#### Scenario: Navigation
- **WHEN** page content tries to move the window to a remote page or open a new window
- **THEN** the app blocks it

#### Scenario: Remote content
- **WHEN** a document or note refers to a remote image or script
- **THEN** the app does not request or run it

### Requirement: External links

The app SHALL open phone, email, map and web links only after the user selects them, and SHALL pass only what that link needs.

#### Scenario: Open map
- **WHEN** the user selects the map link
- **THEN** the app names the target app and the address being passed, then opens it

#### Scenario: Select a contact link that is not allowed
- **WHEN** the consent rules block the contact
- **THEN** the app opens nothing

### Requirement: Private logs

Logs and crash reports made by the app SHALL NOT contain record values, search text, file names, secrets or keys. The assistant's `ai_egress` record of what was sent is a user-visible record inside the encrypted vault, not a log.

#### Scenario: Failed save
- **WHEN** a save with synthetic private data fails
- **THEN** the log has an error code and no private value

#### Scenario: What Nura sent
- **WHEN** Nura sends a request or a request is blocked
- **THEN** the vault keeps the request's bytes or the block's code in `ai_egress`, the user can read it under "What Nura sent", and no system log holds it

### Requirement: Plaintext files

The app SHALL write readable private data to disk only as an export the user confirms.

#### Scenario: Preview document
- **WHEN** the user previews a document
- **THEN** no readable copy is written to disk

#### Scenario: Export
- **WHEN** the user picks a location and confirms that the copy is not encrypted
- **THEN** the app writes only the chosen export

#### Scenario: Failed export
- **WHEN** writing fails
- **THEN** the app removes the partial file and says whether removal worked

### Requirement: Private notifications

Notifications SHALL contain no customer, task, event, plan or document detail, and no count.

#### Scenario: Due tasks
- **WHEN** three tasks are due
- **THEN** the notification says only that Nura has items due
