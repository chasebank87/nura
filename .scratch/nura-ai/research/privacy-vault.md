# Nura privacy and crypto model, for reuse in the AI agent spec

Repo root: `/Users/chase/.t3/worktrees/nura/nura-ai-spec-a1e923a0580aa7ea`. Paths below are relative to `src-tauri/` unless stated. Everything was read directly from source. The few items I could not confirm are marked **(unverified)**.

## 1. What `privacy.rs` does

It contains only tests: it is compiled under `#[cfg(test)] mod privacy;` (`src/lib.rs:4-5`). The tests scan the source text and `Cargo.lock`, so a new network path fails CI unless the tests are deliberately changed.

| Test | Lines | What it enforces |
|---|---|---|
| `nothing_is_logged` | `src/privacy.rs:34-41` | Fails if `println!(`, `eprintln!(`, `dbg!(`, `log::`, `tracing::` or `console.` appears anywhere in `src`, `swift` or `../src` (the frontend). |
| `nothing_connects_but_the_cms_download_and_sync` | `:43-48`, `:50-79`, `:82-98`, `:123-134` | Network words (`reqwest`, `ureq`, `hyper::`, `rustls`, `fetch(`, `XMLHttpRequest`, `WebSocket`, `EventSource`, `URLSession`, `NWConnection`, `import Network`, and others) may appear only in `swift/shared/CmsDownload.swift`. CloudKit words may appear only in `swift/shared/Sync.swift`. The download file may name exactly one host, `www.cms.gov`. The sync file may name none. |
| `only_the_download_reaches_the_swift_request` | `:136-149` | Only `src/records/cms/download.rs` may reference `ns_cms_request`, `Cms` or `impl Web`. |
| `no_http_or_tls_crate_is_in_the_tree` | `:182-260` | Walks `Cargo.lock`. Any crate whose name contains http/tls/ssl/hyper/reqwest/curl/websocket/ring/… fails unless it is on `UNAVOIDABLE`, and it pins who may depend on each one. `reqwest` is allowed only through `tauri`, which pulls it in for iOS/Android only (`:190`). |
| `a_macos_build_has_no_http_or_tls_client` | `:262-275` | Runs `cargo tree`. A macOS build may contain only `http`, `openssl-sys` and `openssl-src` (the last two are for SQCipher). |
| `page_loads_nothing_remote` | `:277-303` | No remote `src=`/`url(` and no `{@html` except `documents/Preview.svelte`. The CSP may contain no host, wildcard or scheme other than `data:`, `blob:`, `ipc:`, and must include `connect-src 'self' ipc:;`, `default-src 'self'`, `object-src 'none'`, `frame-src 'none'`, `form-action 'none'`. |
| `windows_get_only_listed_commands` | `:305-314` | Every capability permission is an app command (`allow-…`, no `:`). The page gets no plugin or core permission. |

**What this means for the AI spec:** an OpenRouter client is a deliberate change to these tests. The pattern that already exists is a second allow-listed Swift network file (for example `swift/shared/AiRequest.swift`) that names only `openrouter.ai`, plus one Rust gate file, plus edits to `NETWORK_FILE`/`hosts` so they hold a list of (file, host) pairs. Adding `reqwest` or `ureq` would break the last two tests and give up the "macOS build has no HTTP/TLS client" guarantee.

## 2. Keys and the vault (`keys.json`)

- **Key type.** `Key([u8;32])`, `Zeroize`/`ZeroizeOnDrop`. `derive` is HKDF-SHA256(salt, purpose) (`src/vault/crypto.rs:13-37`).
- **`Sealed`.** AES-256-GCM key wrap with AAD (`crypto.rs:45-72`).
- **KDF.** Argon2id. Minimum 256 MiB, 3 iterations, 4 lanes. Bounds 256 MiB–1 GiB and 3–10 iterations are checked against a tampered file. iOS refuses the check if memory is short (`crypto.rs:76-185`). The `strong()` setting is for the iCloud recovery record (`:123-126`).
- **Two keys, both random** (`src/vault/mod.rs:33-39`, `:250`):
  - the **vault key** opens everything except protected fields;
  - the **field key** is an X25519 secret for protected fields.
- **`KeyFile`** (`vault/mod.rs:41-62`), stored at `<app_data>/vault/keys.json`:
  - `vault_id`, `kdf`;
  - passphrase wraps of both keys, AAD `nura/v1/{vault_id}/{vault|field}` (`:82-84`);
  - optional Touch ID wraps;
  - `field_public` and `field_tag`, which is HKDF(vault key, "nura/field-public/v1") and proves `field_public` belongs to this vault (`:603-605`);
  - sync `generation`.
- **Keys derived from the vault key:**
  - database key: `nura/database/v1` (`:611-613`);
  - file store key: `nura/files/v1` (`:536-538`), using XChaCha20-Poly1305 (`src/vault/store.rs:718-719`);
  - sync keys: `nura/sync/{record,name,blob}/{generation}` (`src/sync/keys.rs:45-52`);
  - match-tag key: `nura/protected-match/v1` (`src/vault/seal.rs:97-103`).
- **Database.** SQLCipher, keyed with the raw hex key: `PRAGMA key = "x'…'"` (`src/vault/db.rs:272-286`). `cipher_memory_security = ON` appears on the `inspect` path (`db.rs:259`). I did not confirm whether `connect` sets it for the normal open **(unverified)**.
- **Touch ID / Face ID.** A Secure Enclave P-256 key, bound with `.biometryCurrentSet` and `WhenUnlockedThisDeviceOnly`, is created through Swift (`swift/macos/Bridge.swift:28-44`). Rust does ECDH with an ephemeral P-256 key and wraps the vault/field key with HKDF "nura/touch-wrap/v1" (`src/vault/touch.rs:86-142`). The agreement asks for the biometric each time, with reuse duration 0 (`Bridge.swift:47-60`).
- **Unlock.** The wrong-passphrase delay is in `attempts.json` (`vault/mod.rs:312-327`). `unlock_passphrase` is at `:329-341` and `unlock_released` (Touch ID) at `:375-382`. Both go through `open_with` (`:289-309`), which opens SQLCipher, loads settings into statics, runs the date rules and builds the file store.

## 3. Sealed (protected) fields: storage and reveal

- **Only two fields are protected:** `ssn` and `medicare_id` (`src/records/protected.rs:53-76`). Everything else on `customer` (name, email, phone, address, zip, county_fips, birth_date, notes, member_id, …) is plain inside the SQLCipher database (`src/sync/classes.rs:70-99`).
- **Writes need no user check.** `Sealer` holds only `vault_id`, the field **public** key and the match-tag key (`seal.rs:23-28`). The format is `0x01 | 32-byte ephemeral X25519 point | 12-byte nonce | AES-256-GCM ciphertext`. The AES key is HKDF(ECDH shared, salt = point‖public, "nura/protected-field/v1"). The AAD binds it to `nura/protected/v1/{vault_id}/{customer}/{field}` (`seal.rs:31-55`, `:89-92`).
- **Row layout.** The `protected` row holds `sealed`, `last4`, and `match_tag`, an HMAC used to find duplicates without opening the value (`seal.rs:78-86`).
  - `last4` is kept only when the value has 8 or more characters (`protected.rs:134-137`). It lives inside SQLCipher and is synced.
  - The change history names the field and never holds the value (`protected.rs:160-166`).
  - Undo keeps the sealed bytes in `protected_undo`, which is device-only (`protected.rs:18-40`).
- **Reveal needs a fresh check every time.** `release()` (`protected.rs:221-239`):
  - takes a passphrase, which is verified and counts toward the wrong-passphrase delay (`seal.rs:115-119`), or Touch ID through `touch_request().release_field(reason)` without holding the vault mutex;
  - then checks that the lock epoch has not changed and that `check_field_key` matches `field_public` (`seal.rs:122-125`).
  - `protected_reveal` returns the plaintext to the page (`protected.rs:241-260`).
  - `protected_copy` puts it on the clipboard through Swift `ns_clipboard_put` with a 30 s auto-clear (`:263-280`). The clipboard is cleared on lock (`:49-51`).
- **The field key is never kept in memory.** It is released for one use and zeroized when dropped.
- **Reuse for AI:** the AI layer must never call `protected::open`/`release`, and must never read `protected.*` columns, `last4` included. A test that greps the AI module for `protected::`, `Sealer`, `field_from_passphrase` and `release_field`, like `only_the_download_reaches_the_swift_request`, would fit this codebase.

## 4. Locking and what is in memory

- **While open,** `Vault.open: Option<Open>` holds `{ db: Connection (SQLCipher), key: vault Key, store: Store (file key), desk }` (`vault/mod.rs:146-158`). The field key is not held. A `Sealer` is rebuilt for each call from `keys.json` plus the vault key (`seal.rs:107-112`).
- **Shared state** is `Shared { vault: Mutex<Vault>, activity: Mutex<Instant>, epoch: AtomicU64, window }` (`src/app.rs:21-27`).
  - Every command goes through `blocking()`, which records the epoch and calls `touch_activity()` (`app.rs:113-121`).
  - `read`/`write` are wrappers. `write` also calls `reminders::sync` and `sync::worker::poke()` (`app.rs:124-146`).
  - Long-running work must recheck `epoch` before returning data. See `protected.rs:234`, `:254` and `keep_open` at `app.rs:39-49`.
- **Idle lock.** A thread checks every 1 s (`src/lib.rs:444-465`). It locks when the vault is open, `idle() >= settings::idle_limit()`, and no `LongWork` is running.
  - The default limit is 5 min (`src/records/settings.rs:21`). The tests reject 0 and 31, so the range is about 1–30 (`settings.rs:187-188`).
  - `LongWork` stops the idle lock for at most 2 h (`app.rs:81-107`). An AI request that streams a reply can use it, but it does not count as user activity.
- **What a lock does.**
  - Desktop (`lib.rs:46-81`): bump `epoch`, clear the protected clipboard, clear the scanner and dropped documents, hide the windows, `vault.lock()` on a background thread, then destroy and recreate the webview window. The page reloads, so any JS state, including chat history held in JS, is gone.
  - iOS (`lib.rs:85-125`): a native cover goes up, the vault locks, and the page reloads with `location.replace('/')`.
  - `Vault::lock()` (`vault/mod.rs:574-581`) seals pending sync changes to the outbox, then drops `Open`. The DB closes and the `Key` is zeroized.
  - The vault also locks on app exit (`lib.rs:470-478`).
- **Lifecycle** (`src/lifecycle.rs:1-15`, `:75-100`; dispatched in `lib.rs:163-190`):
  - macOS: lock immediately on sleep, screen lock or user switch.
  - iOS: a background grace period of 0, 30 or 60 s, default 60 (`settings.rs:24-25`). Lock immediately on device lock or `Expiring`. A suspended app never holds keys (`lib.rs:127-149`).
- **iOS file protection.** The app folder is `NSFileProtectionComplete` and excluded from backups. Only `sync/`, `.lock` and `attempts.json` are `UntilFirstUnlock` (`src/vault/protect.rs:1-32`, `:60-79`). New AI files under the app root are `Complete` automatically.
- **Implication for AI:** no AI work can run while the vault is locked, because the database and settings are unreadable. Any in-flight request must check the epoch and drop its result after a lock. An API key stored in the vault is only available while it is unlocked.

## 5. Sync classes and how new AI tables would be classed

- **Model.** `Class::{Sync, Device, Derived}`. Rows sync as `All`, `InsertOnly`, or `Keys(&[...])`, and a trailing `*` matches a prefix (`src/sync/classes.rs:4-41`, `:336-346`).
  - `SYNCED` is at `:67-282`, `DEVICE_ONLY` at `:285-319`.
  - Each synced row becomes padded CBOR sealed with XChaCha20-Poly1305 under the record key (`src/sync/record.rs:1`, `:534-557`). CloudKit sees only ciphertext.
- **The tests force a decision.**
  - `every_table_and_column_has_a_class` (`classes.rs:367-396`): every table in the schema must be in `SYNCED` or `DEVICE_ONLY`, and every column of a synced table must be classed.
  - `DEVICE_ONLY` says "each needs a reason in the spec" (`classes.rs:284`). The spec section is "Sync class for each table" in `/Users/chase/.t3/worktrees/nura/nura-ai-spec-a1e923a0580aa7ea/.scratch/ios-companion/spec.md`.
  - Tables in `records::TABLES` (undoable records) must be keyed by `id` (`classes.rs:398-407`).
  - `src/sync/coverage.rs:1-5`, `:37`, `:269`: every new `#[tauri::command]` must be run by the coverage test or listed in `NOT_RUN` with a reason.
- **Settings.** `setting` is keyed by `name`. Only `theme`, `show_nura`, `celebrations`, `motion`, `cards` and `reminders` sync (`classes.rs:268-274`). Any other name, including all `ai.*` keys, stays on the device without further work (see the test at `classes.rs:410-414`). The setting helpers are `settings::get/set/clear` (`settings.rs:33-48`). Settings the page may change go through the whitelist in `settings::save` (`settings.rs:112`).
- **Suggested classing (a design choice, not current code):**

  | Table / setting | Class | Reason |
  |---|---|---|
  | `ai_egress_log` | `DEVICE_ONLY` | An audit of what left *this* device. |
  | `ai_conversation` / `ai_message` | `DEVICE_ONLY` by default | Syncing would only move them E2E-sealed, so either choice is privacy-safe toward Apple; it is a product decision, and adding them to `SYNCED` later needs an explicit spec entry. |
  | `setting ai.*` (enabled flag, model, API key if stored in the vault) | Device-only (unlisted) | Same treatment as `idle_minutes` and `cms_download` (owner decision 5, `classes.rs:268`). Add `"ai.prefs*"` to the `Keys` list only for preferences that should follow the user. |

## 6. Keychain use today

- **No Rust Keychain crate.** `Cargo.toml` has none. All Keychain access goes through the Swift bridge, using `Security.framework`, which is linked at `build.rs:99-113`.
- **Device nonce.** A generic-password item: service `com.chasebank87.nura.device`, account = vault id plus a hash of the folder, `kSecAttrSynchronizable=false`, `kSecUseDataProtectionKeychain` on macOS, `AfterFirstUnlockThisDeviceOnly` (`swift/shared/Sync.swift:1181-1231`).
  - The functions are `ns_nonce_get`/`ns_nonce_set`, called from `src/sync/bridge.rs:274-321` and `src/sync/device.rs:1-9`, `:85-98`, with a test fake.
  - The item holds no key.
- **Secure Enclave keys.** Access control `WhenUnlockedThisDeviceOnly` + `.biometryCurrentSet` (`swift/macos/Bridge.swift:35-36`, `swift/ios/SecureEnclave.swift:66`). The Simulator falls back to a generic-password item behind biometric access control (`SecureEnclave.swift:115-138`).
- **For an OpenRouter API key there are two options:**
  - **(a)** A new `ns_ai_key_get/set` that copies `nonceQuery`, with `WhenUnlockedThisDeviceOnly` and not synchronizable.
  - **(b)** A device-only `setting` row inside SQLCipher. This needs no new Swift, and the key is unreadable while the vault is locked.
  - Neither exists today.

## 7. Outbound HTTP today, and whether the webview can reach the network

- **The only outbound HTTP is the CMS download.**
  - **Rust side** (`src/records/cms/download.rs`, doc at `:1-6`): Rust decides the path. `Checked` allows only two release pages or `/files/zip/<safe name>.zip`, with no query string (`download.rs:56-68`, `:80-88`).
  - The `trait Web` seam lets tests substitute a fake (`:140-143`).
  - FFI: `ns_cms_request(path, head, *status, *size, *modified, cap, *len) -> *mut u8` and `ns_cms_free` (`:145-157`). `impl Web for Cms` maps negative codes to `Failure` (`:159-~200`).
  - It is off until turned on (`setting cms_download`, `:45`, `:516-517`). Failures are stored as text codes.
- **Swift side** (`swift/shared/CmsDownload.swift`):
  - HTTPS only, host fixed to `www.cms.gov`, default port, no credentials, no query or fragment. The path check is repeated in Swift (`:7-65`).
  - Redirects and final URLs are checked again (`:76-103`). Bodies are capped at 100 MB and requests time out after 120 s (`:9-10`, `:97-112`).
  - The session is `URLSessionConfiguration.ephemeral` with no cookies, cache or credential store, `User-Agent: Nura`, and TLS 1.2 minimum (`:123-138`).
  - The request blocks the calling Rust thread on a semaphore (`:153-193`).
  - TLS is Apple's: URLSession through the system stack. There is no Rust TLS.
- **The webview cannot reach the network.**
  - The CSP is `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' ipc:; object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'` (`tauri.conf.json:15`). `devCsp` adds only localhost:1420 (`:16`).
  - Navigation is limited to `tauri://localhost` (`lib.rs:217-224`). The window is `.incognito(true)` and new windows are denied (`lib.rs:229-233`).
  - `fetch(`, `WebSocket` and similar are banned by the source tests in `../src`.
  - The dialog plugin is registered for Rust only, and the capability grants pages no plugin permissions (`lib.rs:346-347`, `capabilities/default.json`).
- **Commands and capabilities.** `build.rs:7-62` finds every `#[tauri::command]`, generates `handler.rs` (used at `lib.rs:373`) and rewrites `capabilities/default.json` with one `allow-<cmd>` per command (`windows: ["main-*"]`). So every AI command shows up in review.
- **Entitlements.**
  - macOS: `hardenedRuntime: true` and no entitlements file in `tauri.conf.json` (`:32-37`). It looks unsandboxed, so no `network.client` entitlement is needed **(unverified that no other macOS entitlements file exists in the build)**.
  - iOS entitlements contain only aps plus CloudKit (`gen/apple/nura_iOS/nura_iOS.entitlements`). They come from `gen/apple/project.yml:76-81`, so edit there, not in the .entitlements file. Outgoing HTTPS needs no entitlement on iOS.

## 8. The Swift bridge pattern (macOS and iOS)

- **Rust side:** `unsafe extern "C" { fn ns_*(...) }` with a `// SAFETY:` comment naming the matching Swift file. Buffers are always passed with their lengths, and Swift copies the input and keeps no pointers. Examples: `touch.rs:12-35`, `protected.rs:42-46`, `protect.rs:41-45`, `download.rs:145-157`, `lib.rs:36-41`.
- **Swift side:** `@_cdecl("ns_*") public func …`. Status codes are `Int32`, and the shared constants are documented on both sides (`Bridge.swift:7-13`, `CmsDownload.swift:12-17`).
  - Returned data either comes back in a buffer Swift allocated and Rust frees with `ns_*_free` (the CMS download), or Swift calls a byte callback with a context pointer (`SyncBytes`/`take_bytes`, `bridge.rs:265-300`).
- **Build:**
  - macOS: `build.rs:70-114` compiles `swift/shared` and `swift/macos` with `swiftc` into the static library `NuraBridge`, targeting macOS 14.0.
  - iOS: Xcode compiles `swift/shared` and `swift/ios` from `swift/Package.swift` (iOS 17), using `gen/apple/project.yml`. `build.rs:116-120` allows those `ns_*` symbols to be undefined in the cdylib.
  - Platform-specific code goes in `swift/ios/` or `swift/macos/` (for example, `Customers.swift` exists in both). Shared code goes in `swift/shared/`.
- **An AI transport would follow `CmsDownload.swift`:**
  - **Swift file `swift/shared/AiRequest.swift`:** a fixed host (`openrouter.ai`), a fixed path, an ephemeral session, a redirect check, size and time caps, POST of a body that Rust built.
  - **Rust gate module (e.g. `src/ai/egress.rs`):** builds the body only from allowlisted public fields and aggregates. A `trait` seam allows a fake in tests. Every request is written to `ai_egress_log`.
  - **Tests:** the `privacy.rs` allowlists extend to (file, host) pairs, and an `only_the_egress_reaches_the_swift_request` test is added.
  - **Streaming (SSE)** would need a callback-based bridge like `SyncBytes` rather than the blocking semaphore. No such pattern exists for HTTP today **(design note, not existing code)**.

No code was changed, so no OCR review ran.