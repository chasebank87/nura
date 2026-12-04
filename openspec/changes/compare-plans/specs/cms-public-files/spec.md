# Spec Delta

## Purpose

Reads the plan files CMS publishes for a plan year into stored comparison figures, so the agent can compare plans without retyping them.

## ADDED Requirements

### Requirement: Import CMS zips

The app SHALL import a CMS Landscape zip and a PBP benefits zip for a chosen plan year, or the same files already unzipped, from a location the user picks. It SHALL show their file names, sizes, release label and import date.

#### Scenario: Both files
- **WHEN** the user picks a valid Landscape zip and a valid PBP zip for the chosen year
- **THEN** the app shows a preview and replaces that year's dataset only after the user confirms

#### Scenario: Landscape only
- **WHEN** the user imports a Landscape file without PBP
- **THEN** the import succeeds and every PBP figure is unknown, with the reason "no PBP data"

#### Scenario: Wrong year
- **WHEN** the files are for a year other than the chosen one
- **THEN** the app names the year it found and imports nothing

#### Scenario: PBP year unknown
- **WHEN** neither the PBP zip or folder name nor any file in it names a plan year
- **THEN** the app says it can't tell the year and imports nothing

#### Scenario: Not a CMS file
- **WHEN** a picked zip has no Landscape CSV or no PBP `pbp_Section_A.txt`
- **THEN** the app says which file it expected and leaves the stored dataset unchanged

#### Scenario: Oversized or unsafe zip
- **WHEN** a zip is over 200 MB, unzips to over 1.5 GB, or has an entry with a path outside its folder
- **THEN** the app refuses it and reads nothing from it

#### Scenario: Interrupted import
- **WHEN** the import fails partway
- **THEN** the earlier dataset for that year stays complete and available

#### Scenario: Large file
- **WHEN** the Landscape CSV is 80 MB
- **THEN** the app reads it row by row without loading the file into the window

### Requirement: Text encoding

The app SHALL read each file as UTF-8 and SHALL fall back to Windows-1252 for a file that is not valid UTF-8.

#### Scenario: Windows-1252 file
- **WHEN** a Landscape or PBP file has a 0x92 byte in a plan name
- **THEN** the preview lists that file as Windows-1252, and the plan name, which is stored from the Landscape file, has an apostrophe

### Requirement: Figures with sources

Every stored figure SHALL record the file and column it came from. A figure the files do not give SHALL be stored as unknown, never as zero.

#### Scenario: Missing column
- **WHEN** the PBP files lack a column a figure needs
- **THEN** that figure is unknown for every plan and the preview names the column

#### Scenario: Not applicable
- **WHEN** the Landscape file says "Not Applicable" for the Part D deductible
- **THEN** the figure is stored as none, which is different from unknown

#### Scenario: Money text
- **WHEN** a Landscape value is `"$2,400.00 "`
- **THEN** the figure is 240000 cents

#### Scenario: Range
- **WHEN** PBP gives a minimum and maximum copay that differ
- **THEN** the figure is stored and shown as a range

#### Scenario: $0 from two answers
- **WHEN** PBP answers "no" to both the copay and the coinsurance question, or "no" to the deductible question, and gives no amount
- **THEN** the figure is stored as $0 with a note, and shown as "$0.00, no copay or coinsurance" or "$0.00, no deductible"

#### Scenario: No out-of-network benefit
- **WHEN** an HMO, MSA or cost plan leaves the out-of-network maximum questions blank
- **THEN** those figures are shown as "No out-of-network coverage", not unknown

#### Scenario: Shared OTC allowance
- **WHEN** PBP gives the OTC benefit no maximum of its own and lists it in a combined benefit group with a maximum in `pbp_Section_D`
- **THEN** the OTC figure is that group's amount and period, marked as shared with other benefits, with both files as its source

### Requirement: Plans left out

The import SHALL leave out employer plans and SHALL report counts of every kind of row it leaves out.

#### Scenario: PBP row with the wrong column count
- **WHEN** a PBP row has a different number of columns than its header
- **THEN** the row is not used and the preview counts it under "the wrong number of columns"

#### Scenario: Employer plan
- **WHEN** a row has an `E` contract, a plan ID of 800 or more, or an employer-only flag
- **THEN** the plan is not stored and is counted under "employer plans"

#### Scenario: Special Needs Plan
- **WHEN** a plan is a D-SNP, C-SNP or I-SNP
- **THEN** it is stored with its SNP type

### Requirement: County matching

The app SHALL match Landscape state and county names to known county codes by normalized name, and SHALL list every county it could not match.

#### Scenario: Spelling variant
- **WHEN** CMS writes `De Kalb` and Nura knows `DeKalb`
- **THEN** the rows match that county

#### Scenario: Unknown county
- **WHEN** a state and county name has no match
- **THEN** no county is guessed, the preview lists it with its row count, and the plan keeps its other counties

#### Scenario: Territory
- **WHEN** rows are for Puerto Rico
- **THEN** the preview says that Nura has no counties for that territory

#### Scenario: Whole state
- **WHEN** a drug plan row says "All Counties"
- **THEN** the plan covers every county in that state

### Requirement: Existing import kept

The app SHALL keep importing the existing three-file CSV layout.

#### Scenario: Old layout
- **WHEN** the user imports plans, areas and regions CSV files
- **THEN** they import as before, and the comparison shows only name, carrier and premium for those plans
