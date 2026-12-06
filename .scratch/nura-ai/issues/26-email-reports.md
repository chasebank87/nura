# Emailing reports

Status: needs-triage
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
- Q12 in spec §16 keeps the client list behind "Include client list".

## Comments
