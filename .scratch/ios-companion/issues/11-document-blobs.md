# Sync document files as encrypted chunks

Status: ready-for-human
Blocked by: 09
Milestone: M2

## Goal

Document and scan files reach every device, eagerly on the Mac and on demand on iOS.

## Scope

- Upload the existing `NSFILE01` file (`src-tauri/src/vault/store.rs:1-5`) byte for byte in 8 MiB chunks as CKAssets in the blob zone. Chunk records are named `HMAC(name key, "file:<name>:<n>")`.
- The `document_version` record lists the chunk count and sha256 of the ciphertext.
- Mac: download every missing file after fetch. iOS: download on open, with progress, and cache.
- The quarantine (`src-tauri/src/vault/store.rs:218-275`) treats a file a row lists but that is not downloaded as "not downloaded", not as unlisted.
- Purge deletes the chunk records.
- If ticket 02 found that a zone can't skip assets, fetch blobs with a separate engine or `CKFetchRecordZoneChangesOperation`.

## Acceptance criteria

- A 200 MB PDF added on Mac A opens on Mac B, and its sha256 matches.
- Interrupting an upload halfway and restarting resumes and finishes without a second copy.
- On a device that has not downloaded a file, the documents list shows it with a download state, and unlock does not quarantine it.
- After a purge, no chunk records for that file remain.

## Notes

Files: `src-tauri/src/vault/store.rs`, `src-tauri/src/records/documents.rs:85-103`, `src-tauri/src/scan/mod.rs:149` (nested scan store), new `src-tauri/src/sync/blobs.rs`, `src-tauri/swift/Sync.swift`, `src/lib/documents/Preview.svelte`.

## Comments

### 2026-12-05, agent: built (commit 3d25c7b)

What I built:

- `src-tauri/src/sync/blobs.rs`. Each stored file (`NSFILE01`, already ciphertext) goes up byte for byte in 8 MiB pieces. Each piece is one record of type `C` in the blob zone, named `HMAC(name key, "file:<file>:<n>")` (`SyncKeys::chunk_name`), with the bytes as asset `a` and a 1-byte field `m`. A new device-only table `sync_blob` (additive migration) holds each file's state: `send`, `here`, `fetch` or `lost`. Pieces move through `sync/blobs/` (`out`, `want`, `in`, `drop`, `seen`, `gone`), outside the vault, so CloudKit can move them while the vault is locked.
- The `document_version` record carries a new optional `blob` key: piece count, length and sha256 of the stored file (`record::Blob`). The format stays 1. An older format-1 reader keeps the key as an unknown one. Before a version's record is sealed, the worker reads the file once, checks it against the content sha256 (so a damaged copy is never sent) and measures it. `outbox::flush` holds the version until then. The lock flush does the same, so a file added just before locking still goes out.
- Receiving: `blobs::learn` runs in the apply and records where the file is. A download is kept only if its length and sha256 match the sealed record, and then it is renamed into `files/`. After 3 downloads that don't match, the file counts as damaged on that device, and Settings says so.
- Mac: `Policy::Eager` downloads every file whose pieces are all in the blob zone. iOS: `Policy::OnDemand` downloads only files the user opens (`document_download`). Progress is counted in pieces (`document_download_state`).
- Quarantine: unlock only quarantines files that no row lists, so it leaves a listed file that isn't downloaded alone. Pieces in `sync/blobs/in` stay through an unlock. `document_read` and export return `not_downloaded` instead of `damaged` for such a file. The documents list and version list show "Not downloaded". The preview shows "Not downloaded" with a Download button (iOS), "Downloading from iCloud" with a percentage, or "Not uploaded yet".
- Purge: once the version's tombstone is acknowledged in iCloud, the worker queues deletes for every piece of the purged file, on any device that applies the purge. If the row comes back (a restore that beats an expiry purge) before the deletes run, they are cancelled. Pieces the zone loses anyway reach the devices that still hold the file as `gone` notes, and those devices upload the pieces again. Files removed by a purge on another device now go at once (`finish_purges` after an apply that purged), not at the next unlock.
- `Sync.swift` handles the blob zone outside CKSyncEngine with plain requests, in its own serialized task, so a 200 MB upload never holds up records. The task lists the zone with `recordZoneChanges(desiredKeys: ["m"])` and its own token (the asset skip from ticket 02). Uploads use `modifyRecords` with `.ifServerRecordUnchanged`, and a piece that is already there counts as sent. Deletes go in batches of 200, downloads use `records(for:desiredKeys: ["a"])` 4 at a time, and a missing blob zone is created on the first upload. A new callback, `blob(kind, name, path)`, reports seen, gone, sent, got, deleted and zone gone. It only writes in `sync/blobs/`. A blob zone deleted on its own makes every file go up again, and the records stay as they are.
- Budgets: up to 512 MB checked per pass, 256 MiB of pieces waiting to upload, 512 MiB requested or downloaded, and 256 MiB assembled per pass. The worker holds the vault while it assembles, so a 250 MB file blocks other calls for about half a second.
- Settings > Sync shows document parts to upload and to download, and how many downloads didn't match.

Decisions that differ from the ticket:

- The piece count is also derivable from the length. The record carries both, and a record where they disagree is ignored.
- Pieces don't go through CKSyncEngine. The engine's batching (about 1.5 MB, ticket 02) and its retry state don't suit 8 MiB assets, and a separate task can't hold up records.
- The CloudKit schema now has a second record type, `C` (fields `a` Asset and `m` Bytes), in the development environment only. Ticket 20's schema deploy must include it.

Test evidence:

- `cargo test`: 652 passed, 0 failed, 8 ignored. The new tests are in `sync::blob_tests`. They use two Macs with real vault folders, the stand-in engine for records and `Pieces`, which stands in for the blob half of `Sync.swift`:
  - `a_file_added_on_one_mac_opens_on_the_other_with_the_same_sha256` (3 pieces): the cloud holds one record per piece, the sealed version record carries the right count, length and sha256, B's file matches byte for byte, and its content sha256 matches.
  - `two_hundred_megabytes_cross_and_match` (ignored by default, run with `-- --ignored`): passed in 62 s.
  - `an_upload_cut_short_resumes_after_a_restart_without_a_second_copy`: the upload quits after 2 of 5 pieces, and one more piece reaches iCloud without its answer. After a restart, only the 2 missing pieces are saved and 5 records exist.
  - `a_file_not_downloaded_is_listed_so_and_unlock_does_not_quarantine_it` (on demand): it shows as `cloud`, a read is not_downloaded, nothing is quarantined after lock and unlock, and a half-finished download keeps its piece through an unlock and finishes.
  - `a_purge_deletes_every_piece_of_the_file_and_the_file_on_both_macs`, `pieces_the_blob_zone_lost_go_up_again`, `a_damaged_download_is_tried_again_then_counted`, `a_version_record_carries_where_its_file_is_next_to_keys_it_does_not_know` and `notes_with_names_that_are_not_ours_are_refused`.
  - As a check of the checks: without `learn`, 6 of the tests failed. Without the delete marks, the purge test failed.
- `clippy --all-targets -D warnings` with and without `--features live`, `fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (89 pass) are clean. `tauri ios build --target aarch64-sim --debug` and `scripts/mac-sync-dev.sh` succeeded.

Live, two copies of the dev build on this Mac's iCloud with separate `NURA_DATA_DIR` (vault B copied from A before sync was on), driven by `live.rs` (new commands `doc`, `docs`, `purge_docs`, `pieces`):

- A 200,000,000-byte PDF (synthetic) was added on A at 05:44:17. B had it at 05:47:10 with the same content sha256 (a1968ed1...). That is 24 pieces at this Mac's upload speed.
- Interrupted upload: I added a 60 MB PDF on A and killed A with SIGKILL after 3 of its 8 pieces were up. After a restart A sent the other 5. B had the file 33 seconds after the unlock, with a matching sha256. The blob zone held 32 records (24 + 8).
- Purge: a passphrase purge of both documents on A left 0 records in the blob zone 7 seconds later. After unlocking, B had no documents and no files.

Pending beta:

- On-demand download on a real iPhone or iPad, and the download state in the list there. The Simulator has no CloudKit with Advanced Data Protection. The iOS build compiles the new code, and `Policy::OnDemand` is covered by the tests above. Ticket 13 turns the transport on for iOS.
- Two physical Macs, and push-started blob fetches. Pieces are listed after each 60-second pull.

Left open:

- Medium: when a backup is taken on a Mac that hasn't finished downloading, the backup counts those files as missing (`manifest.missing`). With eager download this lasts only until the downloads finish.
- Medium: a whole-zone resend (account change, data zone deleted) also marks every file to go up again. Each piece is found already there or uploaded again, but every file is read and copied into `out/` within the 256 MiB budget.
- Low: progress moves in 8 MiB steps, not by bytes.
- Low: if the blob task is in the middle of a pull when the account changes, it can write back the token that the reset just removed. The next pull then starts from that token and doesn't list the zone from the start.

OCR delegate review (workspace): 27 reviewable files, all reviewed. `format_tests.rs` and `blob_tests.rs` were excluded by default. Fixed during the review (Medium): the blob pass read `seen` before `out`, so a piece whose upload finished between the two reads was queued and checked once more. It now reads each state before the one Swift marks next. No Critical or High findings.

### 2026-12-05, independent review (agent, commit 523ca30)

Reviewed with tickets 10 and 12. The one High finding and the test results are in ticket 12's Comments. Nothing in ticket 11's code needed a fix at High or above.

Open, Medium:

- An expiry purge can delete a file for good. A device whose 30-day purge reaches iCloud deletes the pieces and its own copy once the tombstone is acknowledged. If another device restored the document from Trash while offline, its restore wins when it reconnects (the spec's rule for expiry purges), and the row comes back. The pieces come back only if some device still holds the file. An iPhone with on-demand download usually doesn't, so the document returns without its file. Keeping pieces for some days after an expiry purge, and deleting them at once only for a passphrase purge, would close this.
- After a restore, every document file is uploaded again (details in ticket 12's Comments). This adds to the open Medium about a whole-zone resend.
- `before_lock` runs `blobs::step` in `Mode::Lock`, and `prepare` can read up to 512 MB of new files to check their hashes while the lock waits.

Open, Low:

- CloudKit sees each document file's size to the byte, because pieces are stored byte for byte and the last piece isn't padded. The spec accepts this for files, but it is more than record sizes reveal.

Checked and fine: a downloaded file is kept only when its length and sha256 match the sealed record, and it is assembled by streaming through a 1 MiB buffer. Upload, download and in-flight budgets bound memory and disk. Swift's notes write the next state before they clear the last one, and the worker reads them in the opposite order, so a piece is never seen in neither state. A piece already in the zone counts as sent, so a restarted upload makes no second copy. With sync off, `sync_blob` stays empty, the documents list shows every file as here, and `not_downloaded` only changes the `damaged` error when the table lists the file.
