# Spec Delta

## ADDED Requirements

### Requirement: Customer name parts

The app SHALL store a first name and a last name for each customer, and SHALL derive the full name from them
as first name, a space, and last name. At least one part SHALL be required. The full name SHALL never be
saved out of step with its parts.

#### Scenario: Name from the form
- **WHEN** the user enters first name "Mary Ann" and last name "Abbott"
- **THEN** the customer is saved with the full name "Mary Ann Abbott"

#### Scenario: One part only
- **WHEN** the user enters only a last name
- **THEN** the customer is saved and the full name is the last name

#### Scenario: No name
- **WHEN** both parts are empty
- **THEN** the first name field explains that a name is required and nothing is saved

#### Scenario: Whole name from elsewhere
- **WHEN** a CSV row, an event attendee or a merge brings one whole name such as "Abbott, Winifred"
- **THEN** the app saves first name "Winifred", last name "Abbott" and full name "Winifred Abbott"

#### Scenario: Suffix
- **WHEN** a whole name is "Philippa Abbott Jr."
- **THEN** the last name is "Abbott Jr."

#### Scenario: Scanned parts
- **WHEN** a printout has separate first and last name columns, or prints "VAN DER BERG, MARY ANN"
- **THEN** the scanned customer keeps the printed parts, and an edited name is split by the rules above

#### Scenario: Undo
- **WHEN** the user undoes a change to one part
- **THEN** both parts and the full name go back together

### Requirement: Order of last name

The customer list SHALL sort by last name, then first name, and a customer with no last name SHALL sort by
first name.

#### Scenario: Book order
- **WHEN** the list holds "Zed Abbott", "Cher" and "Bea Quill"
- **THEN** they appear in that order

### Requirement: Existing names

Opening a vault made before name parts SHALL split each saved name once: the last word becomes the last
name and the rest the first name, and a one-word name becomes the first name.

#### Scenario: Older vault
- **WHEN** a vault holds "Mary Ann Abbott" and "Cher"
- **THEN** after opening they have parts "Mary Ann" / "Abbott" and "Cher" / none
