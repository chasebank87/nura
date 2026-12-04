# Spec Delta

## MODIFIED Requirements

### Requirement: Policies from lines
When the user matches policy columns, the app SHALL propose a policy for each line with the carrier the user enters, product, policy number when a column holds one, sale date, effective date, end date and status. A member ID column SHALL fill the customer's member ID. Amounts SHALL stay unknown.

#### Scenario: Member ID column
- **WHEN** a printout has a "Member ID" or "Humana ID" column
- **THEN** it is matched to the customer's member ID, and the policy number stays empty

#### Scenario: Short heading names
- **WHEN** the headings read "MbrLastName" and "MbrFirstName", even when they touch
- **THEN** they are matched to last name and first name, as two columns

#### Scenario: Status words
- **WHEN** the printout has its own status words
- **THEN** the user confirms once what each means, and the choice is remembered for that layout

#### Scenario: Future policy
- **WHEN** a status means active and the effective date is in the future
- **THEN** the policy is Active and shows as Scheduled

#### Scenario: Application
- **WHEN** a status means an application that is not finished
- **THEN** the policy is Pending

#### Scenario: Conflicting dates
- **WHEN** the end date is before the effective date, or a required date is missing
- **THEN** the line is marked and adds no policy until the user decides

#### Scenario: Same policy again
- **WHEN** a policy with the same carrier, policy number (or else the customer's member ID), product and effective date exists
- **THEN** the app offers to update it and adds no second one by itself

#### Scenario: Text message address
- **WHEN** an email is a phone carrier's text message address
- **THEN** it is marked and left out of the email field unless the user keeps it
