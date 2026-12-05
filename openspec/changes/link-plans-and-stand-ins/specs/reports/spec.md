# Spec Delta

## ADDED Requirements

### Requirement: Stand-in amounts by plan type

The app SHALL let the user set a stand-in commission and monthly residual for each plan type. A money total
SHALL use a policy's own amount first, then its plan's confirmed amount, then its plan type's stand-in, and
SHALL say how many policies it estimated. A stand-in SHALL never be saved on a policy.

#### Scenario: Unknown commission
- **WHEN** a Medicare Advantage policy has no commission, its plan has none, and the type's stand-in is $500
- **THEN** expected commission counts $500 for it and says that 1 policy was estimated

#### Scenario: Own amount
- **WHEN** the policy gets its own commission
- **THEN** totals use it and no longer count the policy as estimated

#### Scenario: No stand-in
- **WHEN** the type has no stand-in
- **THEN** the policy is left out with an amount missing, as before
