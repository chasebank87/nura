# Spec Delta

## Purpose

Lets an agent turn paper printouts into checked customer records without retyping them and without sending any page outside the Mac.

## ADDED Requirements

### Requirement: Permission reminder
Before the first page of a scan, the app SHALL ask the user to confirm that they are allowed to keep the information on these pages.

#### Scenario: Not confirmed
- **WHEN** the user does not confirm
- **THEN** the app reads no page

### Requirement: Add pages
The app SHALL accept pages from a connected scanner, an iPhone or iPad camera, PDF files and image files, up to 200 pages in one scan.

#### Scenario: Several sources
- **WHEN** the user adds a PDF and then two photos
- **THEN** all pages appear in order, and the user can reorder, rotate and remove them

#### Scenario: Unreadable file
- **WHEN** a file is damaged or not a supported type
- **THEN** that file shows its reason and the other pages stay

#### Scenario: No device
- **WHEN** no scanner or camera is available
- **THEN** file choices still work and the app says what is unavailable

### Requirement: Read on the Mac
The app SHALL read text on the Mac with no network connection and SHALL straighten rotated or tilted pages.

#### Scenario: Offline
- **WHEN** the Mac has no network
- **THEN** reading works the same

#### Scenario: Blank or unreadable page
- **WHEN** no text is found on a page
- **THEN** the page is listed as unread and creates no record

### Requirement: Private pages
Page pictures and read text SHALL be kept only in encrypted storage, and SHALL be removed when the scan is finished or discarded unless the user keeps the pages as documents.

#### Scenario: Lock during a scan
- **WHEN** the app locks
- **THEN** reading stops, nothing readable is on disk, and the scan can be resumed after unlock

#### Scenario: Finish
- **WHEN** the user accepts and does not keep the pages
- **THEN** the page pictures and read text are removed

### Requirement: Find records
The app SHALL recognize tables with one customer in each row, including tables that continue on later pages, and labeled forms with one customer in each block.

#### Scenario: Continued table
- **WHEN** a table continues on the next page with the same heading
- **THEN** the heading creates no record and rows on both pages use the same columns

#### Scenario: Wrapped cell
- **WHEN** an address wraps onto a second line in its column
- **THEN** both lines belong to the same record

#### Scenario: Totals and page numbers
- **WHEN** a page has a title, date, page number or total line
- **THEN** none of them creates a record

#### Scenario: Unclear structure
- **WHEN** the app can't tell where records begin
- **THEN** it says so and lets the user mark the columns and the rows by hand

### Requirement: Match fields
The app SHALL suggest which column or label is which customer field, SHALL let the user change it, and SHALL remember the layout for the next scan.

#### Scenario: Same layout again
- **WHEN** a later printout has the same headings
- **THEN** the remembered matching is used and shown for confirmation

#### Scenario: Ignored column
- **WHEN** a column is not matched
- **THEN** its text enters no record

### Requirement: Never guess
The app SHALL keep the read text of each value, SHALL mark values that were read with low confidence or fail validation, and SHALL NOT correct a value without showing it.

#### Scenario: Two-digit year
- **WHEN** a birth date has a two-digit year
- **THEN** the value is marked and left empty until the user chooses the year

#### Scenario: Stray character
- **WHEN** a phone number was read with a letter in it
- **THEN** the value is marked, and the picture of that cell is shown beside it

#### Scenario: Name order
- **WHEN** a name is printed as last name, comma, first name
- **THEN** the app proposes first name then last name and shows the printed form

### Requirement: Review
The app SHALL show each record beside the part of the page it came from, and SHALL require the user to approve a record before it is added.

#### Scenario: Keyboard review
- **WHEN** the user reviews with the keyboard
- **THEN** they can approve, edit, skip and move to the next doubtful value without a pointer

#### Scenario: Approve the clear ones
- **WHEN** the user approves all records with no marks
- **THEN** the app shows the exact count first and leaves every marked record for review

#### Scenario: Left for later
- **WHEN** the user leaves before finishing
- **THEN** the scan, edits and decisions are kept encrypted and can be resumed

### Requirement: Sensitive numbers
The app SHALL NOT store an SSN or Medicare ID that it reads from a page, and SHALL hide any value that looks like one in the read text.

#### Scenario: SSN column
- **WHEN** a column holds values that look like SSNs
- **THEN** the column can't be matched, its values are hidden, and the app says to add them on the customer's page

### Requirement: Existing customers
The app SHALL compare each record with existing customers and with the other records in the scan, and SHALL let the user add, update or skip it.

#### Scenario: Update
- **WHEN** a record matches a customer and the user chooses update
- **THEN** the app shows each differing value, and only the chosen values change

#### Scenario: Same person twice
- **WHEN** two records in one scan are the same person
- **THEN** both are marked and no duplicate is added without a choice

### Requirement: Add approved records
Approved records SHALL be added in one undoable step. New customers SHALL be Leads with unknown contact permission unless the user chooses another status.

#### Scenario: Undo
- **WHEN** the user undoes the step before locking
- **THEN** every added customer goes to Trash and every updated value returns

#### Scenario: Count check
- **WHEN** the scan is finished
- **THEN** the app shows pages read, records found, added, updated, skipped and left, and the totals agree

#### Scenario: Scan again
- **WHEN** the same pages are scanned again
- **THEN** the app warns that they were scanned before and adds no duplicate without a choice

### Requirement: Account for every printed line
The app SHALL count printed lines from the picture, separately from the text reader, and SHALL show any line that was not read. It SHALL NOT report a scan as complete while such a line has no decision.

#### Scenario: Reader misses lines
- **WHEN** the reader returns text for only part of a page
- **THEN** the app reads that part again in overlapping pieces, and lists every line that is still unread with its picture

#### Scenario: Read twice
- **WHEN** overlapping pieces return the same text
- **THEN** it counts once

#### Scenario: Readings disagree
- **WHEN** two readings of one cell differ
- **THEN** the value is marked and both readings are offered

### Requirement: Spreadsheet printouts
The app SHALL read a spreadsheet print whose heading is only on the first page, whose later pages may be turned, tilted, shifted or scaled differently, and whose cells may be cut off or touch the next column.

#### Scenario: No heading on later pages
- **WHEN** a page has no heading and its column contents fit the layout of an earlier page
- **THEN** the app proposes the same columns, shows them over the picture, and asks the user to confirm

#### Scenario: Text runs into the next column
- **WHEN** a long value covers the next cell, or two cells touch
- **THEN** each part goes to the column its content fits, and the row is marked if more than one split is possible

#### Scenario: Cut-off value
- **WHEN** a value ends at a column edge and is cut off
- **THEN** it is marked as cut off and is not completed, except that a status may be matched to a known word the user has confirmed

#### Scenario: Number signs
- **WHEN** a cell shows only number signs
- **THEN** the value is empty and marked as not printed

#### Scenario: Placeholder words
- **WHEN** a cell holds a placeholder such as Unavailable
- **THEN** the value is empty and not marked

#### Scenario: Scanner marks
- **WHEN** a page has edge lines, smudges or faded areas
- **THEN** they create no record, and faded values are marked when readings disagree

### Requirement: One person on several lines
The app SHALL group lines that are the same person into one customer, and SHALL NOT group people only because they share a phone or email.

#### Scenario: Same member ID
- **WHEN** lines share a member ID and their names and birth dates agree
- **THEN** one customer is proposed with one policy for each line

#### Scenario: Same ID, different person
- **WHEN** lines share a member ID but their names or birth dates differ
- **THEN** they stay apart and are marked

#### Scenario: Couple
- **WHEN** two people share a phone and email
- **THEN** they stay two customers

#### Scenario: No member ID or birth date
- **WHEN** a line has only a name that matches another line
- **THEN** the app offers to group them and does not do so by itself

### Requirement: Policies from lines
When the user matches policy columns, the app SHALL propose a policy for each line with the carrier the user enters, product, member ID as policy number, sale date, effective date, end date and status. Amounts SHALL stay unknown.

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
- **WHEN** a policy with the same carrier, number, product and effective date exists
- **THEN** the app offers to update it and adds no second one by itself

#### Scenario: Text message address
- **WHEN** an email is a phone carrier's text message address
- **THEN** it is marked and left out of the email field unless the user keeps it

### Requirement: Healthy Options Allowance
The app SHALL let the user match a column to Healthy Options Allowance qualification, and SHALL keep it on the policy as Qualified, Not qualified or Unknown with the date of the scan.

#### Scenario: Printed letter
- **WHEN** the cell holds Y or N
- **THEN** the policy shows Qualified or Not qualified, as printed, with the scan date

#### Scenario: Empty or other text
- **WHEN** the cell is empty or holds anything else
- **THEN** the value is Unknown, and other text is marked

#### Scenario: Health information
- **WHEN** the user views lists, searches, reminders, or exports without choosing this field
- **THEN** the value does not appear, because it can suggest a health condition

#### Scenario: Two lines differ
- **WHEN** two policies of one person have different values
- **THEN** each policy keeps its own value

#### Scenario: Newer scan
- **WHEN** a later scan has a different value for the same policy
- **THEN** the app shows both and changes it only if the user chooses, and history keeps that it changed without the value
