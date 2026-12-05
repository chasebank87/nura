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

## Comments

### 2026-12-04, agent: built (commit 118df74)

What I built:

- `src-tauri/src/sync/keys.rs`: `SyncKeys::derive(vault key, vault_id, G)` uses `Key::derive` with `vault_id` as salt and the labels `nura/sync/record/G`, `nura/sync/name/G` and `nura/sync/blob/G`. Record names are `HMAC(name key, "table:id")`, zone names are `HMAC(name key, "data")` and `HMAC(name key, "blobs")`, each as 64 lowercase hex digits. `Vault::sync_keys(G)` derives them from the open vault.
- `src-tauri/src/sync/record.rs`: `Record` (format, table, id, values, clocks per register, last batch and label, optional tombstone, unknown keys), `Record::read(db, table, row_id)` from the vault and `sync_row`, `seal`/`open`, the zone header (`ZoneHeader`, `seal_header`, `open_header`), `SYNC_FORMAT = 1`, `MIN_READER = 1` and `may_send`.
- Golden fixtures for format 1 in `src-tauri/tests/sync-fixtures/format-1/`: one record for each of the 24 synced tables, a 16 KiB record, a tombstone, a known table with an unknown column, a record from an unknown table, the zone header, and `manifest.json` with the test key, the names and the expected reading of each.
- New crates: `ciborium` 0.2.2 (the current release) and `hmac` 0.12. `hmac` 0.12 was already in `Cargo.lock` through `hkdf`; 0.13 needs `digest` 0.11, which doesn't work with the `sha2` 0.10 the vault uses. `chacha20poly1305` was already a dependency.

Decisions:

- **Sealed layout:** `format (1 byte) | G (4 bytes, big endian) | nonce (24 bytes) | ciphertext | tag (16 bytes)`. The whole thing is a bucket size. G is in the clear so that re-keying (ticket 19) can tell an old-generation record from a damaged one (`generation_of`). The AAD is a domain string followed by vault_id, G, zone name, record name and format, each with a 4-byte length in front.
- **Padding:** the plaintext is a 4-byte CBOR length, the CBOR, then zeros up to `bucket - 45`. Buckets are 256 B, 1 KiB, 4 KiB, 16 KiB, then 64 KiB steps up to 15 steps (960 KiB), which keeps a record under CloudKit's 1 MB limit. A bigger record is refused with `Invalid { field: "record", reason: TooLong }`. Nonzero padding or a length past the end counts as damage.
- **CBOR:** a map with text keys `format`, `table`, `id`, `values`, `clocks`, `batch`, `label`, `tombstone`. Values keep their SQLite type (null, integer, real, text, bytes). A CBOR value that no SQLite type holds is kept as `Field::Other` and written back unchanged. Clocks are 16-byte strings (the 32-hex-digit HLC as bytes). Unknown top-level and tombstone keys are kept in order and written after the known ones. A repeated known key, a wrong type, a clock that isn't 16 bytes, trailing bytes or nesting deeper than 32 levels is `Damaged`.
- **Checks on open:** the format byte must equal the format inside, and `HMAC(table:id)` from the plaintext must equal the record name it was fetched under. So a device holding the keys can't place a row under another row's name.
- **Newer formats:** a reader opens a record of a higher format and keeps its format number when writing it back. Only `min_reader` stops this build from sending.
- **Zone header:** sealed like a record, under `HMAC(name key, "header")`, a name no row can take because row names always contain a colon.
- **What a record carries:** the key columns, every `Sync` column, and derived columns only while `status_pinned = 1`. `version` and other device-only columns never go in. A row that is gone but has a `_purged` clock reads as a tombstone with `base_trash` set to its `trash` clock. The tombstone has the `passphrase` flag that ticket 06 asks for, but `Record::read` always sets it to false. Ticket 06 has to set it.
- **Privacy:** `Debug` for `Field`, `Record` and `Sealed` shows kinds, sizes, ids and clocks, never values or labels. Plaintext buffers are `Zeroizing`, and the keys are `Key`, which is wiped on drop.

Test evidence (`cargo test`: 549 passed, 0 failed, 5 ignored; 13 new and 1 new ignored):

- `sync::format_tests::every_synced_table_round_trips_its_values_and_clocks`: a fixture vault with one row in every synced table. For each, the record has exactly the expected columns and the `sync_row` clocks, and seal then open gives the same record.
- `sync::format_tests::a_changed_byte_or_another_vault_generation_zone_or_name_fails`: flips each of the 4,096 bytes of a sealed customer one at a time, then tries a longer or shorter record and the same cipher key with another vault_id, G, zone or record name in the AAD. It also tries other keys, a record sealed under another row's name and a format byte that doesn't match. All fail with `Damaged`.
- `sync::format_tests::unknown_tables_columns_and_keys_decode_and_survive_reencoding`: covers a format-2 record from an unknown table with an array, an integer above `i64::MAX`, a bool and unknown top-level keys, and a customer with an unknown column and an unknown tombstone key. Each survives two rounds unchanged.
- `sync::format_tests::every_record_length_is_a_bucket_size`: record sizes from 0 to 900,000 bytes of notes. Each sealed length is the smallest bucket that fits, and other content of the same length gives the same size. An oversized record is refused.
- `sync::format_tests::golden_fixtures_of_every_format_decode`: opens every fixture with the key from its manifest and compares each one to the expected reading. For the current format it also checks that sealing again with the same nonce gives the same bytes, and that a folder exists for every format from 1 to `SYNC_FORMAT`. As a check of the check, changing one byte of `task.bin` made it fail.
- `sync::format_tests::a_zone_header_with_a_newer_min_reader_stops_sending`: `may_send` refuses `min_reader = 2` with `NewerVersion` and allows a newer format with `min_reader = 1`. A header and a record don't open as each other.
- `sync::format_tests::malformed_plaintext_is_damage_and_never_a_panic`: 18 malformed CBOR inputs, plus a bad length and nonzero padding inside valid ciphertext.
- Also: `device_columns_unpinned_derived_columns_and_purged_rows`, `debug_output_shows_no_values_or_labels`, `sync::keys::tests::keys_are_hkdf_of_the_vault_key_with_the_spec_labels`, `names_are_hmac_sha256_hex_and_differ_per_generation`, `hmac_matches_rfc_4231_case_2`, and `vault::tests::sync_keys_come_from_the_vault_key_and_id_and_need_it_open`.
- `write_golden_fixtures` is ignored. It writes the fixtures only with `NURA_WRITE_FIXTURES=1`, and it refuses to overwrite an existing format folder.
- Write timing (`timed` from ticket 03: 1,000 customers added, then 1,000 edits, each its own batch, best of 3, in-memory vault). Before: sync off 61-65 ms and 73-78 ms; sync on 79-99 ms and 85-107 ms. After: sync off 62-64 ms and 74-77 ms; sync on 80-82 ms and 87-89 ms. This ticket adds no migration and doesn't touch the write path.
- `cargo clippy --all-targets --locked -- -D warnings`, `cargo fmt --check`, `bun run check` (0 errors) and `bun test scripts` (89 pass) are clean.

Left open:

- G is a parameter. Nothing stores the current generation yet. That belongs to pairing and re-keying (tickets 10 and 19).
- The blob key is derived but not used. Document files are already `NSFILE01` ciphertext (ticket 11).
- `Record::read` doesn't build the outbox. Ticket 05 or 09 decides when a stamped row is sealed into `sync/`.
- The ciborium `Value` tree that holds a decoded record isn't wiped; only the byte buffers are. Record rows elsewhere in the app aren't wiped either.
- A record whose values fill more than 960 KiB can't sync. Only very long notes could get there. Ticket 05 or 09 should decide what the user sees.
- Two fixture-checking tests are mentioned in the spec but not here: an older reader seeing `min_reader` from a real zone, and replayed old records. They belong to tickets 05 and 20, which have the fake cloud and the merge.

### 2026-12-04, independent review of tickets 03 and 04

No Critical or High findings in the record format. Checked: the HKDF labels and salt match the spec and use `Key::derive`. The nonce is a fresh random 24 bytes per seal, and a fixed one only exists in tests. The AAD binds vault_id, G, zone, record name and format, with lengths in front. The clear format byte and G are both in the AAD. The record must carry the table and id its HMAC name came from. Padding is zero and checked on open. Every failure on open is `Damaged`.

Added to `malformed_plaintext_is_damage_and_never_a_panic`: an array, a map and a text string that claim 2^64 - 1 entries or bytes. ciborium refuses them without allocating, so these are regression cases, not a fix.

The High finding fixed in this review is in remote apply (ticket 03's code). See ticket 03's comments.

Not fixed (Low):

- `Record::read` puts every clock in `sync_row` into the record, including a stale `_purged` clock on a live row that was deleted and created again. See ticket 03's comments for the merge rule tickets 05 and 06 need.
- The decoded ciborium `Value` tree is not wiped (already listed above).
