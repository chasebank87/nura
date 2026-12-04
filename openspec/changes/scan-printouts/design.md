# Design

## Context

A test on this Mac drew an invented table and read it with Vision. Every cell was found with its position, offline. One phone number gained a stray character at full confidence, so confidence alone can't decide what is right.

A second test measured a four-page scan of a spreadsheet print, using counts only. Reading whole pages missed most cells on some pages at every resolution tried: one page with about 30 lines gave 2 phone numbers at 300 dots per inch and 30 at 200. Reading overlapping pieces found 252 to 283 text pieces on every page, against 45 to 244 for whole pages, with some text read twice. One page was turned a quarter, and no page had a text layer.

No text or picture from that scan may be used in fixtures, specs or commits.

## Goals / Non-Goals

**Goals:** fast review, no silent errors, no page or text outside the Mac.

**Non-Goals:** perfect reading of handwriting, and any way to take data other than paper the user may keep.

## Decisions

1. **Vision on the Mac.** A Swift file reads pages with `VNRecognizeTextRequest` at the accurate level and language correction off, because correction changes names and IDs. On macOS 26 and later, `RecognizeDocumentsRequest` can add table structure. The app works without it.
2. **Structure in Rust.** Swift returns words, boxes and confidence. Rust groups them into rows, columns and labeled blocks with tested pure functions. This keeps the rules testable with saved fixtures and no camera.
3. **Encrypted staging.** Pages go straight into the existing document store staging, and the scan's text, edits and decisions into the encrypted database. Pictures shown on screen come from memory. Files chosen by the user are read and never changed.
4. **Devices.** Use ImageCaptureCore for scanners, and the system Continuity Camera menu for iPhone and iPad. Both hand over image data, so nothing is written unencrypted by the app. If a device API insists on a file, the app deletes it at once and says so. Files are the fallback that always works.
5. **Validation marks, not corrections.** Values pass the same rules as the customer form. A value is doubtful when confidence is low, when it fails a rule, or when it has characters that don't belong in that field.
6. **Reuse.** Duplicate matching comes from `merge`, date rules from `csv`, adding from `customers::save_in`, and one `Batch` covers the whole step.
7. **Limits.** 200 pages and 10,000 records in one scan. Reading runs off the main thread, shows progress, can be stopped, and holds idle lock off with `LongWork`.

8. **Read in pieces and cross-check.** Straighten first, find text lines from ink in the picture, then read overlapping pieces at two resolutions. Merge by position. A line of ink with no accepted text is an unread line. Two readings that differ are both kept.
9. **Columns by position and content.** Learn column edges and content kinds from the heading page. Fit later pages by shift, scale and tilt, then check with content kinds such as date, phone, email, ID and status. Ask when the fit is weak.

10. **Intel and macOS 13.3.** Everything works without macOS 26 features. Newer features are guarded by an availability check and only add to the result. Pages are read one piece at a time and released, so an Intel Mac with 8 GB can read 200 pages. Progress shows because reading is slower there.

11. **HOA meaning.** HOA is taken to mean the carrier's Healthy Options Allowance, and Y to mean the member qualifies for its expanded uses. The printout does not define it, so the app shows "as printed" and the date. The value is treated as health information. It is a nullable policy column added by a migration and is left out of change images, as protected fields are.

## Risks / Trade-offs

- [A wrong but plausible digit] → Each record shows its picture beside the values, and nothing is added without approval.
- [An unknown layout] → The user matches columns once, and it is remembered.
- [Paper that the user may not keep] → The app asks for confirmation. It can't check.
- [Paper left around] → The finish page reminds the user to store or shred the pages.
