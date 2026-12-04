# Reset encryption keys and the opt-in recovery record

Status: ready-for-human
Blocked by: 13
Milestone: M6

## Goal

After a lost device the owner can move every remaining device to new keys, and users who opt in can recover without any device.

## Scope

- Re-key: new vault key and field key, generation G+1, SQLCipher rekey, re-seal every protected value, re-wrap every file key, upload new data and blob zones, then delete the old zones.
- A re-key record sealed under the old record key so online members pick up the new identity. Offline members must pair again and see a message saying so.
- Where the button lives depends on open question 13.
- Recovery record, off by default (open question 1): passphrase-wrapped vault identity with a higher Argon2 cost, a strength meter, and a clear warning that Apple could try to guess it.
- Restore from the recovery record on a new device with no other member.

## Acceptance criteria

- After re-keying on Mac A, Mac B (online) keeps syncing with no action; a device that was offline shows "Pair this device again".
- After re-keying, the old zones are gone and records under the old G fail to decrypt with the new keys.
- Every SSN and every document opens after re-keying.
- With the recovery record on, a fresh Simulator restores the vault from iCloud with the passphrase alone.
- Interrupting a re-key midway and restarting finishes or rolls back; it never leaves a half-keyed vault.

## Notes

Files: `src-tauri/src/vault/{mod.rs,crypto.rs,seal.rs,store.rs}`, `src-tauri/src/sync/{keys.rs,keyring.rs}`, new `src-tauri/src/sync/rekey.rs`, `src/lib/settings/` security page.
