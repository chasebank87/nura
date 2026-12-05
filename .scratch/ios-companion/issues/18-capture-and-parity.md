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

## Comments

### 2026-12-05, agent: built (commit f1bc929)

What I built:

- Document camera. `swift/ios/ScanDevices.swift` shows `VNDocumentCameraViewController`. In a scan (Scan with the camera on Pages) its pages go to the same page queue as the Mac's scanner and Continuity Camera, through the existing `scan_camera` and `scan_devices` poll. VisionKit keeps the pages, and each one is drawn upright at 3300 px only when Rust takes it, so a long scan is never in memory as pictures. On documents/new, "Scan with the camera" (`document_camera`) writes one PDF, a JPEG per page, into the drop folder that lock and launch clear, then goes through the normal prepare and add. A lock closes the camera. The Simulator has no document camera, so a `targetEnvironment(simulator)` branch picks picture files instead, which keeps the path from a picture to OCR testable. Device builds don't include it.
- Scan.swift split. `swift/shared/ScanRead.swift` (file and PDF reading, OCR, straightening, covers and the page queue) has no AppKit and builds on both platforms. `swift/macos/ScanDevices.swift` keeps scanners and Continuity Camera. On iOS, Pages shows "Scan with the camera" in place of "Scanner, iPhone or iPad".
- iPhone review (owner decision 10). Pages, the camera and OCR work on the phone. After reading, the phone shows "Finish on iPad or Mac" with the counts and "Save to Documents". That saves the pages as one PDF document with protected numbers covered (`scan_send`, `scan/paper.rs`, which streams the PDF into the encrypted store, so no plain copy touches disk). Scan sessions stay device-only. On an iPad, or on a Mac with sync on, Pages offers "From Documents", which adds a document's pages to a scan (`scan_add_document`). A file still in iCloud says to open it once first. The phone hides Mark by hand and the step bar. The iPad keeps the full review.
- Reminders (owner decision 7). `Reminders.swift` was already shared. The schedule is rebuilt after each unlock and after each applied batch on every device. `reminders::HEARD` lets a test see the plan. With sync on, Settings > Reminders says every device shows them and an iPhone or iPad updates after its next unlock.
- CMS data (owner decision 8). On iOS the download keeps only the plans sold in the states where customers live (county, or every county the ZIP can be in) plus states the agent adds in Settings > Plan data. The state filter runs before the PBP files are read, so those keep fewer rows. A device never drops a state it has, and data that covers every state (a file import, or a Mac-style download) stays whole. `cms_download_scope` and `cms_download_more` are device-only settings. The page shows each step of a running check ("Downloading the PBP benefits file for 2027"). Compare plans on iOS says "No plan data on this iPhone" with "Get plan data", and "No Ohio plans on this iPhone" with "Get Ohio plans" for a county in a state it doesn't keep. Both lead to the consent dialog, then download at once. The Mac keeps every state and its weekly check is unchanged.
- Wording. NSCameraUsageDescription on iOS already said "this device" (ticket 13). Fixed: Appearance says Settings, Accessibility on iOS. The merge check says Face ID or your passphrase on iOS (the Mac text is unchanged). The Today step says "Get plan data" on iOS. No iOS screen I visited says "this Mac" or "Touch ID".

Mac with sync off: no visible change. "From Documents" needs sync on, the reminders note needs sync on, and the CMS states, progress text and empty states are iOS only. The progress line under "Check now" is the only addition the Mac shows.

Test evidence:

- `cargo test`: 693 passed, 0 failed, 8 ignored. New: `scan::paper::tests` (3: JPEG sizes, a PDF whose xref offsets point at every object with pages in order and turns as /Rotate, a broken page stops the PDF), `sync::transport_tests::a_reminder_set_on_the_mac_reaches_the_iphone_schedule_at_its_next_unlock` (fake cloud: Mac sets reminders and a task due tomorrow at 10:00; the locked iPhone's inbox holds them and nothing is scheduled; the unlock's apply schedules 09:45 and the plan holds no title), `records::cms::download::tests` (3: customers' states from county or ZIP and the added states; an iPhone keeps Ohio only, then Pennsylvania too for a new customer, never shrinks, and says `no_states` with no customer place; data for every state stays whole), and the capture test now runs `scan_send` and `scan_add_document`, which reads the sent PDF back through PDFKit as one page.
- `cargo clippy --all-targets -D warnings` with and without `--features live` and for `aarch64-apple-ios-sim`, `cargo fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (97 pass) are clean. `tauri ios build --target aarch64-sim --debug` and `scripts/mac-sync-dev.sh` built.

On the iOS Simulator (iPhone 18 Pro, iOS 27.2), fresh vault with a throwaway passphrase:

- Scan: three synthetic pages of a printed customer list through Scan with the camera (the Simulator's file stand-in): 3 pages added, then Read: "3 pages read, with 9 records found", 15 printed lines, every line accounted for, and the phone moved on to "Finish on iPad or Mac". Save to Documents made "Scan 2026-12-05" (PDF, 3 pages). A new scan with From Documents added its 3 pages back in order.
- documents/new: Scan with the camera made "Scan 2026-12-05 10.32.pdf", which the preview showed as Page 1 of 3.
- Reminders: allowed, timed tasks on, a task due at 10:25. SpringBoard logged "Deliver local notification ... at 10:25:00" and presented it.
- CMS: a customer with ZIP 45036, then Compare plans showed "No plan data on this iPhone for 2027" and Get plan data. After the consent, the real download from cms.gov finished in under a minute: 2027 (cy2027-landscape-202611.zip 12.6 MB, pbp-benefits-2027.zip 23.4 MB) kept 189 plans in Ohio's 88 counties, and 2026 kept 222. "States kept: Ohio." Compare plans listed 66 real plans in Warren County. Four plans compared one per screen beside the label column, with the "differs" bars, and a swipe moved to the next plan. No synthetic data was needed.

Pending beta (needs a device):

- Scanning a 3-page form with the real iPhone camera (the Simulator has no document camera; the same queue, OCR and review hand-off ran with the file stand-in).
- A 200-page scan on an iPhone 12 without a jetsam kill. Pages are drawn one at a time from VisionKit's store, read one at a time, and the PDF is streamed, so memory should stay at about one page. Not measured.
- A reminder set on the Mac firing on a real iPhone after its unlock. Covered with the fake cloud above and the iPhone's own scheduling on the Simulator.

Left open:

- Medium: Save to Documents on a 200-page scan of 3300 px pages can pass the 250 MB document limit and fails with a plain error. Shrinking pages for the hand-off would fix it.
- Medium: "From Documents" reads the whole document into memory, as "Add files" already does.
- Low: VisionKit's `imageOfPage` runs on a Rust worker thread. Apple doesn't document a thread rule for it.
- Low: the Simulator file stand-in returns pages in name order. The real camera returns them in the order taken.
- Low (seen, not from this ticket): the iPhone's top-right pill reads "No backup yet" although iOS leaves backups to the Mac.

OCR delegate review (workspace): 29 reviewable files, all reviewed against the default rules. `scripts/app.test.ts`, `transport_tests.rs` and the removed `swift/ios/Scan.swift` were excluded by default. Fixed during the review (Medium): the camera could report itself closed before its pages were queued, so a poll in between stopped taking and dropped the scan; the pages now queue first. Also fixed: a "no camera" message vanished when polling stopped. No Critical or High findings.
