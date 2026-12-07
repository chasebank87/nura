# Spec Delta

## ADDED Requirements

### Requirement: Enrollment period membership

The app SHALL place a policy in the AEP of year Y when its sale date is from October 15 to December 7 of Y and its effective date is January 1 of Y+1. It SHALL place a policy in the OEP of year Y when its sale date is from January 1 to March 31 of Y, whatever its effective date. A policy SHALL count whatever its status today, including Pending, Scheduled and Cancelled. A deleted policy SHALL never count.

#### Scenario: AEP sale for next year
- **WHEN** a policy was sold on 2026-11-02 and takes effect 2027-01-01
- **THEN** it counts in AEP 2026

#### Scenario: Sold in the AEP window but starting another day
- **WHEN** a policy was sold on 2026-11-10 and takes effect 2026-12-01
- **THEN** it is not in AEP 2026 and is not listed as left out

#### Scenario: AEP sale without an effective date
- **WHEN** a pending policy was sold on 2026-10-20 and has no effective date
- **THEN** AEP 2026 lists it as left out without an effective date

#### Scenario: January start without a sale date
- **WHEN** a policy takes effect 2027-01-01 and has no sale date
- **THEN** AEP 2026 lists it as left out without a sale date

#### Scenario: OEP sale
- **WHEN** a policy was sold on 2026-02-10
- **THEN** it counts in OEP 2026, whatever its effective date

#### Scenario: OEP start without a sale date
- **WHEN** a policy takes effect February 1, March 1 or April 1 of 2026 and has no sale date
- **THEN** OEP 2026 lists it as left out without a sale date

### Requirement: Enrollment period report

The reports page SHALL offer an AEP report and an OEP report. Each SHALL show one year's window and SHALL offer every year that has a counted or left-out policy, plus the latest window that has opened. A window that has not opened SHALL NOT be offered, and the app SHALL refuse a request for one, or for days that are not a whole window.

For the chosen year the report SHALL show:
- policies sold
- the count in each status today (Pending, Scheduled, Active, Cancelled, Ended), each as a share of policies sold
- expected commission of the policies that have started or are set to start, including those whose effective date is still to come
- pending commission of the policies that are Pending today, in no other total
- monthly residual at start: each policy's expected residual for the month it starts
- policies in force today, once a policy of that year could have started
- policies sold each week, beside the same week a year earlier when that year has sales
- policies sold and expected commission by carrier and by plan type
- policies sold, expected commission and monthly residual at start for every year

Amounts SHALL use the policy's own amount, then its plan's confirmed amount, then its plan type's stand-in, and each figure SHALL say how many policies it estimated and list the policies whose amount is missing.

#### Scenario: Open AEP
- **WHEN** today is 2026-12-06 and a policy sold in AEP 2026 is Active with an effective date of 2027-01-01
- **THEN** it counts in policies sold, as Scheduled, in expected commission and in monthly residual at start

#### Scenario: Pending sale
- **WHEN** a policy sold in AEP 2026 is Pending
- **THEN** it counts in policies sold and in pending commission, and not in expected commission

#### Scenario: Cancelled before it started
- **WHEN** a policy sold in AEP 2026 was cancelled before its effective date
- **THEN** it counts in policies sold as Cancelled and adds no commission or residual

#### Scenario: No sales
- **WHEN** no policy counts in the chosen year and none is left out
- **THEN** the report says no policies were sold in that year, states the rule, and still shows every year

#### Scenario: Sale dated after today
- **WHEN** today is 2026-12-06 and a policy in the AEP 2026 window has a sale date of 2026-12-07
- **THEN** no figure counts it, and policies sold lists it as left out with a sale date still to come

#### Scenario: Missing amount
- **WHEN** a counted policy has no commission of its own, on its plan or on its plan type
- **THEN** expected commission leaves it out with an amount missing, and when every amount is missing the value is "Not available", not zero

#### Scenario: Window not opened
- **WHEN** the request names AEP 2027 before 2027-10-15
- **THEN** the app refuses it, and the page shows the latest window that has opened instead

#### Scenario: Error
- **WHEN** the report cannot be read
- **THEN** the page shows the error the other reports show, and no figures

### Requirement: Year against year

While a window is open, policies sold, expected commission and monthly residual at start SHALL be compared with the same window a year earlier up to the same day. After it closes they SHALL be compared with the whole earlier window. With no sales in the whole earlier window there SHALL be no comparison; with sales only later in it, the comparison SHALL be with zero. The comparison SHALL count the earlier year's left-out policies. The earlier year's amounts use its policies as they stand today, and the formula text SHALL say so.

#### Scenario: Same day last year
- **WHEN** today is 2026-12-06, AEP 2025 has sales on 2025-11-03 and 2025-12-07
- **THEN** AEP 2026 is compared with 1 policy sold from 2025-10-15 to 2025-12-06

#### Scenario: Early in the window
- **WHEN** today is 2026-10-20 and AEP 2025's only sale was on 2025-11-03
- **THEN** policies sold is compared with 0 sold from 2025-10-15 to 2025-10-20

#### Scenario: No earlier year
- **WHEN** the year before has no sales
- **THEN** the figures show no comparison

### Requirement: Enrollment records and PDF

Every figure of these reports SHALL open its records, its base and each left-out group at `/reports/records`, made again from the same request. The list SHALL show each policy's sale date. The PDF SHALL be titled with the period and year and hold every figure and how it is made.

#### Scenario: Open a left-out list
- **WHEN** the agent opens the policies left out without a sale date
- **THEN** the list holds exactly those policies, with a sale date column that reads Not set
