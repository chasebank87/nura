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
