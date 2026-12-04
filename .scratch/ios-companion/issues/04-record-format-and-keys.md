# Record format and sync keys

Status: ready-for-human
Blocked by: 03
Milestone: M1

## Goal

Turn a sync row into an encrypted, padded, versioned record and back, with keys derived from the vault.

## Scope

- HKDF labels `nura/sync/record/G`, `nura/sync/name/G` and `nura/sync/blob/G` from the vault key with `vault_id` as salt, reusing `Key::derive` (`src-tauri/src/vault/crypto.rs:30-36`).
- CBOR plaintext: format version, table, row id, column values, per-column HLCs, last batch id and label, tombstone fields, and any unknown fields carried through.
- Padding to buckets (256 B, 1 KiB, 4 KiB, 16 KiB, then 64 KiB steps). No compression.
- XChaCha20-Poly1305 with AAD = vault_id, G, zone name, record name, format version.
- Record name `HMAC(name key, "table:id")`, zone names `HMAC(name key, "data")` and `HMAC(name key, "blobs")`.
- `sync_format` and `min_reader` constants and a check that refuses to send when a fetched zone header has a higher `min_reader`.
- Golden fixtures for format 1 checked in under `src-tauri/tests/sync-fixtures/`.

## Acceptance criteria

- Round trip of every synced table's fixture row gives back the same values and clocks.
- Changing one byte of ciphertext, the vault_id, G, the zone or the record name in AAD makes decryption fail.
- A record with an unknown column and an unknown table decodes, and re-encoding keeps both.
- Every record length is one of the bucket sizes.
- The golden fixtures decode in CI.

## Notes

Files: new `src-tauri/src/sync/{keys.rs,record.rs}`, `src-tauri/src/vault/crypto.rs`, `src-tauri/Cargo.toml` (a CBOR crate such as `ciborium`; `chacha20poly1305` is already a dependency).
