# Design

## Context

See `proposal.md` for motivation.

A test on the target Mac established three facts:

- A CryptoKit Secure Enclave key with `.privateKeyUsage` and `.biometryCurrentSet` can be created and reloaded from its 569-byte data representation in an unsigned-identity binary.
- Using that key without user interaction fails with LocalAuthentication error -1004.
- Adding a data-protection keychain item fails with -34018 because the binary lacks an entitlement.

The test did not perform a successful Touch ID unlock. Task 2.2 covers it.

The user decided three points: no AI in v1, CMS files for plan data, and expected money instead of a payment ledger.

## Goals / Non-Goals

**Goals:**

- A stolen disk, backup or Time Machine copy reveals no customer data.
- The key is released by hardware after a fingerprint match, not by an `if` in app code.
- Any save either completes or leaves the stored record unchanged.
- The UI never shows a value the app can't compute.

**Non-Goals:**

- Protection from malware running as the user. It could read an unlocked app or show its own Touch ID prompt using the unsigned build's key blob.
- Revoking a leaked passphrase against old copies of the key file or old backups.
- Reproducing the screens or API shapes of an online app.
- Regulatory certification. The design does not claim HIPAA compliance.

## Decisions

### 1. Tauri 2 stable with one Rust core

The webview renders. Rust owns keys, storage, rules and file access through narrow typed commands. Tauri 3 is still an alpha, so it is not used. SvelteKit runs as a static SPA because there is no server.

### 2. SQLCipher for records

Use `rusqlite` with bundled SQLCipher, foreign keys on, WAL, and `temp_store=MEMORY`. Numbered migrations run in transactions, after a verified local encrypted snapshot. Keep one snapshot for 7 days. Set `synchronous=FULL`, `fullfsync=ON` and `checkpoint_fullfsync=ON`, and checkpoint with TRUNCATE on lock. A damaged WAL can drop recent commits without an error, so tamper detection covers the main database only.

Alternative: encrypt single columns in plain SQLite. Rejected because names, notes and search indexes would stay readable.

### 3. Encrypted file store

Each document gets a random key wrapped by the vault key. Content is stored in authenticated chunks using XChaCha20-Poly1305. Each chunk binds the file ID, chunk number and final-chunk marker, so reordering and truncation fail. File names on disk are random.

Writes go to a temporary ciphertext file, then `F_FULLFSYNC`, rename, a directory flush and a database commit. Staged files have their own directory. After unlock and a passed integrity check, unreferenced files move to quarantine for 30 days. Only unfinished temporary files and committed purges are removed at once. Cleanup is skipped after a snapshot restore.

### 4. Key hierarchy

A random 256-bit vault key is created once. HKDF derives separate database, file and backup keys from it. Two wrapped copies exist:

1. **Touch ID:** a Secure Enclave P-256 key agreement key with `.biometryCurrentSet`. A fresh ephemeral key pair and HKDF produce the AES-256-GCM wrapping key.
2. **Recovery passphrase:** Argon2id, with at least 256 MiB of memory and a random salt. Parameters are stored with the wrapped key.

The key file holds public parameters, the Secure Enclave blob and wrapped keys. It binds a version and vault ID as authenticated data and is replaced atomically. Keys are zeroized on lock.

A small Swift library does this because CryptoKit has no C interface. Rust calls it through a C ABI.

Alternatives rejected: `LAContext.evaluatePolicy` alone, because patching the app bypasses it; a keychain item with an access control, because it needs a signing identity. Login-password fallback is excluded, so a Mac password alone does not open the vault.

`.biometryCurrentSet` makes the key unusable when enrolled fingerprints change. The app then asks for the recovery passphrase and offers to enroll again.

### 5. Locking drops state

Locking natively covers every window, closes SQLCipher, zeroizes keys, cancels work, clears a protected value the app put on the clipboard, then destroys and recreates the webview. It does not depend on page code. Windows use a non-persistent web data store. Drafts reach Rust within a second of typing, with protected values sealed, so locking never waits for the page. Rust checks the vault state on every command, so hidden UI can't read data.

Svelte stores hold page data only while unlocked. WebKit may keep freed memory, so the design does not promise that every string is erased. Protected values are fetched one at a time for this reason.

### 6. Protected reveal is a fresh hardware check

Revealing an SSN or Medicare ID needs a new `LAContext`. These values are encrypted again under a field key that has its own Secure Enclave wrap. The field key is a random key pair. Writes seal a value to its public half, so adding and editing need no prompt. The private half has two wraps, one for Touch ID and one for the passphrase. Backups include the passphrase wrap, and a passphrase change rewrites both passphrase wraps in one atomic replacement.

The private half is released for one reveal and zeroized. The last four characters and a keyed HMAC for duplicate checks are stored inside SQLCipher. List, search and detail commands can't return the plaintext.

Edits use explicit field patches with three states: unchanged, set, cleared. A protected field that was not revealed or replaced can't be in the patch.

### 7. No network

The CSP blocks remote content, but it does not stop top-level navigation. A Rust navigation handler allows only the app origin and denies new windows. The build script lists every command, and each window is granted only what it needs. No feature opens a connection. Tests refuse network calls in the source, and HTTP or TLS clients in a macOS build's dependencies. Cargo.lock also names reqwest and what it needs, because Tauri lists them for iOS and Android. No updater, telemetry, remote font or map lookup ships in v1. An opened phone, email or map link leaves the app only after a click.

### 8. Local dates and integer money

Business dates are `YYYY-MM-DD` without a zone. Instants are UTC. Money is integer cents. These rules prevent off-by-one dates and rounding errors.

### 9. One policy money engine

A single Rust module computes every total. Reports, customer pages and exports call it. Each result carries its formula name, period and the count of records left out.

### 10. CMS files are imported, not fetched

The user picks downloaded CMS files. An importer per plan year and file layout checks headers before replacing anything, then swaps a complete dataset in one transaction. The adapters must be written against real files because layouts change each year. Bundled Census data supplies county names and ZIP-to-county candidates. A ZIP that covers several counties requires a choice.

### 11. No online import

A read-only import from an online service was designed and built, then removed before any real vault existed. It was the only code that connected. Without it there is no connection to limit, no staging database and no merge of repeat runs. Review marks stay, because later ways to add records need them.

### 12. Interface

Use shadcn-svelte components with custom tokens. Dusk has a Catppuccin Frappé feel with mauve accents, and Daylight is a pale lavender theme. Shapes are soft, with pill buttons, 24-pixel cards and the system's rounded font. `mockups.html` is the visual reference. It covers every section and the main error and empty states.

Each section has its own accent color. Headers use waves and circuit traces, and Today and the lock screen are sea scenes.

Nura is an original beluga. Her smooth, rounded melon has no markings. `mascots.html` holds collie and whale alternatives that were considered and not chosen. Meta's Muse inspired only the idea of a friendly face and status pill. Nura reports stored app state, and as the assistant she reports figures the app computed. She never makes up a figure. The art is inline SVG with no remote assets. Navigation is Today, Customers, Policies, Plans, Activities, Tasks, Events, Documents, Reports and Settings. Records open in full pages or split views. Dialogs are for short decisions and never stack.

Lists offer cards and tables. Color always comes with text or an icon. Themes follow the system, with tested contrast. Small motion gives feedback and stops under Reduce Motion. Deletion, export, damage and credential screens stay calm. No gradients on controls, splash delay, emoji icons or filler statistics.

### 13. Deletion

Deletes set a deletion batch ID and time. Undo and Trash restore the whole batch. Purge removes rows and file keys in one transaction. Policies and status history hold snapshots, so a purged plan can't change past reports.

### 14. Reminders and clipboard use native APIs

The Tauri notification plugin doesn't schedule on macOS, so the Swift library uses UNUserNotificationCenter. It schedules a limited set of dated notices with fixed text. An ad-hoc-signed app might be refused permission, so this is tested first. The Swift library also writes protected values to the clipboard for this Mac only and clears them only if the clipboard hasn't changed.

### 15. Documents stay in the app

PDF, image, text and sanitized Markdown previews render in memory. Quick Look and Office previews need a plaintext file, so they are not built in. Export is explicit and says that the copy will not be encrypted.

## Risks / Trade-offs

- [The user forgets the passphrase] → Touch ID can set a new one, and the app asks for it every 30 days. Earlier backups still need the old one.
- [The user loses both the fingerprint and the passphrase] → The data can't be recovered. Setup requires the user to re-enter the passphrase and explains this.
- [Fingerprint enrollment changes] → The passphrase still works, and re-enrollment takes one step.
- [Rebuilding or re-signing invalidates the Secure Enclave blob] → Task 2.2 tests it across two builds. The passphrase is the fallback.
- [Disk corruption] → Integrity checks run at unlock, and backups are verified by restoring them to a scratch vault.
- [A ZIP maps to several counties] → The app asks instead of guessing.
- [CMS layout changes] → A failed header check leaves the old dataset in place.
- [Notifications reveal data] → Notification text is fixed and has no counts.
- [The webview is compromised by a document] → Strict CSP, sanitizing, no raw HTML and narrow commands limit it.
- [Exports are plaintext] → Each export needs a confirmation that names the risk.

## Migration Plan

1. Build and test with synthetic data only.
2. Add records by hand or from a customer CSV file.
3. Make a backup, and restore it to a scratch vault.
4. Set missing policy dates from the review list. The sale date can be applied to a selection, but it is never a default.

Rollback: export what is needed and delete the local vault.

## Assumptions

These defaults were chosen without asking. Changing one means editing the named spec.

- `policies`: commission is one expected amount per policy, counted on the effective date, and cancellation does not reverse it.
- `customers`: SSN is optional and stored. A Client with no policy left in force becomes Inactive unless the status is pinned.
- `contact-consent`: do-not-contact overrides permission. POA means Proof of Appointment.
- `vault-security`: idle lock is 5 minutes, and a revealed field hides after 60 seconds.
- `record-recovery`: Trash keeps records for 30 days.
- `documents`: one document can link to several records, up to 250 MB each.

## Open Questions

- Will other Macs run the app? If so, a Developer ID is needed for notarization. The architecture does not change.
