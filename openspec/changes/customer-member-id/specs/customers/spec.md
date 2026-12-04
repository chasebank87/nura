# Spec Delta

## ADDED Requirements

### Requirement: Customer member ID

The app SHALL store an optional carrier member ID for each customer, separate from the numbers of their
policies. It SHALL hold up to 30 letters, digits, spaces and dashes, and SHALL refuse a value that is a Social
Security number or Medicare ID.

#### Scenario: Member ID on the form
- **WHEN** the user enters member ID "H12345678" and saves
- **THEN** the customer page shows it, and searching the customer list for it finds the customer

#### Scenario: Protected number
- **WHEN** the user enters a Social Security number or Medicare ID as the member ID
- **THEN** the field explains that it isn't allowed and nothing is saved

#### Scenario: Same member ID
- **WHEN** two customers have the same member ID
- **THEN** each is offered as a likely duplicate of the other

#### Scenario: Older vault
- **WHEN** a vault opens whose scanned policies hold a member ID as the policy number
- **THEN** a customer whose policies all have the same such number gets it as the member ID
