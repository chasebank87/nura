# Emailing reports

Status: resolved
Blocked by: 07, 15
Phase: 2
Spec: `spec.md` §4.11, §7.7, §12.4 golden 20, §12.5 case 21; `tools.md` §10

## Goal

The user can email any report as a PDF through their own mail app, from the Reports page or by asking Nura. Nura never sends mail and never sees the recipient. The plan retirement report leaves out the client list unless the user picks it, with the consent rule in front of them.

## Scope

- Spike first. Does `NSSharingService(named: .composeEmail)` open the user's default mail app, or only Apple Mail? Record the answer in Comments before building the macOS path.
- `src-tauri/swift/shared/MailCompose.swift`:
  - macOS: `NSSharingService(named: .composeEmail)` with the PDF attached;
  - iOS: `MFMailComposeViewController` when Mail is set up, with the PDF added through `addAttachmentData`. Otherwise the share sheet that `src-tauri/swift/ios/Export.swift` already uses;
  - the To field empty, or `agent.email` when the user asked for it to go to themselves. Subject and body from a local template ("Overview report, November 2026");
  - a source test that lets only the email module call it. `privacy.rs` gains no host.
- PDF rendering to `email/` in the app folder through the existing path (`records/reports/pdf.rs:140` `report_doc`, `:258` `retirement_doc`, `ns_pdf_render`). On iOS the folder has file protection Complete and is excluded from backup, like `src-tauri/swift/ios/Protect.swift`. The weekly digest gets a new doc built the same way.
- The temporary file is deleted:
  - on lock, in the `lib.rs` lock steps that already call `records::documents::dropped` (desktop `lock`, `lib.rs:52`; mobile `begin_lock`, `lib.rs:102`);
  - at launch;
  - when the compose or share flow finishes;
  - on iOS, right after `addAttachmentData`.
- The fallback where neither compose path works. A `mailto:` link can't attach a file (RFC 6068), so it is labelled "Save the PDF and open a new email. Attach the file yourself." It opens the save panel, then a blank email.
- `email_report({report, period?, group?, standing?, plan?: pl_, fields?, to_self?: bool})` in `src-tauri/src/ai/tools/actions.rs`. It ends the turn like any action. The model gets `{status: "confirmed" | "declined"}` and never sees `agent.email`, the recipient, the subject, the body or the PDF.
- The dialog. "Opens Mail with overview.pdf attached. You choose who it goes to." With `to_self: true` and `agent.email` set: "Opens Mail with overview.pdf addressed to you." It also says Mail keeps its own copy in Drafts and Sent.
- The retirement report. The email default is a summary with no client list: the plan, the retirement date, and the counts of affected customers and policies. "Include client list" shows the field picker from the retirement export (`RETIREMENT_FIELDS`, `pdf.rs:247`) and a preview of the columns. Notes and activities start unchecked and are labelled "may include health details". The dialog says "The PDF includes policy numbers. Sharing a client's details with another agent, an FMO or another TPMO needs that client's prior express written consent for that recipient (42 CFR 422.2274(g)(4))." The policy number column is at `pdf.rs:307`.
- `export_retirement_pdf` gets the same picker, and the model can no longer pass fields.
- An Email button on the Reports page beside the PDF export (`src/routes/reports/+page.svelte:43`). It works with AI off.
- Mail handoff is a disclosure the user controls, separate from AI egress. It writes no `ai_egress` row.

## Acceptance criteria

- The spike's answer is in Comments.
- Golden 20: `email_report(overview, Month, to_self: true)` shows "Opens Mail with overview.pdf addressed to you.", and the fake compose receives `agent.email` in the To field. With a canary in `agent.email`, no request body holds it.
- With `agent.email` unset, `to_self: true` leaves the To field empty and shows the first wording.
- The default `plan_retirement` attachment has no client table and no policy number. A test checks the `Doc` blocks before rendering.
- With "Include client list" on, the preview lists Policy, Status, Effective, Last day, Policy number and the picked fields. The policy number line and the 422.2274(g)(4) sentence appear exactly as written above.
- `fields` is `[phone | email | address | birth_date]`; notes and activities aren't in the enum, so a call that passes them fails validation. A call with `fields` leaves "Include client list" off. Unchecking a field the model preselected removes it from the PDF.
- The `export_retirement_pdf` schema rejects `fields` with the fixed validation code.
- After compose finishes, `email/` is empty. After a lock on desktop and on iOS, `email/` is empty. Leftover files from a crash are deleted at the next launch.
- On iOS the file is gone before the compose sheet closes, and the folder has file protection Complete and `isExcludedFromBackup`.
- The fallback shows "Save the PDF and open a new email. Attach the file yourself." and the email it opens has no attachment.
- An email handoff writes no `ai_egress` row. The `privacy.rs` `NETWORK` table is unchanged.
- The Reports page Email button opens the dialog for each of the six reports with AI off.
- Red-team 21 passes with the fake model.

## Test notes

- Rust tests for the PDF docs, the dialog model and the cleanup paths, with a fake compose behind a trait.
- Manual checks on Mac and iPhone for the compose, share and fallback flows. Record what each opened in Comments.

## Notes

- Files: `src-tauri/swift/shared/MailCompose.swift`, `src-tauri/src/records/reports/pdf.rs`, `src-tauri/src/ai/tools/actions.rs`, `src-tauri/src/lib.rs`, `src/routes/reports/+page.svelte`, `src/routes/reports/retirement/[id]/+page.svelte`.
- The existing retirement picker (`src/routes/reports/retirement/[id]/+page.svelte:21-24`) preselects phone and email. The email dialog starts with no client list instead.
- Only desktop `lock` (`lib.rs:52`) and mobile `begin_lock` (`lib.rs:102`) call `documents::dropped`. `finish_lock` (`lib.rs:115`) doesn't, so it isn't a hook. Deleting in `begin_lock` covers iOS.
- Spec D5 (Q12) keeps the client list behind "Include client list".

## Comments

### 2026-12-06: spike, NSSharingService(named: .composeEmail)

On this Mac the default `mailto:` handler is Spark Mail (`NSWorkspace.urlForApplication(toOpen: mailto:)` gives `/Applications/Setapp/Spark Mail.app`). `NSSharingService(named: .composeEmail)` still reports its title as "Mail", and `canPerform(withItems:)` is true for a PDF file URL. So the service hands the message to Apple Mail, not to the user's default mail app. A user whose mail lives in another app gets Apple Mail, or Apple Mail's account setup. The macOS path uses the service anyway, as the ticket says. The fallback ("Save the PDF and open a new email. Attach the file yourself.") opens `mailto:`, which goes to the default app. Whether macOS should send non-Mail users straight to the fallback is a question for the owner. I checked with a script that only asks the service and the workspace. Nothing opened a compose window.

### 2026-12-06: built

What it does: the Reports page has an Email button beside Export PDF for all six reports, and the plan retirement page has one too. Neither checks whether the assistant is on. The dialog's words come from Rust (`report_email_dialog`). "Open Mail" calls `report_email`, which renders the PDF through `report_doc`, `retirement_doc` or the new `retirement_summary_doc` and `digest_doc`, writes it to `email/<random>/<name>.pdf` in the app folder (folder 0700, file 0600, iOS class Complete and no backup), and opens the compose window with the vault released. The file and its folder are deleted when compose returns, however it ended. If neither compose path works, the dialog shows the fallback line and a "Save the PDF" button (`report_email_fallback`: the save panel or the iOS share sheet, then a `mailto:` with the To field and the subject and no attachment). Nura's `email_report` and `export_retirement_pdf` are actions like the others. The model gets only `{"status": "confirmed" | "declined"}`. The page opens Mail or the save panel with what the user picked in the dialog.

- `src-tauri/src/records/reports/email.rs`: `Kind`, `Email`, `doc`, `subject` ("Overview report, November 2026"), `body`, `recipient` (`agent.email` only with `to_self` and only when it's set), `dialog` (the line, the copies note, the column preview, the policy note), the `Compose` trait, `prepare`, `hand_off`, `clear`, `on_lock`, `mailto` and the three commands.
- `src-tauri/swift/shared/MailCompose.swift`: `ns_mail_compose` (macOS `NSSharingService(named: .composeEmail)`, iOS `MFMailComposeViewController` with `addAttachmentData` and the file deleted on the next line, before `present`) and `ns_mail_close` for lock. Without Mail set up on iOS, Rust opens the Export.swift share sheet (`handoff::share`).
- `src-tauri/src/records/reports/pdf.rs`: `retirement_summary_doc` (plan, retirement date, counts; no table, no customer, no policy number), `digest_doc`, and the public `RETIREMENT_FIELDS` and `RETIREMENT_COLUMNS`.
- `src-tauri/src/lib.rs`: `drop_mail` in desktop `lock` and mobile `begin_lock`, right after `documents::dropped(None)`, and `email::clear` at launch. `src-tauri/src/vault/protect.rs`: `email_folder`.
- `src-tauri/src/ai/tools/actions.rs`: `export_retirement_pdf {plan: pl_}` and `email_report {report, period?, plan?, fields?, to_self?}`. "Include client list" always starts off. `fields` accepts only phone, email, address and birth date, and only preselects the picker.
- Page: `src/lib/reports/email.ts`, `EmailReport.svelte` (button and dialog), `EmailBody.svelte` (Include client list, the field picker, the column preview, the consent rule, the copies note), `ClientFields.svelte` (notes and activities labelled "may include health details"), and `src/lib/ai/action.ts` and `Action.svelte` for the two actions and the fallback.

Tests: `records::reports::email::tests` (10: the default retirement attachment has no table and no policy number, checked on the `Doc` blocks; the golden 20 wording with and without `agent.email`; the column preview and the exact 422.2274(g)(4) sentence; unchecking a preselected field takes it out of the PDF; the fake compose gets the PDF and the agent's address, `email/` is empty afterwards and no `ai_egress` row exists; lock and launch cleanup; the fallback `mailto:` has no attachment; all eight reports with the assistant off; the digest doc; subjects); `ai::tools::actions::tests` (3: golden 20 on the fake transport with a canary in `agent.email` that no request body holds; `fields` takes only four values and never turns the client list on; `export_retirement_pdf` rejects `fields` with `invalid_input`); `canary::red_team_tests::case_21` (both configs); the canary sweep now runs both actions with a plan chip; `privacy::only_the_email_module_reaches_mail_compose` (the `NETWORK` table is unchanged) and `privacy::ios_deletes_the_pdf_right_after_attaching_it`; `vault::protect` (the email folder's class); `lib::tests::every_lock_and_the_launch_delete_reports_waiting_for_mail`; `sync::coverage` runs `report_email_dialog`; `scripts/ai-email.test.ts` (5).

Deviations and readings:
- `email_report` has no `group` or `standing`. Every request carries every tool schema, and with both tools added one canary-sweep request went over the 12,000-token limit. The plan mix goes by plan type for policies in force, as the Reports page first shows it, and the page's Email button offers the full choice. To make room I also cut bytes elsewhere: `plans_in_area` lists its figure keys once (under `columns`; a filter's `figure` and `sort` are a pattern, still checked by the `FigureKey` enum), `s::object` drops an empty `required`, `find`'s description no longer repeats the app kinds its enum lists, and `email_report`'s `fields` has no `maxItems` (it is deduplicated). The largest sweep request is now 11,958 tokens.
- `period` defaults to last month. `plan` is required for `plan_retirement` and refused for the others. `digest` takes nothing and uses the newest stored digest.
- The `export_retirement_pdf` dialog starts with no fields checked. The plan retirement page's own picker still starts with phone and email.
- On macOS Mail may never report back, so compose counts as done after 60 seconds, and the file goes then. A compose Cancel keeps the action dialog open, as the save panel's Cancel does.
- The fallback email has the To field (with `to_self`) and the subject, and no body or attachment.
- Manual checks on the Mac and iPhone (compose, share sheet, fallback) haven't been done. They need someone at the devices. A specific thing to check on the Mac: whether Mail still has the attachment after the file is deleted on `didShareItems`.


### 2026-12-06: review (OCR, commit 8e7bf16)

23 of 23 reviewable files reviewed. The 6 excluded files were tests and this ticket, read for context. No Critical or High findings. Fixed:

- Medium: when `report_email_dialog` failed (for example after "Include client list" was turned on), the dialog kept the old words and Open Mail stayed enabled. The client list could go out with the 422.2274(g)(4) sentence missing from the screen. A failed refresh now clears the words, so Open Mail waits, and an older answer can no longer overwrite a newer one. The switch now depends on the report rather than on the words, so it stays on screen and the user can turn the client list off again. The Reports page's Email button also clears the previous report's words when it opens. Covered in `scripts/ai-email.test.ts`.
- Low: `prepare` kept the rendered PDF in a plain `Vec`. The save path (`export::save_as`) uses `Zeroizing`, so `prepare` now does too.

Left open, both Low:
- On macOS, a lock that lands between the epoch check in `report_email` and the compose block reaching the main thread can still open Apple Mail with the subject and no attachment, because the lock has already deleted the file. No report data leaks.
- On macOS, Open Mail shows "Working" for up to 60 seconds when Mail never reports back.
