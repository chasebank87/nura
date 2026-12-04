# Spec Delta

## Purpose

Keeps all app data encrypted on the Mac, and controls how the user unlocks, locks and recovers it.

## ADDED Requirements

### Requirement: First-run setup

The app SHALL create an encrypted vault before it accepts any record, and SHALL require a recovery passphrase of at least 14 characters.

#### Scenario: Create a vault
- **WHEN** the user enters a matching passphrase twice and confirms that a lost passphrase can't be reset
- **THEN** the app creates the vault, unlocks it and offers Touch ID setup

#### Scenario: Weak passphrase
- **WHEN** the passphrase is shorter than 14 characters or is in the bundled list of common passwords
- **THEN** the app explains the problem and creates no vault

#### Scenario: Interrupted setup
- **WHEN** setup stops before it finishes
- **THEN** the next launch offers setup again and no partial vault is opened

### Requirement: Encryption at rest

The app SHALL encrypt every record, search index, document and setting that holds user data with authenticated encryption.

#### Scenario: Inspect app files
- **WHEN** synthetic customer values are saved and every app file, log and temporary file is searched for them
- **THEN** no file contains any of those values

#### Scenario: Tampered data
- **WHEN** a byte of the main database or a document is changed
- **THEN** the app reports damage, does not show the altered content as valid, and offers restore

#### Scenario: Missing key
- **WHEN** someone copies the app folder to another Mac without the recovery passphrase
- **THEN** the app can't open the vault

### Requirement: Hardware-bound Touch ID

The app SHALL use a Secure Enclave key that requires a fingerprint match to release the vault key. A local authentication result alone SHALL NOT unlock data.

#### Scenario: Successful touch
- **WHEN** an enrolled user touches the sensor
- **THEN** the app opens the vault

#### Scenario: Bypass the prompt
- **WHEN** the app is changed to skip its biometric check
- **THEN** the vault key stays unavailable

#### Scenario: Cancel or fail
- **WHEN** the user cancels Touch ID or it fails
- **THEN** the vault stays locked and passphrase entry is available

#### Scenario: No Touch ID
- **WHEN** the Mac has no usable sensor
- **THEN** the app offers only the passphrase and does not claim Touch ID protection

### Requirement: Fingerprint enrollment changes

The app SHALL stop accepting Touch ID after the Mac's enrolled fingerprints change, until the user unlocks with the passphrase and enables it again.

#### Scenario: New fingerprint
- **WHEN** a fingerprint is added in System Settings
- **THEN** the next unlock requires the passphrase and then offers to enable Touch ID again

### Requirement: Passphrase unlock

The app SHALL unlock with the recovery passphrase without network access, and SHALL delay repeated failures.

#### Scenario: Correct passphrase
- **WHEN** the user enters it
- **THEN** the app opens the vault

#### Scenario: Repeated failures
- **WHEN** five wrong passphrases are entered in a row
- **THEN** each next attempt waits longer, up to 60 seconds, and restarting does not clear the wait

### Requirement: Change credentials

Changing the passphrase SHALL require the current one or a fresh Touch ID check. Turning Touch ID on SHALL require the passphrase. The user SHALL be able to turn Touch ID off after unlocking.

#### Scenario: Change passphrase
- **WHEN** the user enters the current passphrase and a valid new one
- **THEN** only the new passphrase opens the current key file, and no document is encrypted again

#### Scenario: Interrupted change
- **WHEN** power fails during the change
- **THEN** either the old or the new passphrase opens the vault

#### Scenario: Older backup
- **WHEN** the user changes the passphrase
- **THEN** the app warns that the old passphrase still opens earlier backups and old copies of the key file, and asks for a new backup

#### Scenario: Forgotten passphrase
- **WHEN** the user knows no passphrase but passes Touch ID
- **THEN** the user can set a new one

#### Scenario: Passphrase check
- **WHEN** 30 days pass since the passphrase was last entered
- **THEN** the app asks the user to enter it or set a new one, and shows when it was last confirmed

### Requirement: Automatic lock

The app SHALL lock after an idle time, and at once on system sleep, screen lock, user switch or quit. The idle time SHALL default to 5 minutes and allow 1 to 30 minutes.

#### Scenario: Idle
- **WHEN** no keyboard or pointer input reaches the app for the set time
- **THEN** the app locks even if a document is open

#### Scenario: Sleep
- **WHEN** the Mac sleeps
- **THEN** the app is locked before data is visible after wake

#### Scenario: Unsaved form
- **WHEN** the app locks while a form has changes
- **THEN** the encrypted draft made as the user typed is restored after unlock, losing at most the last second, and protected values in it are masked

#### Scenario: Long operation
- **WHEN** the user's backup or restore is running
- **THEN** idle lock waits up to 2 hours behind a page that shows progress only, and sleep, screen lock and Lock still act at once

### Requirement: Manual lock

The app SHALL provide a Lock command in the menu, the sidebar and the keyboard shortcut Control-Command-L.

#### Scenario: Lock now
- **WHEN** the user chooses Lock
- **THEN** record content leaves the screen and data commands fail until unlock

### Requirement: Locked state

While locked, the app SHALL show no record name, count, title, preview or search result, and SHALL refuse every data request. Notifications scheduled before locking follow the network-privacy rules.

#### Scenario: Request while locked
- **WHEN** the interface asks for a customer
- **THEN** the request fails without customer data

#### Scenario: App switcher
- **WHEN** the app is hidden behind the lock page
- **THEN** window previews and the window title show no record data

### Requirement: Protected fields

The app SHALL hide SSN and Medicare ID by default and SHALL require a fresh Touch ID or passphrase check for each reveal.

#### Scenario: Reveal
- **WHEN** the user passes the check for one field
- **THEN** only that field appears, for at most 60 seconds

#### Scenario: Navigate away
- **WHEN** the user leaves the record or locks the app
- **THEN** the value is hidden at once

#### Scenario: Copy
- **WHEN** the user copies a revealed value
- **THEN** the app clears it from the clipboard after 30 seconds if it is still there, keeps it off the user's other devices, and asks clipboard history tools to ignore it

#### Scenario: Normal copy
- **WHEN** the user presses Command-C on a revealed value
- **THEN** nothing is copied outside the timed copy action

#### Scenario: Failed check
- **WHEN** the check fails
- **THEN** the app shows no part of the value beyond the last four characters

#### Scenario: Restored on another Mac
- **WHEN** the passphrase opens a restored vault
- **THEN** protected values can be revealed with that passphrase

### Requirement: Integrity

The app SHALL check the vault when it opens and SHALL refuse writes when it finds damage.

#### Scenario: Damaged vault
- **WHEN** the check fails
- **THEN** the app stays read-only or locked, explains what it found and offers restore
