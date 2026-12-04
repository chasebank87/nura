# Spec Delta

## Purpose

Lets the user have Nura fetch the public CMS plan files itself, with no customer data leaving the Mac.

## ADDED Requirements

### Requirement: Off until turned on

The download SHALL be off by default. Turning it on SHALL show the host and the files that will be requested.

#### Scenario: New vault
- **WHEN** a vault is created
- **THEN** the download is off and the app makes no request

#### Scenario: Turn on
- **WHEN** the user turns on the download
- **THEN** the app names www.cms.gov, the two files, and that no customer data is sent, before saving the setting

#### Scenario: Turn off
- **WHEN** the user turns it off
- **THEN** no further request is made and stored data stays

### Requirement: Only public files from one host

The download SHALL request only the two CMS release pages and zips under `/files/zip/` on `https://www.cms.gov`. No request SHALL contain a customer value, a ZIP, a county or a plan choice.

#### Scenario: Redirect elsewhere
- **WHEN** a response redirects to another host
- **THEN** the app stops and reports the failure

#### Scenario: Link to another host
- **WHEN** a release page links a zip on another host
- **THEN** the app ignores that link

#### Scenario: Request contents
- **WHEN** the requests are recorded during a download
- **THEN** each URL is one of the allowed paths and has no query string

### Requirement: Snapshot and refresh

The app SHALL keep each downloaded year as a dated snapshot. It SHALL check for a newer release at most once in seven days, and when the user selects "Check now".

#### Scenario: No change
- **WHEN** the size and Last-Modified date match the stored snapshot
- **THEN** nothing is downloaded and the check date is updated

#### Scenario: New release that keeps everything
- **WHEN** a newer release imports with nothing left out that the stored dataset kept
- **THEN** it replaces the snapshot and the app says which release is now in use

#### Scenario: New release that loses data
- **WHEN** a newer release would leave out plans or figures the stored dataset has
- **THEN** the app keeps the stored dataset and asks the user to review the preview

#### Scenario: Offline or failed check
- **WHEN** the check fails
- **THEN** the stored data stays, and the app shows the failure and the date of the last successful check

#### Scenario: Next year
- **WHEN** the date is September 1 or later
- **THEN** the check also looks for next year's files

### Requirement: No copy left behind

Downloaded zips SHALL NOT remain on disk after the import ends.

#### Scenario: After import
- **WHEN** an import succeeds or fails
- **THEN** the temporary folder is removed
