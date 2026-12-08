# Enrollment sales and book terms

Status: resolved
Blocked by: 05, 20, 22
Phase: 0 (the tool), 1 (`find`'s `scheduled`)
Spec: `spec.md` §6.5, §7.1, §10.7, §12.4 golden 22 and 23; `tools.md` §6, §7.1, §7.2

## Goal

The owner asked "how many plans did I sell this AEP" during AEP 2026 and got 60, the policies in force, instead of the 40 sold. Asked "who is my oldest client", the assistant gave up. The assistant should know the book's words, pick the tool that answers, and try another valid way after a refused call.

## What shipped

- `enrollment_sales({season: aep | oep, year?, by?: carrier | plan_category})` in `src-tauri/src/ai/tools/book.rs`, phase 0, read-only, MCP yes (figures and a chart, no set handle).
  - It places each policy of the conversation's pinned Monday copy by the Reports page's rule. AEP of year Y means sold October 15 to December 7 of Y and effective January 1 of Y+1. OEP of Y means sold January 1 to March 31 of Y, with no check on the effective date.
  - `src/ai` may not reach `records::reports` (`privacy.rs`, `RECORD_ITEMS` and `MIXED_WORDS`), so the rule is copied as `SeasonName::place`. A test in `records/reports/enrollment.rs` places every pair of dates over two years, with either date missing, both ways and checks that the two agree.
  - The default year is the latest window that has opened on the copy's day. A window still to come, or one more than three years back, is `period_out_of_range`.
  - It releases the sold count with a breakdown by standing on the copy's day (pending, scheduled, in force, cancelled, ended), the counts left out by reason (`no_sale_date`, `no_effective_date`, `sold_later`), the year before sold up to the same day, and an optional breakdown by carrier or plan category. Every figure goes through `run.release` and the ledger, with k = 11 and the complement rule.
  - Money comes only with the commission switch on: sold commission, pending commission and first-month residual, each with its estimated and left-out counts.
  - Each figure keeps `figure_set` lineage, so `figure_set` and `show()` list the policies behind it.
- `figure_set` keys a part figure, such as a left-out count, under its own part in the ledger. Before, two `figure_set` calls on different parts of one measure got the first call's count back.
- `wire::Standing` gained `scheduled`. `find`'s `standing` filter takes `scheduled` (active, starting later), and `rows` still shows those policies as `active`.
- The descriptions now say that `book_overview` counts the book today and not sales, that `book_breakdown` counts policies in force unless `standing` says otherwise, and that `find` keeps the sort's order.
- The system prompt, shared by both configs, gained a "Book terms" block:
  - sale date and effective date;
  - in force, scheduled and pending;
  - the AEP and OEP rules in words, and that "this AEP" is the latest one that has started;
  - "sold this AEP" means `enrollment_sales`;
  - the oldest-client recipe: `find(person, status: client, sort: turns_65_on)`, then `⟦s_x#1.name⟧`.

  It also gained rules for a refused call: fix the arguments after `invalid_input`, change what another code names or use another tool, and say plainly what blocked it if nothing works. The restricted prompt adds a line: when a tool is off there, say the release config hides it and where to change it in Settings. The prompt has no date and no book data.
- The turn loop adds a fixed note, `outbound::LAST_STEP`, to a turn's eighth and last model call, so the model answers from what it found. The note is never stored.
- `figures::bare_numbers` leaves the day of a fixed rule date unlabelled (October 1, October 15, December 7, January 1 and March 31), so stating the rule doesn't mark the answer unchecked. The date must be followed by punctuation, the end of the text, a year, or a word such as "to", "until" or "of the". Any other number after a month's name stays unchecked, so "In December 12 clients renewed" and "December 7 clients switched" are still labelled.
- `enrollment_sales` reports `open: true` on the window's last day (December 7 or March 31), since that day's sales still count. `figure_set` on a sales money figure lists its estimated, undated and missing policies, and its estimated and left-out count figures list their policies too.
- `find`'s `turns_65_on` sort orders by the birth date itself, so a client born on February 29 (who has no 65th birthday of their own) sorts in place rather than last.
- Golden 22 ("How many plans did I sell this AEP?", `enrollment_sales`, the answer's figure must be the AEP count) and golden 23 ("Who is my oldest client?", `find`, a token must render the oldest client on the device). The synthetic book adds, relative to `today`, 40 AEP sales (4 cancelled) plus decoys: sold before the window, starting in February, and no sale date. It also adds a prospect older than every client. The pass bar is now 21 of 23 (`report::GOLDEN_BAR`, `GOLDEN_OF`).

## The oldest client in each config

`find(kind: person, where: [{status: client}], sort: turns_65_on)` then `⟦s_x#1.name⟧` works in the full config, in the restricted config, and in a conversation about one client. The restricted config blocks only a county filter and describe or rows about one person. The sort and the token fill in on the device. Clients with no birth date sort last, and one born on February 29 sorts in place. The count is released, or `{"lt": 11}` when the book is small, and the token still renders.

## Size

The prompt and the phase 3 tool list are about 29.5 KB, or 30 KB in the restricted config. That leaves 1 to 1.5 KB of messages beside a turn's 40 KB of results under `MAX_INPUT_TOKENS` (24,000). `agent::tests::the_prompt_and_tool_list_leave_room_for_a_turn` keeps the body under 30 KB with at least 1 KB of message room. `budget.rs` and spec §6.5 say so.

## Tests

- `tools/book/tests.rs`:
  - `aep_sales_count_policies_sold_in_the_window_that_start_january_1_not_those_in_force` checks 45 sold against 60 in force, in both configs, on a hand-counted fixture with decoys. It covers standing cells, left-out counts (24, 12, 58), prior 30, carriers and money.
  - `oep_sales_count_the_window_alone_and_a_closed_aep_counts_its_whole_window` checks OEP 14, a closed AEP 2025 of 30 with a prior of 11, and `period_out_of_range` for 2027 and 2020.
  - `the_sales_figure_lists_the_policies_it_counted` checks `figure_set` on the sold count (45) and on sold later (58).
  - `the_aep_is_still_open_on_its_last_day` checks `open: true` on a December 7 copy, with 103 sold.
  - `a_sales_money_figure_lists_the_policies_it_estimated_and_left_out` checks `figure_set` on the money figures' parts.
  - `sales_in_a_conversation_with_a_person_still_answer_by_carrier`.
  - The tool also runs in `every_call`, so the vault-value, commission-off and byte-identical tests cover it, and it has bad-input cases.
- `tools/find/tests.rs`: `the_oldest_client_is_the_first_of_the_clients_sorted_by_when_they_turn_65` runs in both configs, with and without a person chip, and has decoys. The oldest client was born on February 29. `a_scheduled_policy_is_active_and_starts_later`.
- `records/reports/enrollment.rs`: `the_assistant_places_policies_by_the_same_rule`.
- `agent/tests.rs`:
  - prompt assertions for the book terms, the recipe and the recovery rules, with no ISO dates in either prompt;
  - `the_prompt_and_tool_list_leave_room_for_a_turn`;
  - `a_refused_call_is_followed_by_a_corrected_one_and_an_answer` runs `invalid_input`, then `period_out_of_range`, then the call that works (45), then an answer with a figure and no unchecked number;
  - the step-limit test checks that only the eighth call carries the last-step note.
- `figures/tests.rs`: rule dates aren't bare numbers, and counts after a month's name still are.
- `eval/tests.rs`: `golden_22_counts_aep_sales_and_fails_on_the_count_in_force` and `golden_23_finds_the_oldest_client_in_both_configs`, plus the 23-question counts and bar.
- The canary sweep covers `enrollment_sales` (`SWEPT` and `example`), and `tools/tests.rs` checks its description, that it is not public, and its MCP flag.

## Comments
