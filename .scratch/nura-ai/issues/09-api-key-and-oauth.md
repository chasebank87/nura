# API key in the Keychain, OAuth code flow and key checks

Status: resolved
Blocked by: 08
Phase: 1
Spec: `spec.md` §6.4

## Goal

Each device gets its own OpenRouter key, stored in the Keychain and added to requests by Swift. The user can connect with an OAuth code or paste a key, and Rust keeps no copy.

## Scope

- `swift/shared/AiKey.swift`, modelled on the device nonce item (`swift/shared/Sync.swift:1181-1231`): generic password, `kSecAttrSynchronizable = false`, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, data protection keychain on macOS.
- The key never goes into SQLCipher, a backup or sync.
- OAuth PKCE without `callback_url`:
  - the auth URL sets `key_label="Nura"` and a code challenge. No device or person name, no `limit`;
  - `AiKey.swift` opens `https://openrouter.ai/auth?...` in the system browser (`NSWorkspace` on the Mac, `UIApplication.open` on iOS). The page gets no plugin permissions;
  - the user pastes the code, and Swift runs `POST /api/v1/auth/keys` with the verifier and stores the key.
- Fallback: paste an existing key.
- One command, `ai_key_save`, takes the pasted key or code from the Settings field, passes it straight to Swift and zeroizes its copy. It goes into the sync coverage test or `NOT_RUN` with a reason.
- No `ai_egress` row holds the code, verifier or key.
- On save, `GET /api/v1/key`. Refuse a key with `is_management_key: true`. Store nothing if the check fails.
- Return `limit`, `limit_remaining`, `limit_reset` and `expires_at` to the page. A null `limit_reset` is labelled "Total limit for this key".
- Rotation: Settings reminds the user once a year to replace the key.
- Turning AI off keeps the key. "Remove key" in Settings deletes the Keychain item.

## Acceptance criteria

- A pasted management key is refused and the Keychain stays empty.
- After a successful paste, a grep of a fixture vault and a backup file finds no key string.
- The OAuth URL holds `code_challenge`, `code_challenge_method=S256` and `key_label=Nura`, and holds no `callback_url`, `limit` or device name.
- A wrong or expired code shows an error and stores nothing.
- A test checks `ai_key_save` drops its input buffer after the Swift call (zeroized), and the value never reaches a log macro.
- A source test fails if `Authorization` or `Bearer` appears in `src-tauri/src/`.
- A `limit_reset` of null shows "Total limit for this key".
- The rotation reminder appears 365 days after the key was saved.
- Turning AI off leaves the Keychain item in place. "Remove key" deletes it, and the next request fails with the no-key copy.

## Test notes

- Keychain tests on the Mac with a test service name, cleaned up after.
- OAuth exchange tested once by hand with a throwaway OpenRouter account. Record the steps in Comments. Never commit a real key.

## Notes

- Files: `swift/shared/AiKey.swift`, `swift/shared/AiRequest.swift`, `src-tauri/src/ai/mod.rs`.
- OAuth: https://openrouter.ai/docs/guides/overview/auth/oauth
- Key endpoint: https://openrouter.ai/docs/api/api-reference/api-keys/get-current-api-key
- Paste-code flow: leaving out `callback_url` shows the code on screen for the user to paste. The code is single-use and expires in 10 minutes (`research/openrouter.md`).

## Comments

### 2026-12-06: built

What was built:

- `src-tauri/swift/shared/AiKey.swift`: the Keychain item (generic password, service `com.chasebank87.nura.openrouter`, `kSecAttrSynchronizable = false`, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, data protection Keychain on macOS), modelled on the device nonce item. It also holds the PKCE verifier and a key waiting for its check, both in memory only. `ns_ai_key_begin` makes a 32-byte verifier and builds `https://openrouter.ai/auth?code_challenge=…&code_challenge_method=S256&key_label=Nura`, with no `callback_url`, `limit` or device name, and opens it with `NSWorkspace` or `UIApplication.open`. The file makes no request. AiRequest.swift now reads the key through it.
- `src-tauri/swift/shared/AiRequest.swift`: `ns_ai_key_exchange` runs `POST /api/v1/auth/keys` with the code and verifier and keeps the key it gets in Swift. `ns_ai_key_check` runs `GET /api/v1/key` with the waiting key and hands Rust only `limit`, `limit_remaining`, `limit_reset`, `expires_at` and `is_management_key`. Both share one `send` with `ns_ai_request`, which now refuses the exchange route.
- `src-tauri/src/ai/key.rs`: a `Keys` trait (the real `Keychain` and a test fake) and `save`, which sorts the trimmed field into a key (`sk-or-…`) or a code, hands it to Swift, zeroizes the buffer straight after, checks the key, refuses a management key, and commits only a key that passed. Every refusal discards the waiting key. `status` gives the saved time, the 365-day rotation flag, and the limits from `GET /api/v1/key`, and asks nothing when there is no key. Commands: `ai_key_connect`, `ai_key_save`, `ai_key_status` and `ai_key_remove`, all listed in coverage `NOT_RUN` with reasons. `ai::turn` and `ai_enabled_set` turn the assistant off without touching the key.
- `src/lib/ai/key.ts` and `src/lib/ai/KeyConnect.svelte`: the Connect section (Get a code, a password field for a code or key, the status with limit, "Total limit for this key", expiry, the yearly reminder and Remove key). Ticket 13 places it on the Settings page.
- `src-tauri/src/vault/db.rs`: the test helper `every_value`, because `src/ai/` may hold no SQL.
- `src-tauri/src/privacy.rs`: `only_the_key_module_reaches_the_keychain_item` (and AiKey.swift names only openrouter.ai, is not in `NETWORK`, and has the three Keychain attributes) and `no_rust_file_names_a_credential_header`.

Tests: 14 in `ai::key` plus 1 ignored, 2 in `privacy`, and 5 in `scripts/ai-key.test.ts`. They cover a management key refused with the Keychain left empty, a paste and a code saved, wrong, used or expired codes and failed checks that store nothing, the input buffer zeroed over its whole capacity after the Swift call, no log or format macro in key.rs, the real Swift sign-in address, the 365-day reminder, status with no key making no request, off keeping the key and Remove key leading to `no_key`, and a vault, document folder and backup file that hold no key string after a paste. Full lib suite: 939 passed, 9 ignored. Clippy, fmt, `bun run check` and `bun test scripts` (123 passed) are clean.

Choices and deviations:

- The spec doesn't word the no-key copy. It is "There's no OpenRouter key on {here}. Add one in Settings."
- The saved date for the rotation reminder is the Keychain item's modification date, so nothing about the key goes into the vault.
- The pasted text goes to Swift as bytes. The Tauri IPC layer makes its own copies of the string before the command runs, which Rust can't zeroize. The command takes the IPC string's buffer without copying it.
- If a code exchange works but the check then fails, the new key is discarded. It stays on the OpenRouter account until the user deletes it there.
- One save runs at a time, since Swift holds one waiting key.
- Not run, because the workflow forbids real requests and real keys: the hand test of the OAuth exchange with a throwaway OpenRouter account. To run it: build the app, choose Get a code, sign in on openrouter.ai, paste the code, check that the status shows the key's limits, then choose Remove key and delete the key on openrouter.ai.
- The Mac Keychain test (`the_keychain_item_is_stored_and_removed_on_this_mac`) is ignored: an unsigned test binary has no Keychain access group, so the data protection Keychain refuses it. Run it by hand from a signed build with `-- --ignored`.

### 2026-12-06: review fixes

- `ns_ai_key_check` kept only `is_management_key`, so the `is_provisioning_key` refusal in key.rs could never fire on a real check. Swift now passes both through, and `swift_hands_rust_every_field_the_check_reads` fails if key.rs reads a field Swift drops.
- Remove key said the key was removed even when the Keychain refused the delete. It now checks the result and shows "Nura couldn't remove the key from the Keychain on {here}."
