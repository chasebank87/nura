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

### 2026-12-05, agent: independent review (fix commit 5fc09f5)

I read f1bc929 and c6b4bf7. This ticket doesn't change the transport, the outbox, change tokens, pairing or keys. It only adds a fake-cloud test and calls the reminder rebuild that `sync/apply.rs` already ran. So I looked hardest at the camera and page queue threads, plain files on disk, the PDF hand-off and what the Mac shows with sync off.

Fixed (High):

- A second camera capture dropped the first one's pages. `arriveLater` replaced pages that Rust hadn't taken yet. The poll takes a long capture one page at a time, which can take a minute or more for 200 pages, and the camera button stays enabled the whole time. So reopening the camera to add a missed page dropped the rest of the first capture without a word. The queue (`PageQueue` in `shared/ScanRead.swift`) now keeps each capture in order. Test: `scan::vision::tests::a_second_camera_capture_waits_behind_the_first_ones_pages_and_a_lock_drops_them_all`, through a Swift hook (`ns_scan_queue_for_test`) on a queue of its own.
- A long camera session hit the idle lock. The camera covers the webview, so no tap touched activity, and the scan poll doesn't count as activity either. With the 5-minute default, the lock closed the camera and dropped every page, which rules out the 200-page acceptance scan. Now the iOS state JSON carries `camera: true` while the camera is open, and `scan_devices` touches activity for it. The Mac never sends the field, so a stuck Mac scanner still idle-locks. `document_camera` holds a `LongWork` while it waits for the camera (capped at 2 hours). Going to the background still locks. Test: `scan::vision::tests::only_an_open_ios_camera_counts_as_the_user_at_work`.

Left open:

- Medium (privacy): the documents/new camera PDF is a plain file in `tmp/nura-drop` with the default file protection (`CompleteUntilFirstUserAuthentication`). It stays there after Nura adds and encrypts it, until the next lock or launch. Writing it with `.complete` protection and removing it once it's staged would shorten that.
- Medium: "Save to Documents" covers protected numbers but not the allowance. `finish` also covers `allowance_spots`, but on the iPhone the columns aren't matched yet. A Medicare ID or SSN on a sent printout is covered, so an iPad review can't read it and the user has to type it. That follows from the documents-are-unprotected rule, but the hand-off text should say so.
- Medium (from the build comment, confirmed): `scan_add_document` reads the whole document into memory.
- Low: a lock that comes in after `ns_camera_document` calls the main queue but before `takePages(true)` runs doesn't close the camera. The PDF it writes later fails at `receive` with the old epoch, and the next lock or launch removes the file.
- Low: `customer_states` slices `county[..2]` by byte. A county value that isn't ASCII panics. Use `get(..2)`.
- Low: Plan data on the Mac now shows the progress line and "Keep Nura open until it is done" during a check. That is the only change a Mac with sync off shows.
- Low (test, not from this ticket): `sync::device::tests::a_copy_on_another_machine_takes_a_new_id_and_joins_the_keyring` failed once in a full run and passed alone and in the next full run. It likely shares the global `fake::on_machine` with a parallel test.

Checked and fine: `scan/paper.rs` streams one page at a time and stages straight into the encrypted store, and its JPEG parser can't panic on a short or bad frame. The CMS scope settings (`cms_download_scope`, `cms_download_more`) aren't in the settings sync allowlist. Reminders keep fixed text. The Mac split of `Scan.swift` keeps the old queue behavior. Pages, compare, documents/new and reminders gate their new controls on iOS or sync on.

Test results: `cargo test` 695 passed, 0 failed, 8 ignored. `cargo clippy --all-targets -D warnings` with and without `--features live`, clippy for `aarch64-apple-ios-sim` and `cargo fmt --check` are clean. `bun run check` reports 0 errors and 0 warnings, and `bun test scripts` passes 97 tests. `tauri ios build --target aarch64-sim --debug` succeeded, and `scripts/mac-sync-dev.sh` built and signed the Mac app.

OCR delegate review (workspace): 5 reviewable files, all reviewed (`documents.rs`, `scan/commands.rs`, `scan/vision.rs`, `ios/ScanDevices.swift`, `shared/ScanRead.swift`). The tool excluded `macos/ScanTest.swift`, which is test-only. No findings.
