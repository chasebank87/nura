# Sync Nura through CloudKit as encrypted per-row records merged per field

Status: proposed
Date: 2026-12-04
Spec: `spec.md` in this folder

The repo has no `docs/adr/` folder, so this ADR lives next to the spec. Move it to `docs/adr/0001-encrypted-row-sync.md` if the repo adopts ADRs.

## Context

The owner wants an iPhone and iPad companion with full parity, built as the iOS target of the same Tauri app, and kept in sync with the Mac through iCloud. Only ciphertext may reach iCloud, and Nura must encrypt on the device with keys derived from the vault, so client SSNs and Medicare IDs stay unreadable even without Advanced Data Protection.

Facts in the code that shaped the decision (paths under `src-tauri/src/`, commit 14b9f08):

- Sealed protected values and file keys are bound to `vault_id` (`vault/seal.rs:31-33`, `vault/store.rs:319-333`). A second device can only read them if it holds the same vault identity. A backup restore already gives another Mac the same identity (`vault/backup/restore.rs:226-246`).
- `version` is a per-device counter (`records/mod.rs:101, 116-118`). Two devices editing offline both reach n+1, so it can't order concurrent edits.
- The `change` table loses its images on every unlock (`records/mod.rs:273-284`), and several writes skip it: undo (`records/mod.rs:239, 248`), protected values (`records/protected.rs:119-168`), allowance (`records/allowance.rs:51-79`), `document_version` (`records/documents.rs:85-103`), settings, and FK cascades. It is not an operation log.
- `app::write` has no transaction of its own; it runs the closure and then `reminders::sync` (`app.rs:131-143`). `Batch` owns the transaction (`records/mod.rs:74-90`, commit at `:159-163`).
- Automatic rules write on every device as ordinary batches (`records/customers.rs:401-405`, `records/policies.rs:481-493`), and `evaluate_all` runs when the local day changes (`app.rs:58-74`). Their history rows get fresh random ids today.
- Apple's `encryptedValues` uses keys Apple holds unless the user has Advanced Data Protection (https://support.apple.com/guide/security/advanced-data-protection-for-icloud-sec973254c5f/web).
- CKSyncEngine needs iOS 17 and macOS 14, retries transient errors itself and leaves `serverRecordChanged` to the app (https://developer.apple.com/documentation/cloudkit/cksyncengine-5sie5.md, https://developer.apple.com/videos/play/wwdc2023/10188/).

## Decision

**Shared vault identity.** Every device holds the same `vault_id`, vault key and field key. Devices join by QR pairing (X25519 plus a one-time secret from the QR code, a confirmation code checked on both screens, and a CloudKit rendezvous record that expires in 5 minutes), with a backup file as the fallback. Vault keys never go into iCloud Keychain.

**One encrypted record per synced row.** Each record holds the row's full state and an HLC per column. Merge is per-field last-writer-wins on `(HLC, device_id)`. Each record also carries the last batch id and label, so receiving devices write "From <device>" receipts and Trash can restore by batch.

**Capture by triggers.** SQLite triggers on every synced table write a persistent `sync_row` entry (dirty flag and per-column HLCs from a Rust `nura_hlc()` function) inside the writing transaction. This catches every write path, including undo, protected values, allowance and FK cascades, and it commits atomically with the data.

**App-side encryption.** XChaCha20-Poly1305 under keys from HKDF over the vault key with a generation number in the label. The AAD binds vault_id, generation, zone, record name and format version. Record and zone names are HMACs, the plaintext is CBOR padded to size buckets, and every record has one opaque type. A keyring record encrypted under the sync key lists member devices and carries the passphrase wrap. A passphrase-wrapped recovery record is opt-in and off by default.

**Precomputed ciphertext and a locked-state inbox.** Nura encrypts a record when it stamps the row and puts the ciphertext in an outbox outside SQLCipher. CKSyncEngine can send while the vault is locked. Fetched records wait in an inbox until unlock. Swift callbacks never take the vault mutex.

**Rules for the hard cases.** Derived status columns are recomputed on each device, not synced (unless pinned). Automatic history rows get uuid v5 ids from the transition and the policy's dates, never the local date. A remote edit never takes a row out of Trash, and a live child under a trashed parent joins the parent's trash batch. Purges become permanent tombstones; an expiry purge loses to a later restore, a passphrase purge always wins. Unique-rule collisions go through one resolver built on the restore code (`records/trash.rs:103-150`). Clocks more than 24 hours ahead are parked.

**Transport.** CKSyncEngine on both platforms, the private database, one data zone and one blob zone. Document files upload byte for byte (they are already `NSFILE01` ciphertext) in 8 MiB chunks. The macOS minimum becomes 14.0.

## Alternatives considered

### Design B: encrypted operation log with checkpoints (rejected)

B captured changes by emitting operations from `Batch`, wrote them to an outbox in the same transaction, and synced an append-only log of encrypted operations. Periodic checkpoints (chunked snapshots) let new devices start without the whole log, and a compaction job, guarded by a lease, folded old operations into a new checkpoint. Multi-part batches applied all or nothing.

B scored 39 against A's 40 in the comparison. We rejected its sync model for these reasons:

- **Partial rows.** An operation carries only the changed fields. A device whose 30-day expiry already deleted a row gets only part of it back when another device restores it.
- **More ways to stall.** Every part of a multi-part batch must arrive before any of it applies, and compaction must finish correctly under a lease. A device offline for a long time needs a checkpoint plus every operation after it.
- **Missed write paths.** Emitting from `Batch` needs a hand patch for every path that bypasses `log` (undo, protected values, allowance, `document_version`, settings, drafts). The next path someone adds will be missed. Triggers catch them all.
- **Implementation risk.** Op log, checkpoints, compaction, a lease and all-or-nothing batches are each a separate source of bugs, on top of the parts both designs share.

B's strengths were its policies, not its sync model, and this decision keeps them: QR pairing instead of an always-on passphrase record in iCloud, no Keychain for vault keys, a keyring readable only by members, the locked-state inbox, `NSFileProtectionComplete` on the vault, Swift built by Xcode on iOS, derived columns recomputed locally, the trashed-parent rule, golden format fixtures, and the device-id check against a `ThisDeviceOnly` Keychain nonce. B's checkpoint chunks hid the row count better than one record per row; that leak is accepted (see consequences).

### Design A as first written

A is the base of this decision, with three changes:

- A stamped rows at the end of `app::write` into a TEMP table. That runs after `Batch` commits, so a crash between commit and stamp loses the edit with no report. Triggers writing a persistent table fix it.
- A built automatic history ids from the local date. A Mac and an iPhone in different time zones near midnight would write two ids for one status change. Ids now come from the policy's dates.
- A kept a passphrase-wrapped identity in iCloud by default and offered iCloud Keychain, and it kept keys in memory for up to 15 seconds in the background with the vault at `CompleteUntilFirstUserAuthentication`. Those policies are replaced by B's.

### Apple `encryptedValues` and Advanced Data Protection

Rejected as the security boundary. Without ADP, Apple holds the keys, and the owner can't require every user to turn ADP on. `CKRecord.Reference` and record names are never encrypted (https://developer.apple.com/documentation/cloudkit/ckrecord/encryptedvalues.md).

### cr-sqlite or Automerge

cr-sqlite's compatibility with SQLCipher is undocumented, its maintenance status is unclear, and it would replace Nura's batch, receipt and undo model (https://github.com/vlcn-io/cr-sqlite). Automerge is heavy per record for a store of scalar form fields (https://crates.io/crates/automerge). Either may come back later for free-text notes.

### Vault key in iCloud Keychain

Rejected. Keychain items are end-to-end encrypted, but anyone who takes over the Apple ID and knows one device passcode gets the vault key through keychain recovery (https://support.apple.com/guide/security/escrow-security-for-icloud-keychain-sec3e341e75d/web).

### Sync only while unlocked, no outbox outside SQLCipher

Simpler, but iOS suspends the app soon after it goes to the background, and the vault locks then. Edits made just before switching apps would wait until the next unlock to leave the device. Precomputed ciphertext lets the engine send them without keys.

## Consequences

Good:

- A dropped, repeated or reordered record fixes itself, and a stale device fetches current state only. There is no compaction or checkpoint to maintain.
- Every write path is captured, including ones added later, and a test enforces it.
- Sealed values, match tags and file wraps work on every device unchanged.
- iCloud holds only padded ciphertext under opaque names. The only way to get vault keys into iCloud is the opt-in recovery record.
- Undo and receipts keep working per device, and remote changes show as "From <device>" in history.

Costs and risks:

- Apple can see the number of records (roughly the number of rows), their padded sizes and when they change.
- The first upload is one record per row. For a large vault that is tens of thousands of records and may take a while on first sync.
- Purged rows leave permanent tombstones. They are small but never go away.
- Concurrent edits to the same field keep only the later one, including JSON lists and free-text notes. A list addition on two offline devices can lose one item.
- Losing every device with the recovery record off means restoring from a backup file. Losing the passphrase and every device loses the data, as today.
- The macOS minimum rises to 14.0.
- Re-keying uploads the whole vault again under a new generation, and devices offline during it must pair again.
- Schema changes to synced tables must be additive from now on.
- Applying fetched changes on iOS waits for unlock, so reminders on the phone can be stale until the user opens Nura.
- Several assumptions are untested until the M0 spikes: pushes under tao's app delegate, asset skipping per zone, CloudKit on the Developer ID build, and Argon2 memory on older iPhones.
