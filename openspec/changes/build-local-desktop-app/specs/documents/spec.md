# Spec Delta

## Purpose

Stores and finds private files without leaving readable copies on disk.

## ADDED Requirements

### Requirement: Add documents

The app SHALL accept one or more files by picker or drag, up to 250 MB each, and SHALL store each with name, category, description and links.

#### Scenario: Several files
- **WHEN** one of five files is too large
- **THEN** four can be saved and the fifth shows its reason

#### Scenario: Interrupted copy
- **WHEN** the app quits while files are being added
- **THEN** no incomplete document is listed

#### Scenario: Source file
- **WHEN** adding succeeds
- **THEN** the original outside the app stays unchanged and the app says so

### Requirement: Links

A document SHALL link to any number of customers, plans, policies, events, tasks or activities, or remain unfiled.

#### Scenario: Add another link
- **WHEN** a customer document also applies to a policy
- **THEN** one stored document appears in both places

### Requirement: Duplicate files

The app SHALL detect identical content and SHALL let the user open the existing document or keep both.

#### Scenario: Same name, different content
- **WHEN** two files share a name
- **THEN** both are kept and remain distinguishable

#### Scenario: New version
- **WHEN** the user chooses to add a version
- **THEN** earlier content remains available until purged

### Requirement: Folders and categories

The app SHALL support nested folders, user-defined categories and moving documents without changing record links.

#### Scenario: Rename folder
- **WHEN** a folder name contains underscores
- **THEN** only that folder is renamed

#### Scenario: Delete folder
- **WHEN** a folder has documents
- **THEN** the app offers to move them up or to Trash

### Requirement: Find documents

The app SHALL filter by folder, category, linked record, type and date, and search names and descriptions across all documents.

#### Scenario: Filter many
- **WHEN** matches exceed one screen
- **THEN** filtering and selection use the full set

### Requirement: Bulk actions

Bulk move, categorize, export and delete SHALL affect exactly the selected documents.

#### Scenario: Filtered selection
- **WHEN** the user selects all documents in one filtered customer view
- **THEN** no document outside that view is changed

#### Scenario: Single delete
- **WHEN** several documents are selected and the user deletes one from its row menu
- **THEN** only that document is deleted

### Requirement: Safe preview

The app SHALL preview PDF, common images, text, JSON and Markdown in memory, without running scripts or loading remote content.

#### Scenario: Unsafe Markdown
- **WHEN** Markdown has raw HTML or a script
- **THEN** it is not run

#### Scenario: Unsupported file
- **WHEN** an Office file can't be previewed
- **THEN** the app shows its details and an export action

#### Scenario: Damaged file
- **WHEN** file verification fails
- **THEN** no partial preview is shown

### Requirement: Export

The app SHALL export documents only to a chosen location after warning that the copy is not encrypted.

#### Scenario: Name exists
- **WHEN** a file has the same name
- **THEN** the app asks to replace, rename or cancel

### Requirement: Replace

Replacing content SHALL make the new version readable before the previous one can be removed.

#### Scenario: Failed replacement
- **WHEN** the new file can't be stored
- **THEN** the earlier version stays current
