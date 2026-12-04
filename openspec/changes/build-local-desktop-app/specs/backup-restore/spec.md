# Spec Delta

## Purpose

Lets the user recover all app data after disk loss, damage or a mistake without storing readable copies.

## ADDED Requirements

### Requirement: Encrypted backup

The app SHALL create a backup with all records, documents and settings that the recovery passphrase in use at that time can open on another Mac.

#### Scenario: Create
- **WHEN** the user picks a folder with enough space
- **THEN** the app writes a complete encrypted file and shows its date, size and record counts

#### Scenario: Not enough space
- **WHEN** the folder lacks space
- **THEN** the app keeps earlier backups and reports the space needed

#### Scenario: Interrupted
- **WHEN** the app quits while writing
- **THEN** the incomplete file is never listed as a valid backup

### Requirement: Verification

The app SHALL verify each new backup by opening it in isolation and checking every record count and document checksum.

#### Scenario: Damaged backup
- **WHEN** a byte changes
- **THEN** verification fails and names the backup as damaged

### Requirement: Scheduled backup

The app SHALL offer daily or weekly backups while unlocked, and SHALL keep the newest 7 daily and 4 weekly backups by default. It SHALL remove only older scheduled backups of the same vault, after a new one is verified.

#### Scenario: Overdue
- **WHEN** a scheduled backup was missed because the app was locked
- **THEN** it runs after the next unlock

#### Scenario: Folder unavailable
- **WHEN** the backup drive is away
- **THEN** the app shows the failure and the age of the last verified backup

### Requirement: Restore

The app SHALL verify a backup before replacing the current vault and SHALL keep the replaced vault for 30 days unless the user deletes it.

#### Scenario: Restore on another Mac
- **WHEN** the user enters the backup's passphrase
- **THEN** all data opens, and Touch ID must be enabled for that Mac

#### Scenario: Wrong passphrase
- **WHEN** the passphrase is wrong
- **THEN** the current vault is unchanged

#### Scenario: Interrupted restore
- **WHEN** power fails
- **THEN** the next launch opens the old or the restored vault, never a mix

#### Scenario: Newer format
- **WHEN** the backup came from a newer unsupported app version
- **THEN** the app explains this and changes nothing

#### Scenario: Newer live vault
- **WHEN** the live vault came from a newer app version
- **THEN** the app refuses to open it and changes nothing

### Requirement: Backup status

The app SHALL show the age and result of the last verified backup, and warn when none exists or it is over 7 days old.

#### Scenario: No backup
- **WHEN** records exist and no backup was verified
- **THEN** the app shows a warning with a backup action
