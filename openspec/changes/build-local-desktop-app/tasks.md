# Tasks

## 1. Foundation

- [x] 1.1 Scaffold Tauri 2, SvelteKit, Tailwind and shadcn-svelte in `desktop/`; `bun run check` and `cargo build` pass
- [ ] 1.2 Add Rust, Svelte and Playwright test runners, lint and format; one sample test of each kind passes through a single `bun run verify`
- [ ] 1.3 Add a seeded, schema-neutral generator for 10,000 customers and 50,000 activities; it gives identical output twice. Later groups add loaders
- [x] 1.4 Define typed command errors and private logging; a test proves that errors and logs contain no supplied private value
- [ ] 1.5 Deny all webview network access and unused Tauri commands; a test page can't load remote content, navigate, submit a form, open a window, use WebRTC or call an unlisted command

## 2. Vault

- [x] 2.1 Implement vault creation, HKDF and Argon2id wrapping in Rust; known-answer, wrong-key, tamper and interrupted-write tests pass
- [ ] 2.2 Implement the Swift Secure Enclave bridge; on a real Mac record success, cancel, fingerprint change and reload across two differently built binaries, and test notification permission in an ad-hoc-signed bundle
- [ ] 2.3 Open SQLCipher with the derived key and numbered migrations; a file scan finds no synthetic value, a failed migration rolls back, and a damaged file opens read-only
- [x] 2.4 Implement the chunked file store; changed, reordered, truncated and interrupted chunks fail tests, and cleanup keeps files after a snapshot restore or while staged
- [ ] 2.5 Implement lock, idle, sleep and screen-lock handling; every data command fails while locked, and real-Mac checks cover sleep, minimized and several windows
- [ ] 2.6 Implement protected fields, reveal and clipboard clearing; tests prove list and detail commands never return plaintext, and both key wraps reveal known values
- [ ] 2.7 Build setup, unlock, recovery and security settings; end-to-end tests cover each setup and unlock scenario that needs no fingerprint
- [ ] 2.8 Document the threat model and its limits in `desktop/docs/security.md`; a reviewer matches each claim to a test or a stated limit

## 3. Backup

- [x] 3.1 Implement encrypted backup and isolated verification; corruption, full-disk and interrupted-write tests pass
- [x] 3.2 Implement restore and vault swap; tests restore to a clean profile, reveal a protected value there, and recover from interruption at each step
- [x] 3.3 Add schedules, retention and status; clock-controlled tests cover missed runs and an absent drive

## 4. Workspace

- [ ] 4.1 Set Dusk and Daylight tokens from `mockups.html` and add the needed shadcn-svelte components; automated contrast tests pass in both themes
- [ ] 4.2 Build navigation, native menus and shortcuts; a keyboard-only test opens every section
- [ ] 4.3 Build tables, filters, saved views and full-set selection; tests find and act on exactly the chosen synthetic records
- [ ] 4.4 Build field-patch forms, drafts, conflicts and errors; tests prove untouched fields stay, optional fields clear, and a locked form's draft returns
- [ ] 4.5 Build command palette and encrypted search index; punctuation, protected-value and lock tests pass
- [ ] 4.6 Build Nura, her poses and the status pill; tests tie each pose to a real state and cover hidden, locked, VoiceOver and Reduce Motion
- [ ] 4.7 Build undo, Trash, purge and change history; batch restore and conflict tests pass

## 5. Customers and consent

- [ ] 5.1 Implement customer storage and validation; tests cover every `customers` field rule
- [x] 5.2 Implement status history and the automatic status rule against a policy-state interface; table-driven tests cover each scenario
- [ ] 5.3 Build the customer list and details; end-to-end tests cover create, edit, clear and undo
- [x] 5.4 Implement consent, the outreach guard and external links; tests cover each permission, channel and Do Not Contact combination
- [ ] 5.5 Bundle county and ZIP candidate data with its source and date; tests cover every same-named county and several multi-county ZIPs

## 6. Plans and policies

- [ ] 6.1 Inspect real CMS files for the chosen year and record their layouts and terms of use in `desktop/docs/cms-data.md`
- [x] 6.2 Implement plan types, plans, years and retirement; tests cover rename, reuse and retired plans
- [x] 6.3 Implement the CMS importer and county matching; small fixtures cover valid, changed, partial and bad files with no network
- [x] 6.4 Implement policies, history and the status rules; transition and date-boundary tests pass, including customer automatic status
- [x] 6.5 Implement the policy money engine; table-driven tests cover each money scenario and prove no floating-point amount is stored
- [ ] 6.6 Build plan, matching and policy screens; end-to-end and visual tests cover every match state and long content

## 7. Daily work

- [x] 7.1 Implement activities, tasks, types and batch rules; tests cover local dates, duplicates and atomic log-and-follow-up
- [ ] 7.2 Build activity and task views; end-to-end tests complete, cancel, reopen and reschedule
- [ ] 7.3 Build retirement tasks and PDF; tests cover consent, repeat runs and long text
- [ ] 7.4 Implement generic reminders; tests inspect notification text, and a manual test covers quit, snooze while locked and denied permission
- [x] 7.5 Implement events, attendees, outcomes and policy links; tests cover capacity, uniqueness and rollback
- [ ] 7.6 Build event list, month and detail screens; end-to-end tests cover each `events` scenario

## 8. Documents

- [x] 8.1 Implement document records, links, folders, versions and duplicate detection; interruption and shared-link tests pass
- [ ] 8.2 Build safe in-memory previews; hostile PDF, image, Markdown and JSON fixtures run no script and make no request
- [ ] 8.3 Build document screens, bulk actions and export; tests prove exact selection and cleanup after a failed export
- [ ] 8.4 Build the customer timeline and duplicate merge; end-to-end tests move every linked record type and undo it

## 9. Reporting and data exchange

- [x] 9.1 Build Today and dashboard figures; each figure's record list reproduces its value
- [x] 9.2 Build trends, funnel, mix, retention and event reports; hand-calculated fixtures match
- [ ] 9.3 Implement CSV and PDF export; formula-injection, protected-field, filter and mailing-consent tests pass
- [ ] 9.5 Build Settings; a test opens every section in the `workspace` spec
- [x] 9.4 Implement customer CSV import; mapping, bad-row, duplicate and undo tests pass

## 10. Removed

This group built an online import, which was removed from this change. `design.md` decision 11 says why.

## 11. Integration

- [ ] 11.1 Make a release build, then run every spec scenario against it and record its test or manual result
- [ ] 11.2 Run the performance, VoiceOver, keyboard, zoom and reduced-motion checks on the oldest available supported Mac
- [ ] 11.3 Record network traffic and scan all app files during a full synthetic session; no connection or plaintext is found
- [ ] 11.4 Get an independent security review of the vault; no Critical or High finding remains
- [ ] 11.6 On a real Intel Mac, run the app, the tests, Touch ID if it has a sensor, a scan, and the performance check
- [ ] 11.7 With the user, restore a verified backup to a clean profile
