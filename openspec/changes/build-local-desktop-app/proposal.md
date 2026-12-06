# Proposal

## Why

An insurance agent keeps customer identity and health-insurance data. One agent uses it, so it can live encrypted on that agent's Mac, with no server, account or monthly cost, and nothing to leak through a network.

The app must not erase Social Security numbers or Medicare IDs on edit, show made-up trends, or offer features that only pretend to work, so this change specifies each behavior.

## What Changes

- Build a local macOS app. It has no accounts, roles, server or background cloud service.
- Encrypt all app data. Touch ID unlocks it, and a recovery passphrase covers a lost or changed fingerprint.
- Rebuild customers, plans, policies, activities, tasks, events and documents with safe editing, undo and recoverable deletion.
- Enforce contact consent, not only display it.
- Match Medicare Advantage and prescription drug plans by county from CMS files the user imports. Scrape nothing.
- Report expected commission and residual from dated policies. Show no invented trends or mislabeled revenue.
- Use a dark mauve look built with shadcn-svelte, as a soft, playful interface with a companion character, Nura. Nura is the mascot and also an assistant that reports figures the app computed. Avoid stacked modals and alert boxes.
- Leave out voice, admin, session, health-check and debug screens. The assistant's chat and web research are the only features that use the network, under the egress boundary in `.scratch/nura-ai/adr-privacy-boundary.md`.

Out of scope: importing from an online service, other platforms, sync, multiple users, mobile, AI beyond the assistant, payment and chargeback records, calendar sync, recurring tasks, and sending email or messages.

An earlier version of this change had an online importer. It was removed before any real vault existed. It was the only feature that connected, so without it the app never uses the network and needs no HTTP or TLS client. Records are added by hand or from a customer CSV file. A later change adds printout scanning.

## Capabilities

### New Capabilities

- `vault-security`: encryption, Touch ID unlock, recovery, locking and protected fields
- `network-privacy`: limits on network access, logging and plaintext on disk
- `backup-restore`: encrypted backups and restore
- `workspace`: navigation, search, tables, forms, feedback and accessibility
- `record-recovery`: undo, trash and permanent deletion
- `customers`: customer records, status and history
- `contact-consent`: do-not-contact, permission and proof of appointment
- `plan-catalog`: plan types, plans, plan years and retirement
- `plan-matching`: CMS data import and county matching
- `policies`: policies, their dates and their expected money
- `activities-and-tasks`: activities, tasks, follow-ups and reminders
- `events`: events, attendees, costs and results
- `documents`: encrypted files, links, previews and export
- `reporting`: Today, dashboard figures, reports and data export

### Modified Capabilities

None.

## Impact

- Adds the app.
- Adds Rust, Swift, SQLCipher and SvelteKit dependencies.
- Requires an Intel or Apple silicon Mac running macOS 13.3 or later. One universal app covers both. Touch ID is optional, but the recovery passphrase is not.
- Running the app on other Macs without Gatekeeper warnings needs a Developer ID signature and notarization. `RELEASING.md` covers both.
