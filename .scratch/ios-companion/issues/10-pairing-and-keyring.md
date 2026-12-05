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

## Comments

### 2026-12-05, agent: built (commit afee582)

What I built:

- `sync/pairing.rs`: the protocol, with the rendezvous behind a `Rendezvous` trait. The member's pairing code is `NURA1` plus uppercase hex (QR alphanumeric mode): version, a 16-byte pairing id, a 256-bit one-time secret, the member's ephemeral X25519 key and the time. The new device writes a hello record (its ephemeral key, then its name and platform sealed under a key from the secret). Both sides derive the 6-digit code and the session key with HKDF over X25519 plus the secret, salted with the transcript hash (id, both keys, time, hello). The user types the code shown on the new device into the member. A match seals `keys.json` without `touch` (XChaCha20-Poly1305, AAD bound to the transcript) into a seal record. The new device still needs the passphrase to open it, and the passphrase check counts toward the usual delay rules.
- Rendezvous: one CloudKit zone in the private database, named by a fixed hash, with record names `HMAC(secret, purpose | id)`. The new device deletes the seal as soon as it reads it. The hello stays until the code expires, so a second use of the code finds the name taken (`pair_used`). The member deletes both records at expiry: the open pairing on its next poll, ended pairings through the worker (`pairing::retire` and `tidy`), and anything a quit left behind through a sweep at launch and at each new code (records older than 5 minutes).
- Failures: a wrong code ends the pairing on both sides (`pair_wrong_code` on the member; the new device gets a sealed refusal, `pair_refused`). An old code fails with `pair_expired` on both sides. A reused one fails with `pair_used`. Each has its own plain message (`sayPairing`).
- `sync/keyring.rs`: the keyring record (name `HMAC(name key, "keyring")`, sealed under the record key and padded like any record). It holds members by device id (name, platform, added clock, change clock, removed flag) and the passphrase wrap with its clock. It merges per entry by clock, keeps unknown fields, and goes through the outbox and inbox like the header. Turning sync on puts no wrap in it, so an old wrap (for example from a restored backup) never goes over a newer one. A passphrase change or reset with sync on writes the new wrap. The worker hands a newer wrap to `Vault::adopt_wrap`, which keeps Touch ID and checks the Argon2 bounds. Receipts now name the sending device from the keyring.
- `sync/device.rs`: a random nonce in the vault (`sync_device`) and in this device's Keychain (`AfterFirstUnlockThisDeviceOnly`, data protection keychain, `kSecAttrSynchronizable` false, never iCloud Keychain), checked at every unlock with sync on. The Keychain item is named by vault id plus a hash of the vault folder. A mismatch gives the vault a new device id and nonce, and it joins the keyring as a new member. A build without the iCloud entitlement skips the check. The live run showed why the folder belongs in the name: two folders of one vault on one Mac kept taking each other's nonce.
- `Vault::join` and `commands::join_finish`: the new device writes `keys.json`, makes an empty `records.db`, turns on sync without stamping anything (`sync::enable_joined`), clears any old `sync/` state and starts the transport on the member's zones. Its default plan and activity types carry no clocks, so the member's edits to them win (tested).
- Joining by backup: restoring a backup and turning on sync uses the same zone names, and `turn_on` now enters this device in the keyring and runs the device check, so the restored copy gets its own id.
- UI: Setup shows "Join a vault" (pairing code or backup) when the build can reach iCloud, and keeps "Restore a backup" otherwise, so the release build looks the same. `Join.svelte` takes the code by paste or a text file (the camera is ticket 18). Settings > Sync shows `Devices.svelte` once sync is on: the device list with Remove, and "Add a device" with the QR code (drawn from the `qrcode` crate's module grid, no image features), the text, Copy, and the code entry.
- Swift (`Sync.swift`): `ns_pair_put/get/delete/sweep`, `ns_nonce_get/set` and `ns_device_name`. Calls wait for CloudKit up to 30 seconds off the main thread.
- `live.rs` (feature `live`, never in a release build) drives the two-Mac check through the same functions the commands call. `scripts/mac-sync-dev.sh` takes `NURA_FEATURES=live`.

Test evidence:

- `cargo test`: 644 passed, 0 failed, 7 ignored. New: `pairing::tests` (7: identity after confirmation and seal deleted; wrong code ends both sides and never reads the identity; expiry on both sides deletes the records; second use fails during and after success; a forged hello or changed seal is refused; code text round trip; ended pairings cleaned at expiry; QR), `keyring::tests` (3), `device::tests` (1), and `pairing_tests` (4, two Macs with real vault folders, the fake cloud and the stand-in engine): a paired Mac gets every customer and opens the SSN, keeps the member's edit to a default type and stamps nothing; a passphrase change on A unlocks B with the new one after sync; a folder copied to another Mac, and a second folder on the same Mac, each get a new device id while the original keeps its own; a member with sync off offers nothing. In one full run `sync::tests::capture_keeps_writes_fast` (a CPU-time ratio test) failed under load. It passed alone 3 of 3 times and in the earlier full run.
- `clippy --all-targets -D warnings` with and without `--features live`, `fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (89 pass) are clean. `tauri ios build --target aarch64-sim --debug` and `scripts/mac-sync-dev.sh` succeeded. Homebrew's `node` broke during the session (missing `libllhttp.9.4.dylib`), so both builds ran with a `node` symlink to `bun` from a lease.

Live, two (and three) copies of the dev build on this Mac's iCloud with separate `NURA_DATA_DIR`, driven by `live.rs`:

- Pairing end to end through the CloudKit rendezvous: offer to `finish` took about 6 seconds. 20 seconds later the new copy had both customers, opened the SSN (`ssn_ok: true`), listed 2 devices, had nothing pending and its own device id. The member listed 2 devices after its next 60-second pull.
- Wrong code: `pair_wrong_code` on the member, `pair_refused` on the new device. The hello and the refusal were gone 15 seconds after the code expired (worker cleanup).
- Second use after success: `pair_used`.
- Expiry: after 5 minutes, `pair_expired` on both and on a new join, and both records were gone.
- Relaunch sweep deleted hellos left by earlier pairings.
- Passphrase change on A: about 80 seconds later B refused the old passphrase and opened with the new one, with the SSN still readable.
- Device ids and the Keychain nonce stayed the same across relaunches (`nonce_match: true`).

Pending beta:

- "A vault folder copied to another Mac by hand gets a new device id": a second Mac has its own Keychain. Tested with the fake Keychain per machine and, live, as a second folder on this Mac. The real other-Mac run needs a second Mac.
- The camera scan of the QR code (ticket 18) and pairing an iPhone or iPad (the Simulator has no CloudKit with Advanced Data Protection).
- Pairing two physical Macs (Universal Clipboard or a text file carries the code between them).

Left open:

- Medium: if `join_finish` fails after `Vault::join` made the vault (for example a full disk while starting sync), the device has an empty vault with sync off. Turning sync on from Settings would then seed its default types with fresh clocks. Delete the data folder and join again for now.
- Medium: when a CloudKit call takes more than 30 seconds, Rust treats it as offline while the call may still finish. A late hello or seal then waits for expiry, and the user starts again.
- Removing a device only takes it off the list, as the spec says. Revocation is re-keying (ticket 19).
- The live runs left test zones from these vaults in the development iCloud environment and a few nonce items in this Mac's data protection Keychain (service `com.chasebank87.nura.device`).

OCR delegate review (workspace): 28 reviewable files, all reviewed. `Cargo.lock`, `transport_tests.rs` and `pairing_tests.rs` were excluded by default. Fixed during the work (High): the Keychain nonce was named by vault id only, so two folders of one vault on one device took a new device id at every unlock. No other Critical or High findings. The two Medium items above are still open.

### 2026-12-05, independent review (agent, commit 523ca30)

Reviewed with tickets 11 and 12. The one High finding and the test results are in ticket 12's Comments. Nothing in ticket 10's code needed a fix at High or above.

Open, Medium:

- A keyring wrap that `adopt_wrap` refuses is never tried again. `keyring::receive` saves the merged keyring before the worker calls `adopt_wrap`, and the worker ignores its error. If the write of `keys.json` fails, the app quits in between, or the other device used Argon2 settings outside this build's bounds (ticket 13 plans other settings on iOS), the keyring already holds the new wrap. The next copy compares equal, so this device keeps the old passphrase until the next change. The worker could compare the keyring's wrap with `keys.json` at each unlock and adopt it then.
- A keyring change can be lost in a crash. `keyring::flush` writes the outbox file without a disk flush and clears `dirty` at once. `outbox::check` only looks at rows, so a lost keyring file (a passphrase wrap or a new member) waits until the next keyring change.
- A keyring entry or wrap with a clock more than a day ahead is merged anyway. `receive` doesn't observe such clocks but `merge` still takes them. A device with a clock two days fast that changes the passphrase wins over later changes from devices with correct clocks. Those devices then go back to the earlier passphrase. The spec parks records more than 24 hours ahead.
- Pairing calls hold the vault while CloudKit answers. `sync_pair_offer` passes `&s.vault()` to `offer_start`, which deletes the previous offer's seal (up to 30 seconds), and `sync_pair_join` holds the vault through the hello save. Every other command waits that long. `confirm_offer` already reads the identity first and lets go.
- On iOS, `ns_device_name` uses `DispatchQueue.main.sync` from the worker or a command thread, and the callers hold the vault (`device::check` and `keyring::enter` during unlock). If the main thread waits for the vault, for example to lock on going to the background in ticket 13, the app deadlocks. It can't happen yet, because `ns_sync_available` is false on iOS. Ticket 13 should read the name on the main thread once and cache it.

Open, Low:

- `Ticket::encode` builds the pairing text through a plain `String` from `hex::encode_upper`, which isn't wiped. The text goes to the page anyway.
- A device that someone removed from the list can't be added back. `enter` keeps the `removed` flag, and the device keeps syncing.
- Pairing, the keyring and the device check use `FIRST_GENERATION` everywhere. Ticket 19 has to carry the generation in the sealed identity and in the keyring.
- `Host.current().localizedName` on the Mac can do a slow name lookup. It runs under the vault lock the first time a device enters the keyring.

Checked and fine: the confirmation code comes from X25519 plus the QR secret over a transcript of the id, both keys, the time and the hello, and it is compared in constant time. A wrong code ends the pairing on both sides, so a guess gets one try. Only a device that read the code can write a hello, because the hello is sealed under a key from the secret. The sealed identity is `keys.json` without Touch ID, so it holds only passphrase-wrapped keys, and the new device still needs the passphrase. Ephemeral keys, the shared secret and the session key are wiped on drop (`x25519-dalek` with `zeroize`, `Zeroizing` elsewhere). CloudKit sees the joining device's public key, record names that are HMACs under the secret, and sealed bytes. The device name and the keyring are sealed. Nothing logs keys, names or contents. With sync off, `device::check` returns before it touches the Keychain, `note_wrap` writes nothing, and Setup keeps "Restore a backup" in a build without iCloud.
