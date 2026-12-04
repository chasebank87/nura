# Tasks

## 1. Reading

- [x] 1.1 Build the Swift reader for images and PDF pages with rotation; a test draws invented pages, reads them, and finds every cell
- [ ] 1.2 Add scanner and Continuity Camera capture; manual tests record each device, denial and no device
- [x] 1.3 Keep pages in encrypted staging with resume and removal; a file scan finds no readable page or text, including after a lock

## 2. Structure

- [x] 2.1 Group words into tables, continued tables, wrapped cells and labeled blocks; fixtures cover each `printout-scanning` scenario
- [x] 2.2 Add layout matching and memory; tests cover reuse, ignored columns and sensitive columns
- [x] 2.3 Add value checks and marks; tests cover two-digit years, stray characters, name order and low confidence

- [x] 2.4 Find ink lines, read overlapping pieces at two resolutions and report unread lines; a test hides a third of the lines from the reader and all of them are listed
- [x] 2.5 Fit headings to later pages that are turned, tilted, shifted and scaled, and split touching cells; invented spreadsheet prints cover each scenario
- [x] 2.6 Group lines into people and propose policies; tests cover couples, shared IDs, status words, cut-off dates and repeats

- [x] 2.7 Keep Healthy Options Allowance qualification on policies; tests prove it stays out of lists, search, reminders, history values and default exports

## 3. Review and adding

- [x] 3.1 Build page, matching and review screens; keyboard-only tests approve, edit and skip
- [x] 3.2 Add matching with existing customers, updates and the single undoable step; tests cover undo, repeats and totals
- [x] 3.3 Render every state with invented data and check both themes

## 4. Integration

- [ ] 4.1 With the user, scan a real printout they may keep, and record the share of values that needed a correction
