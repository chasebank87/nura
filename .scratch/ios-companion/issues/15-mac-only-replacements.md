# iOS replacements for Mac-only features

Status: ready-for-human
Blocked by: 01
Milestone: M3

## Goal

Every feature that uses AppKit or a desktop-only Tauri API has a working iOS version.

## Scope

- Exports: Rust writes the file to a temp folder, then Swift presents the share sheet or `UIDocumentPickerViewController(forExporting:asCopy:)`. Replaces `ns_choose_save` (`src-tauri/swift/Customers.swift:55-75`) for report PDF, retirement PDF, list export and mailing export, and the folder export for documents (`src-tauri/src/records/documents.rs:651`).
- Pasteboard: `UIPasteboard` with `.localOnly` and a 30-second expiry, replacing `src-tauri/swift/Customers.swift:9-43`.
- Open contact: `UIApplication.shared.open` for tel, mailto and maps.
- CMS import on iOS takes zip files only (`src-tauri/src/records/cms/files.rs:714-716`).
- Backup folder on iOS: depends on open question 11. Until decided, hide scheduled backups on iOS and keep "Restore from file".
- iPad file drop: a `UIDropInteraction` on the webview that copies files to a temp folder and feeds `documents::dropped` (`src-tauri/src/records/documents.rs:606`), then raises the same `files-drag` events.
- Replace "Mac" and "macOS" wording in the UI with device-neutral text where it appears on iOS.

## Acceptance criteria

- Each export on iOS opens the share sheet with the right file, and "Save to Files" writes it.
- Copying an SSN on iOS clears from the pasteboard after 30 seconds and does not appear on the Mac through Universal Clipboard.
- Dropping three PDFs from Files onto the documents page on iPad adds three documents.
- No iOS screen says "this Mac".

## Notes

Files: `src-tauri/swift/ios/{Customers,Drop,Export}.swift`, `src-tauri/src/records/reports/export.rs:360`, `src-tauri/src/records/consent.rs`, `src-tauri/src/records/documents.rs`, `src-tauri/src/vault/backup/commands.rs:67`, `src/lib/reports/api.ts`, `src/lib/customers/api.ts`, `src/routes/settings/backup/`.
