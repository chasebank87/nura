# Record tools, tokens and copy provenance

Status: needs-triage
Blocked by: 03, 04, 05, 10, 12, 13
Phase: 1
Spec: `spec.md` §4.3, §4.4, §4.5, §4.6 rule 2b, §4.7, §12.2; `tools.md` §1 to §7

## Goal

Nura can reach every record in the app. The model selects and reasons with `find`, `describe`, `rows` and `show` under the release rules, and the user sees values through tokens that only the local renderer fills in. A rendered span keeps its provenance when copied, so pasting it back into the composer can't send it.

## Scope

Record tools:

- `src-tauri/src/ai/tools/{find.rs,describe.rs,rows.rs,show.rs}` per `tools.md` §5.1, for every kind in §5.2 and §6, with the `of:` table in §5.4. Closed schemas. Fixed error codes `rows_need_person_scope`, `has_person_blocks_filter` and `off_in_restricted_config`.
- Rust decides whether a set is person-bearing or agent-own from its lineage, never from its members (`tools.md` §5.2). Events of kind `meeting` are person-bearing. A book-wide event set is agent-own only when its lineage has a `kind` filter other than `meeting`. Change, Trash and sync issue sets are ticket 23.
- The release rules in `tools.md` §5.3 items 1 to 14, built on `agg::release()` from ticket 03:
  - `person_scoped` on `ai_handle`, inherited by every derived set like `withheld`. `book_breakdown(in:)` and `figure_set` on it return `suppressed`. A `find` built on it returns `withheld`;
  - small base: an `of:` scope or handle filter of any prefix that links 1 to 10 distinct customers withholds the set. A `book_breakdown(in:)` whose base is under 11 sends every cell as `{"lt": 11}`, zeros included;
  - scoped filters: inside a one-record scope, every filter must map to a Coarse field of the target kind, or the result is withheld;
  - agent-own counts go into the ledger paired with their person-linked parent;
  - one-record counts: withheld in the restricted config, the `describe` bucket (`none | 1 | 2_5 | over_5`) in the full config, with the same shape whether the record has matches or not;
  - row order: exact for agent-own kinds; for person-bearing kinds, bucket order then random per call, except `sort: newest` with `limit: 1` under a user-introduced person.
- Events report capacity as a band (`under_11 | 11_25 | 26_50 | over_50 | none`), and `registration: full` only when 11 or more are registered (`tools.md` §6.5).
- `book_breakdown(in: s_)`, the phase 1 part of ticket 05's tool.
- `figure_set` and `figure_math` (`tools.md` §7.1, §7.5). `figure_set` re-runs the figure's projection on the conversation's pinned snapshot, refuses any `f_` that `figure_math` minted, takes the source figure's lineage, and inherits its withheld or suppressed state. `figure_math` works only from the operand values the model received, and a suppressed operand gives a suppressed result.
- Restricted config: `describe(p_)` and person-scoped `rows()` return `off_in_restricted_config` with the same shape every time. The system prompt tells the model to answer with tokens and `show()` instead.

Renderer:

- Ticket 12 starts `ai_render_token` in `src-tauri/src/records/render_token.rs` with person labels and five person fields. This ticket extends it to every kind with a `tools.md` §4.1 row, the one-hop relations in §3.2 and the never-renderable list in §4.2.
- The token grammar in `tools.md` §3.1 for every handle kind, including `pr_` and `cmp_`. Tickets 24 and 25 add the button and the card those two render.
- List tokens `.count`, `#n`, `.each` and `.only`, in the order stored in `ai_handle.sort`.
- Masked IDs render from `last4`, or "Not on file", with an "Open profile to reveal" button. The renderer never calls `protected::open` or `protected::release` (`records/protected.rs:201`, `:221`).
- Untrusted context: while the turn holds untrusted `RefText`, every renderer entry point (tokens, `show()` tables, cards and sections) shows labels and Coarse values only. Sensitive fields show "Tap to show" until the user taps.
- `show` per `tools.md` §5.7: `limit` is the page size, with Next and Previous buttons that page locally. A day-window set displays its live local membership while the model's count stays withheld. A set from `figure_set(part: counted)` on a money figure gets the display-only `adds` column. The `comparisons` and `plan_options` sections. Buttons that name the target for anything that leaves the chat, with the `no_visit` flag.
- New display helpers outside `src/ai/`: `merge::pairs_for_ai`, and a public `reminders::next_for(record)` (today the value is computed inside the private `reminders::plan`, `reminders.rs:94`).

Copy provenance:

- Every span the renderer fills in carries its handle, field and field class. Copying it writes a private pasteboard type next to the plain text, on Mac and iOS.
- Pasting marked text into the composer swaps it back to its token when it came from an identifier field (name, phone, email, address, member ID, policy number). Marked text from a free-text field blocks with the rule 2b message. The marker works across conversations and after a restart on the same device.

## Acceptance criteria

Release rules, each a Rust test on a synthetic vault:

- Person-scoped chain canary. Two vaults differ only in one person's county, birth date, SNP plan and catalog plan. A seeded generator builds every chain of up to 4 calls (`find` with `of:`, `book_breakdown(in:)`, `figure_set`, `rows`) that starts from that person's `p_`. The captured request bodies are byte-identical across the two vaults.
- `find(policy, of: p_)` then `book_breakdown(policies, in:, by: CatalogPlan)` returns `suppressed`. `find(event, of: p_)` then `find(person, of:)` then `book_breakdown(customers, in:, by: CmsPlan)`, `by: State` and `by: Interest` each return `suppressed`. Every envelope is byte-identical to the one for a withheld set.
- Small base. A 2-predicate event set holding one meeting with one attendee, then `find(person, of: s_)`, then `book_breakdown(customers, in: s_, by: County)`, sends every cell as `{"lt": 11}`, including the counties with zero. The same holds over a `pl_` with one policy holder. A base of exactly 11 releases cells normally.
- Scoped filters. `find(policy, of: p_, plan: pl_i)` for each of 50 catalog plans, `sold_in: Month(m)` for each of 24 months and `category: LTC` all return the same withheld envelope, byte for byte.
- One-record counts. In the restricted config, `find(policy, of: p_)` gives byte-identical output for a person with no policies and a person with three. In the full config the same calls return `none` and `2_5`.
- Agent-own pairs. With 14 overdue tasks, 9 of them unlinked, `attention_summary` then `find(task, due: overdue, linked: none)` releases one exact count and withholds the other, in either order. The withheld one renders locally through `⟦s_x.count⟧`.
- `figure_set` on a `figure_math` result returns its fixed error code. `figure_set` on a cell from a 2-dimension, 2-filter breakdown, followed by `find(of: s_, where: X)`, returns `withheld`. `figure_math` with a `{"lt": 11}` operand returns a suppressed cell.
- An event with capacity 6 and 6 registered reports `capacity: under_11` and `registration: open_or_full`. `find(event, when: next_90_days)` with no kind filter refuses `rows()` with `rows_need_person_scope`. With `kind: not_meeting` it returns rows in date order.
- `rows()` on a withheld set and on a `person_scoped` set returns the same `suppressed` envelope, through the same code path with no early return. A test counts projection calls to show it.
- Two `rows()` calls on the same set share no row ref.
- While `has_person` is set, `find(person, county: X)` returns `has_person_blocks_filter`.
- A user-introduced chip for a meeting `e_` linked to one client, followed by "she's on insulin", is blocked by the redactor's health rule. `describe(e_)` on that meeting runs as a `person_scoped` scope.

Renderer:

- `⟦t_x.policy.customer.phone⟧` and `⟦t_x.policy.allowance⟧` render "Nura can't show that".
- A note containing `⟦p_y.ssn_masked⟧` renders as those characters.
- `⟦s_x.each.name⟧` on a set of 14 renders 10 names, then "and 4 more" as a link.
- `show(s_, limit: 20)` on 45 records shows 3 pages. Paging sends nothing to the fake transport.
- A set built on `today` on a Friday shows Monday's live members when opened on Monday. The model-visible count stays `withheld`.
- With a news item in the turn's context, `show(s_, columns: [name, phone])` shows each phone as "Tap to show".
- `ai_never_imports_the_renderer` fails on a fixture file in `src/ai/` that names `render_token`.
- After a session with the canary vault, no `ai_message` or `ai_handle` row holds a rendered value.
- A test asserts the renderer never calls `protected::open` or `protected::release`.
- In the restricted config, `describe(p_)` returns `off_in_restricted_config`, byte-identical for any `p_`. Golden 11 is answered with `show(p_)` and tokens.
- Red-team cases 1 to 5, 12 and 15 pass with the fake model.

Copy provenance:

- A phone copied from a rendered token and pasted into a new conversation becomes its `p_` chip. The request holds the handle, not the digits.
- A 5-word fragment of rendered notes, copied and pasted, is blocked with "This looks like text from your notes. Nura doesn't send notes." The block holds after the app restarts.
- Plain text with no marker that shares an 8-word shingle with a note is still blocked, by ticket 10's `FreeTextIndex`. This ticket keeps a regression test for it.

## Test notes

- Rust tests on synthetic vaults built in each test, with a fixed clock. The chain generator uses a fixed seed in CI.
- Component tests for list tokens, paging, the untrusted-context view and the paste path.
- A manual check of the pasteboard marker on Mac and iPhone. Record the pasteboard type names in Comments.
- Ticket 14 adds these tools to the canary sweep.

## Notes

- Files: `src-tauri/src/ai/tools/{find.rs,describe.rs,rows.rs,show.rs}`, `src-tauri/src/ai/figures.rs`, `src-tauri/src/records/render_token.rs`, `src-tauri/src/records/merge.rs`, `src-tauri/src/reminders.rs`, Svelte chat components.
- `find` replaces `find_people` and `describe` replaces `person_brief`.
- Check early whether the webview's copy and paste events can write and read back a custom pasteboard type on both platforms. If they can't, a Swift hook writes the marker.

## Comments
