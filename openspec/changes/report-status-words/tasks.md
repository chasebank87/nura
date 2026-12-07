# Tasks

- [x] 1 Add `money::scheduled`; `scheduled_commission_waits_for_the_start_and_leaves_pending_out` passes
- [x] 2 Add the "Not started yet" overview figures; `dashboard_counts_exact_records_and_says_what_is_missing` checks the section and an empty Scheduled
- [x] 3 Replace the Active mix filter with Scheduled; the mix test counts a scheduled policy and leaves out a started one
- [x] 4 Place each AEP or OEP policy once in the status strip; `a_closed_aep_compares_whole_windows_and_shows_who_is_in_force` checks In force and Ended
- [x] 5 Show the group and legends in the overview and the strip; `bun run check` passes
- [x] 6 Fold customers by status into one card with one explanation; `bun run check` passes
- [x] 7 Flag Clients with no coverage today; `dashboard_counts_exact_records_and_says_what_is_missing` checks a client with only a pending policy and a pinned one
