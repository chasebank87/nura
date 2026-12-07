# Proposal

## Why

Reports mixed up three ideas. Pending is a policy sold but not yet marked approved. Scheduled is a policy marked Active whose effective date is still to come. In force means coverage on a day, whatever the status. The overview showed a Pending card and nothing for Scheduled, so approved sales that start later (most of an open AEP) were missing, and the Pending card read as if it covered them. Plan mix and the AEP and OEP status strip also offered "Active" beside "In force", which read as the same thing.

## What Changes

- The overview gets a "Not started yet" group: Pending, Pending commission, Scheduled and Scheduled commission, with one line saying what each word means.
- Plan mix offers Scheduled in place of Active.
- The AEP and OEP status strip shows Pending, Scheduled, In force, Cancelled and Ended. Each policy is in one place.
- The In force formula text says that a cancelled policy counts until its last day.
- "Active" stays on the policy's own status controls, where it is the stored status.
- Customers by status becomes one card with one explanation, and flags Clients who have no policy in force today.

## Capabilities

### Modified Capabilities

- `reports`: status words and the policies that have not started

## Impact

- **Rust.** `money::scheduled`, overview figures, the mix filter and the enrollment status strip.
- **Svelte.** The overview layout, a shared `Counts` card for customers by status and the status strip, the mix filter list and the legends.
