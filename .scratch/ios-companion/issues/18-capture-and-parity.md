# Document camera, scanning, reminders and CMS data on iOS

Status: ready-for-human
Blocked by: 13, 15
Milestone: M5

## Goal

The iOS app can capture paper, show reminders and compare Medicare plans like the Mac.

## Scope

- VisionKit `VNDocumentCameraViewController` as the page source in scan Pages (`src/lib/scan/Pages.svelte:114-132`), documents/new and scan, feeding the same page queue. `NSCameraUsageDescription`.
- Hide hardware scanner and Continuity Camera options on iOS (`src-tauri/swift/Scan.swift:466-617`).
- Port `Scan.swift` OCR and PDF reading to iOS (remove the AppKit import) and test memory on a 200-page scan at 3300 px on the oldest supported iPhone.
- Scan review on iPhone: phone layouts or "Finish on iPad or Mac", per open question 10.
- Reminders: `Reminders.swift` on iOS, rebuilt after each unlock and each applied sync batch. Settings wording per open question 7.
- CMS data: run the download in the foreground with progress, or a subset, per open question 8. Show a clear state when no plan data exists on the device.

## Acceptance criteria

- Scanning a 3-page paper form with the iPhone camera creates a scan with OCR text and leads into review.
- A 200-page scan on the oldest supported iPhone completes without a jetsam kill.
- A reminder set on the Mac fires on the iPhone after the iPhone's next unlock.
- Plan compare works on the iPhone with downloaded CMS data for at least one state.

## Notes

Files: `src-tauri/swift/Scan.swift`, new `src-tauri/swift/ios/DocumentCamera.swift`, `src-tauri/src/scan/vision.rs`, `src-tauri/src/reminders.rs`, `src-tauri/swift/Reminders.swift`, `src-tauri/src/records/cms/download.rs`, `src-tauri/swift/CmsDownload.swift`, `src/lib/scan/`, `src/routes/settings/plan-data/`.
