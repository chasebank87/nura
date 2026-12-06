# API key in the Keychain, OAuth code flow and key checks

Status: needs-triage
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
