# Join a device by QR pairing, plus the keyring and device identity

Status: ready-for-human
Blocked by: 09
Milestone: M2

## Goal

A second device gets the vault identity from an existing device without the vault key ever sitting in iCloud in a form someone can attack.

## Scope

- Member device: "Add a device" shows a QR code with a one-time 256-bit secret, an ephemeral X25519 public key and a pairing id.
- New device: scans the code (camera on iOS; on a Mac, the user types a short form of it or uses a backup file), writes its ephemeral key to a rendezvous record that expires in 5 minutes.
- Both screens show a 6-digit code derived from the transcript. The member device asks the user to confirm it matches, then seals the vault identity (without `touch`) to the new device.
- The new device writes `keys.json`, asks for the passphrase once to confirm, and starts sync.
- Keyring record encrypted under the record key: member devices (random id, name, platform, added HLC) and the current passphrase wrap. A passphrase change (`src-tauri/src/vault/mod.rs:88-97, 346-355`) updates it, and other devices pick up the new wrap.
- Device id stored in the vault and checked against a `ThisDeviceOnly` Keychain nonce on unlock. On mismatch the device takes a new id and joins as a new member.
- Joining by backup file: after a restore, the device finds the existing zone and joins.
- Settings lists member devices and lets the user remove one from the list.

## Acceptance criteria

- Pairing two Macs end to end works and the new Mac shows every customer and opens an SSN.
- A wrong confirmation code, a rendezvous older than 5 minutes and a second use of the same QR code each fail with a clear message.
- The rendezvous record is deleted after success or expiry.
- A vault folder copied to another Mac by hand gets a new device id on first unlock.
- A passphrase change on Mac A lets Mac B unlock with the new passphrase after sync.

## Notes

Files: new `src-tauri/src/sync/{pairing.rs,keyring.rs,device.rs}`, `src-tauri/src/vault/mod.rs`, `src-tauri/src/vault/backup/restore.rs`, `src-tauri/swift/Sync.swift` (rendezvous record, Keychain nonce), new `src/lib/settings/Devices.svelte`.
