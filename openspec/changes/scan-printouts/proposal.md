# Proposal

## Why

Some agents can only print their book of customers to paper. Retyping it is slow and adds mistakes. Nura can read the pages on the Mac and turn them into customers the agent checks.

## What Changes

- Add pages from a scanner, an iPhone or iPad camera, a PDF or image files.
- Read the text on the Mac with Apple's Vision framework. Nothing leaves the Mac.
- Find tables and labeled forms, and let the user match columns or labels to customer fields once for each printout layout.
- Show each record beside its picture, mark doubtful values, and add nothing until the user approves it.
- Group lines that are the same person and propose a policy for each line.
- Account for every printed line, so a missed line is shown and never silently lost.
- Match against existing customers, and add or update them in one undoable step.

Out of scope: handwriting as a supported input, SSN and Medicare ID from paper in the first version, activities from paper, and getting around a workplace's controls by any means other than paper the user is allowed to have.

## Capabilities

### New Capabilities

- `printout-scanning`: reading paper printouts and turning them into reviewed customers

### Modified Capabilities

None.

## Impact

Adds a Swift text reader, a Rust module, and a screen under Customers. It needs no network and no new cloud service.
