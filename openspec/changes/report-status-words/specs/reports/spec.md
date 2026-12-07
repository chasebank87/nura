# Spec Delta

## ADDED Requirements

### Requirement: Policies that have not started

The overview SHALL show, under "Not started yet", the policies Pending today and their expected commission, and the policies Scheduled today and their expected commission. Scheduled means status Active with an effective date after today. A scheduled policy's commission SHALL move into Expected commission once it starts, and SHALL be in no other overview total before that. The AEP and OEP reports count it in their own expected commission, as that change specifies. The group SHALL say in one line what Pending and Scheduled mean.

#### Scenario: Approved AEP sale
- **WHEN** today is 2026-12-06 and a policy is Active with an effective date of 2027-01-01
- **THEN** it counts under Scheduled and in Scheduled commission, and not under Pending or In force

#### Scenario: It starts
- **WHEN** that policy's effective date comes
- **THEN** it leaves Scheduled and counts in force and in Expected commission

#### Scenario: None
- **WHEN** no policy is scheduled
- **THEN** Scheduled shows 0 and Scheduled commission shows $0.00

### Requirement: One word for coverage

Reports SHALL use "In force" for coverage on a day, whatever the status, and SHALL NOT offer "Active" as a report filter or group. Plan mix SHALL offer Scheduled: policies Scheduled today with a sale date in the period. The AEP and OEP status strip SHALL place each policy once: Pending, Scheduled, In force, then Cancelled or Ended by status for the rest.

#### Scenario: Cancelled but still covered
- **WHEN** a policy from AEP 2025 was cancelled with a last day after today
- **THEN** the strip counts it under In force, not Cancelled

#### Scenario: Active without an effective date
- **WHEN** an older or synced OEP policy is Active with no effective date
- **THEN** the strip leaves it out of In force as without a date it needs, and does not call it Ended

#### Scenario: Past its last day
- **WHEN** an Active policy's last day has passed
- **THEN** the strip counts it under Ended

### Requirement: Clients without coverage

The overview SHALL show customers by status as one card with a single explanation, and SHALL flag customers whose status is Client but who have no policy in force today and none of unknown coverage. A pinned status SHALL NOT be flagged. The flag SHALL open those customers. With none, no flag SHALL show.

#### Scenario: Client with only a pending policy
- **WHEN** a customer was entered as Client and her only policy is Pending
- **THEN** the overview says 1 Client has no policy in force, and the link lists her

#### Scenario: Pinned
- **WHEN** a Client without coverage has a pinned status
- **THEN** she is not flagged
