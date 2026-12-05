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

## Comments

### 2026-12-05, agent: built (commit 20473a4)

What I built:

- `keys.json` carries `generation` (missing means 1). `Vault::current_sync_keys` replaces every `FIRST_GENERATION` use outside tests, so pairing, joining, the worker and documents all use the vault's own generation.
- `vault/rekey.rs`: a reset stages everything in `vault.rekey/` beside the vault. The records are copied under the new database key with `sqlcipher_export`. Every protected value and `protected_undo` entry is opened with the old field key and sealed again to the new one, with new match tags. Every `document_version` file key and scan page key is wrapped again (the files don't change), and the new wraps get new clocks. Update snapshots are exported under the new key, and the new `keys.json` is written last. Writing `ready.json` is the commit point. `recover` moves the files into the vault (`keys.json` last) and points `sync/` at the new zones. It runs at launch and before each unlock, so a crash finishes the reset or, without `ready.json`, removes the staging folder. The passphrase stays the same. Touch ID gets new wraps on the resetting device.
- `sync/rekey.rs`: `reset` refuses without sync (`off`), while a reset or restore runs (`busy`), and while documents from other devices aren't downloaded here (`files`), since the old blob zone goes. Before committing, it claims the reset with the re-key record in a fixed keys zone, under `HMAC(old name key, "rekey")`, sealed under the old record key. The record holds the new identity, the new vault key, the device id and an expiry one day out. A record from another device refuses the second reset (`taken`). After the commit, every row, the keyring, the header and every file go to the new zones. Once nothing is left to send, the worker deletes the old data zone and then the old blob zone. It deletes the re-key record a day later.
- Following: `Sync.swift` no longer makes a deleted zone again. A zone deleted with reason "deleted" (engine event, `pullData` or a send that finds it gone after this device read it) goes to Rust as `ZONE_DELETED` or the new `ZONE_BLOB_DELETED`, kept in `sync/zone-gone`. The worker reads the re-key record under its own keys. If the record is there and still valid, it takes the new keys with no passphrase: same staging and commit, with its own file keys wrapped again, its protected clocks cleared so the resetting device's sealed values win, and every row sent again. Otherwise the transport stops with `pair_again`. A blob zone deleted with no reset behind it still makes every file go up again. An encrypted-data reset by Apple still sends everything again.
- Pair again: Settings > Sync shows "The encryption keys were reset on another device while this Mac was offline..." and a passphrase form. `sync_pair_again` moves the vault to Replaced vaults (kept 30 days) and restarts the window at Setup. Turning sync on in that state is refused (`moved`).
- `sync/recovery.rs`: off by default. Turning it on checks the passphrase and refuses one the meter calls weak. The record holds `keys.json` without Touch ID, encrypted with XChaCha20-Poly1305 under Argon2id at 256 MiB and 10 iterations (`Kdf::strong`, more than 3 times a normal wrap, still inside what an iPhone 12 opens). It lives in the keys zone under a fixed name. The keyring carries the on or off flag. A passphrase change or a reset with recovery on writes the record again, and a failed write shows in Settings. Restoring from it goes through the delay rules, then `join_finish`. Setup's "Join a vault" offers "Restore from iCloud" only when the record exists.
- UI: Security shows "Encryption keys" and "iCloud recovery" only while sync is on, so Mac users who never turned sync on see nothing new. The reset form lists what happens (re-upload, a day to follow, Touch ID or Face ID to set up again on the other devices, pairing again after that, old backups turn sync off when restored, and removal from the Apple Account as the real revocation), and needs the passphrase and a checkbox. With documents missing, it offers "Download all documents". The recovery form warns that anyone with the copy, Apple included, can guess offline, and shows a strength meter (`strength.ts`, the same rule as Rust).

Test evidence:

- `cargo test`: 682 passed, 0 failed, 8 ignored. New in `sync::rekey_tests` (Macs with real vault folders, the fake cloud, the record and blob stand-ins, an in-memory keys zone):
  - `an_online_mac_follows_a_key_reset_and_one_that_was_offline_pairs_again` (acceptance 1 to 3): after A resets, the SSN and the document open on A. A retires both old zones, and the new blob zone holds the pieces. An old-generation record fails with `Damaged` under the new keys. B follows with no action, opens the SSN and the document, and edits cross both ways. After a day the re-key record is gone. C, offline the whole time, gets `pair_again`, sets its copy aside, joins again and gets everything under G=2.
  - `a_device_that_comes_back_within_the_day_still_follows`: an edit C made offline reaches A and B after C follows.
  - `a_reset_needs_the_passphrase_icloud_and_every_document_here_and_one_device_wins`: wrong passphrase and no iCloud change nothing. An on-demand device with an undownloaded document is refused until `want_all` brings it down. A second reset of the same keys gets `taken` and then follows. A reset during a reset gets `busy`.
  - `a_reset_cut_short_anywhere_finishes_or_rolls_back` (acceptance 5): a crash before the commit point leaves the old vault. A crash after 0, 1, 2 or 3 moves finishes at the next launch with the new generation, a readable SSN, readable documents and the new zones.
  - `the_recovery_record_restores_the_vault_on_a_new_device_with_the_passphrase_alone` (acceptance 4 on the fake cloud): off by default, iCloud sees no identity, a wrong passphrase is refused, an empty device restores and opens the SSN and document. After a reset and a passphrase change the record still restores. Off deletes it.
  - `a_weak_passphrase_cannot_turn_the_recovery_record_on`, plus unit tests in `recovery::tests`.
  - As a check of the checks, skipping the re-seal and the re-wrap failed 4 of the 6 tests.
- `cargo clippy --all-targets -D warnings` with and without `--features live`, `cargo fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (97 pass, new `strength.test.ts`) are clean. `tauri ios build --target aarch64-sim --debug` and `scripts/mac-sync-dev.sh` built.

Live, four copies of the dev build on this Mac's iCloud with separate `NURA_DATA_DIR`, driven by `live.rs` (new commands `reset`, `keys`, `zone_count`, `recovery_on`, `recovery_off`, `recovery_restore`, `pair_again`):

- A made a vault with an SSN and a 300 KB document. B and C paired. I stopped C, then reset the keys on A. A moved to G=2, sent everything and deleted the old zones about 5 seconds later. Listing either old zone then failed, and the new blob zone held the piece. B followed about 27 seconds later, opened the SSN and had the document with the same sha256. A customer added on B reached A in about 30 seconds.
- C, started again within the day, followed about a second after its unlock and had everything.
- A turned recovery on. A fifth, empty copy refused a wrong passphrase, then restored from iCloud with the passphrase alone. It had both customers and the SSN at G=2. Recovery off afterwards.

Pending beta:

- "A device that was offline shows Pair this device again" with real time: tested with the fake cloud past the one-day expiry. The live run only covered a device that came back within the day.
- "A fresh Simulator restores the vault from iCloud": the Simulator has no CloudKit with Advanced Data Protection. Tested on the fake cloud and live with a fresh Mac copy. A real iPhone or iPad is the beta check, along with an iPhone following a reset.

Left open:

- Medium: the re-key record holds the new vault key under the old record key for a day. Any device with the old keys that can reach the iCloud account in that window can follow, as the spec accepts. The field key isn't in it, so SSNs need the passphrase.
- Medium: an SSN or Medicare ID saved on a following device between the reset and the moment it follows is dropped there, because that device can't seal to the new field key without the passphrase. The same goes for a protected value that only that device ever had.
- Medium: the worker holds the vault during the re-key record fetch and the zone deletions (up to 30 seconds each), and the recovery commands hold it during the strong Argon2 run and the CloudKit write. These are rare calls.
- Medium: the old data zone stays until the resetting device has sent everything. If that device is lost before then, the others keep syncing on the old zone and never follow.
- Low: backups and replaced vaults from before a reset hold the old identity. Restoring one stops sync with `other_vault`, as the warning says.
- Low: following devices need Touch ID or Face ID set up again, which Security already prompts for.
- Low: the strength meter is a rough, cautious estimate, not zxcvbn.

OCR delegate review (workspace): 31 reviewable files, all reviewed. `blob_tests.rs`, `transport_tests.rs`, `rekey_tests.rs` and `strength.test.ts` were excluded by default. Fixed during the review (Medium): if the swap failed after the commit point while the app kept running, an unlock could read the old `keys.json` against the new database. Unlock now finishes a committed reset first. No Critical or High findings.

### 2026-12-05, independent review (commit 1a46d01)

Fixed (each with a test in `sync::rekey_tests`, and each test fails with its fix taken out):

- Critical: after a reset, the keyring still carried the last passphrase wrap of the old keys. A device that joined afterwards, or any device whose own wrap was older, took it into `keys.json` and then could not unlock with the passphrase. This happened whenever the passphrase had changed since sync was turned on, or ticket 13's Argon2 cap had rewritten a wrap. `stage` now writes the new wrap into the staged keyring with a newer clock. Test: `after_a_reset_every_device_still_unlocks_with_the_passphrase`.
- High: the old Swift transport kept running while the sync folder was replaced. Its last pull could report "zone deleted" into the new folder, and the next pass then found no re-key record under the new keys and asked a device that had just followed to pair again. It could also write its old change token and engine state into the new folder, or mark a new-generation record as sent. Fixes: `Callbacks` now goes through a `Gate`, and `ns_sync_halt` closes it before `recover_until` replaces the folder, so the old transport stops calling Rust and writing files. `ns_sync_start` skips a start that was asked for before a later halt or start. `pass` also checks with `ns_zone_exists` that the zone this device uses now is really gone before it follows or stops. Test: `a_late_zone_note_from_the_old_transport_never_makes_a_follower_pair_again`.
- High: a following device marked every row to send, including protected values still sealed to the old field key. A device without that row stored a value that no device could open. A follower now keeps those rows to itself. Test: `a_follower_never_sends_a_value_sealed_to_the_old_field_key`.
- High: `recover` treated any failure to read `ready.json` as "not committed" and deleted the staging folder. On an iPhone the vault folder is `NSFileProtectionComplete`, so a push launch while the device is locked would throw away a committed reset that was half moved, and the vault would be left half-keyed. Only a missing file counts as uncommitted now. `Vault::new` ignores a recover error, and the unlock that follows finishes the reset. Test: `a_committed_reset_that_cant_be_read_yet_waits_for_the_unlock`.
- Low, fixed in passing: `pass` cleared the zone-gone note before following, so a failed follow wasn't retried until the next pull noticed again. The note is now cleared after the follow succeeds.

Left open:

- Medium: a device that has no data token yet and sends into a deleted zone makes it again (`zoneMissing` in `Sync.swift`). A device that pairs from a member still on the old keys during the day after a reset can bring back an old zone. With the zone back, the new `zone_exists` check stops other old-key devices from following until the zone goes.
- Medium: every device that follows sends every file it holds to the new blob zone again. The server answers "already there", but only after the upload, so N devices upload each document N times. iPhones on cellular will feel it.
- Medium: an offline edit to an SSN made on a following device before it follows is lost, and a value only that device had stays unreadable there. This is the earlier Medium, now without the spread to other devices. Asking for the passphrase once after following and sealing again would keep them.
- Medium: an offline passphrase change on a following device made before it follows is replaced by the resetting device's passphrase.
- Low: at launch, a reset finished by `Vault::new` starts a transport before `bridge::launch` installs the link. The launch's own start takes over at once (the start epoch skips the first), so nothing is lost.

Test results: `cargo test` 686 passed, 0 failed, 8 ignored. `cargo clippy --all-targets -D warnings` (with and without `--features live`, and for `aarch64-apple-ios-sim`), `cargo fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (97 pass) are clean. `tauri ios build --target aarch64-sim --debug` and `scripts/mac-sync-dev.sh` built.

Live on this Mac's iCloud, three copies with separate `NURA_DATA_DIR`: A made a vault with an SSN and changed the passphrase, then B paired. A reset the keys, and B followed in about 16 seconds. B showed no problem over the next 2 minutes. Edits from A and B crossed. C paired with A after the reset. All three had 3 customers and a readable SSN. B and C locked and unlocked with the passphrase.

OCR delegate review (workspace): 6 reviewable files, all reviewed. `rekey_tests.rs` was excluded by default. No Critical or High findings in the fix.
