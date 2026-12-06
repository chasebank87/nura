# Entry points and the fill flow

Status: ready-for-agent
Blocked by: 01, 07
Spec: ../spec.md ("Entry points and flow")

## Goal

The user starts "Fill in missing info" from Customers or from the scan start, goes through pages, columns and review on any device, and ends on a done screen.

## Scope

- `src/routes/customers/+page.svelte`: a secondary Hero button "Fill in missing info" linking to `/customers/scan?mode=fill`.
- `src/lib/scan/Confirm.svelte`: two large choices before the consent checkbox, "Add new customers" ("Scan a list of people who aren't in Nura yet.") and "Fill in missing info" ("Scan a list of people you have. Nura fills only empty fields."). `?mode=fill` preselects the second. `onstart` passes the mode.
- When a scan in the other mode is open, the route shows "You have a scan in progress for adding customers" (or filling) with "Go on with it" and "Discard it", instead of starting.
- `src/routes/customers/scan/+page.svelte` in fill mode:
  - Steps Pages, Columns, Review. The step bar shows on iPad and Mac. On the iPhone a compact three-part segment shows instead.
  - No "Finish on iPad or Mac" hand-off in fill mode. The add mode keeps it (owner decision 10 still applies there).
  - After reading, go to Columns unless every group is confirmed, then to Review.
  - Review renders `Fill.svelte`. There is no Finish step.
  - Hero text: title "Fill in missing info", detail "Scan a printed list of your customers. Nura fills only what is empty." and per step "Add the pages.", "Say which column is which.", "Check what Nura will fill."
  - Done screen: Nura "joy", "N customers filled.", counts by field, the shred note, "See customers" and "Scan another list".
- Unclear pages on the iPhone in fill mode: "Nura couldn't find the rows on page N. Turn it or take it again." Mark by hand stays iPad and Mac.

## Acceptance criteria

- On the Mac: Customers, "Fill in missing info", consent, drop a PDF, read, columns, review, fill, done, all without the add-mode Finish step.
- On the iPhone Simulator: the same path with "Scan with the camera" (the Simulator's file stand-in), and no hand-off screen.
- Starting fill with an add scan open shows the in-progress choice and starts nothing.
- "Scan another list" after done starts a new fill scan.
- The add mode looks and works as before on every device.

## Tests

- `bun run check` clean.
- Manual pass on Mac and iPhone Simulator with invented data, recorded under `## Comments` with screenshots at 402pt.
