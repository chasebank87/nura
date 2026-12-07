# What Nura sent, and the monthly budget

Status: resolved
Blocked by: 04, 08
Phase: 1
Spec: `spec.md` §4.9, §6.5, §6.6

## Goal

Every HTTP attempt is recorded on the device before its bytes go to Swift, the copy never claims "Nothing was sent" unless that is certain, and no call can push spend past the device's monthly cap.

## Scope

- Columns for `ai_egress` and `ai_usage` (tables registered in ticket 04, both device-only).
- `ai_egress`, one row per HTTP attempt: device id, time, destination (`openrouter` or an MCP client's verified name), path, exact request bytes in token form, sanitized routing options, requested model, model and provider that served it, generation id, status, tools called, suppressed-cell count, redaction counts by kind, cost.
- Statuses: `prepared`, `blocked` (never handed to Swift), `sent`, `response received`, `response discarded` (after a lock or cancel), `delivery unknown` (timeout, cancel or stream error after handoff), `failed before send`.
- Write-before-send. If the write fails, nothing is sent.
- Never stored: the API key, OAuth codes and verifiers, upstream error bodies, response headers, raw JSON-RPC traffic, replaced values. Failures are fixed codes.
- Backup restore: rows from another device id show under "From another device" and don't count toward this device's budget.
- Retention 13 months by default, 1 to 24, and "Delete all".
- Copy rule: "Nothing was sent" only for `blocked` and `failed before send`. Otherwise "Nura can't tell whether OpenRouter got this request."
- `ai_usage` (month, cost, requests, device id) from `usage.cost` on every response.
- Cap per device, default $5, $1 to $100.
- Reservation before each call: input tokens × price, plus `max_tokens` × price, plus server-tool fees for web research. Prices come from the cached `GET /api/v1/models` list (ticket 08). Refuse if it would pass the cap. Settle on response. An attempt with unknown delivery keeps its reserve.
- Cap copy: "You've reached this month's Nura budget on {here} ($5.00). It resets on {first day of next month}, or you can raise it in Settings." `{here}` from `src/lib/app/device.ts`. The date is computed.
- Per-turn limits: 8 model calls (retries don't count), 40 KB of tool results, 12,000 input tokens per call. On reaching one: "I stopped after 8 steps. Here's what I found so far." with a Try again button.
- Structured calls batch to stay under the per-call limit (news quarantine: 10 items per call).
- Commands for the page: per-answer cost, month-to-date spend, the cap, and the request list with a blocked filter.

## Acceptance criteria

- A failing `ai_egress` insert means the fake transport receives no bytes, and the user sees "Nothing was sent."
- A tripwire block writes a `blocked` row with the match kind and no body bytes.
- A cancel after handoff writes `delivery unknown` and the copy says "Nura can't tell whether OpenRouter got this request."
- A response after a lock writes `response discarded`.
- Each retry gets its own row.
- With $4.99 spent and a $0.02 reserve, the call is refused. Two concurrent calls can't both reserve past the cap.
- A `delivery unknown` attempt's reserve stays in the month's spend.
- Restored rows with another device id don't count toward this device's spend.
- On 2026-12-20 the cap copy names January 1, 2027.
- A 9th model call in a turn stops the turn with the exact message. A turn with 8 calls and 2 retries runs to the end.
- A grep of `ai_egress` after a faked session, including an OAuth exchange, finds no key, code or verifier.

## Test notes

- Fake transport, synthetic conversations, a test price table.

## Notes

- Files: `src-tauri/src/vault/db.rs`, `src-tauri/src/ai/{outbound.rs,agent.rs}`, a budget module.
- Usage accounting: https://openrouter.ai/docs/cookbook/administration/usage-accounting

## Comments

### 2026-12-06: built

What was built:

- `src-tauri/src/records/ai_sent.rs` holds the SQL, since `src/ai/` may hold none. A new migration after `AI_TABLES` adds the `ai_egress` columns: destination, path, body (the exact bytes as text), routing, requested and served model, provider, generation id, status (checked against the seven statuses), code, tools, suppressed cells, redaction counts, month, reserve, cost, retry, conversation and turn. `ai_usage` keeps the columns ticket 04 gave it. `reserve` checks the month's spend and inserts the `prepared` row in one `IMMEDIATE` transaction, so two calls can't both pass on the same spend. A row's reserve counts while it has no cost and its status may have been billed.
- `src-tauri/src/ai/sent.rs` has the statuses (`Stage`), the copy, and `send`, which is the one way to hand a body to the transport. It writes the `prepared` row with its reserve, marks it `sent`, sends, then settles the row. If either write before the handoff fails, the transport gets nothing and the outcome says "Nothing was sent." A tripwire block writes a `blocked` row with the match kind as its code and no body. `send_with_retries` retries 429, 502 and 503 before any stream byte up to twice, honoring `Retry-After`, and gives each attempt its own row. A reply after a lock or cancel is `response_discarded`. A timeout, cancel or broken stream after the handoff is `delivery_unknown` and keeps its reserve. A non-200 reply settles at $0. If the settle fails because the vault locked, it waits in memory (status, code, ids and cost only) and `recover` writes it at the next unlock. `recover` also marks rows a crash left `prepared` or `sent` as `delivery_unknown`, and purges rows past retention. Retention is the device-only setting `ai.sent_months`: 13 by default, 1 to 24. Commands: `ai_sent_list` (with the blocked filter and a `from another device` flag), `ai_sent_body`, `ai_sent_answer` (per-answer cost and bytes), `ai_sent_months_set` and `ai_sent_delete_all`.
- `src-tauri/src/ai/budget.rs` has the cap (`ai.budget`, device-only, $5 default, $1 to $100), the reset day, the reserve (input tokens at the input price plus `max_tokens` at the output price plus $0.02 per web search, using the dearest of the requested models), `Steps` for the per-turn limits (8 calls, 40 KB of tool results), the 12,000-token check, `batches` for structured calls (10 news items a call) and `STOPPED`. Commands: `ai_budget_get` and `ai_budget_set`.
- `src-tauri/src/ai/outbound.rs`: `Blocked::Tripwire(Match)` with fixed codes for ticket 10 to return. `transport.rs`: `Failure::code`, `Route::CHAT_PATH`, and `Streamed.status`.
- `src/lib/ai/sent.ts` has the row and status types, the cap copy with `{here}` and the computed date, the cost text ("$0.002") and the "Sent to OpenRouter · 3.1 KB" line, for ticket 13.
- `privacy.rs` lets `src/ai/` name `records::ai_sent`. `sync/coverage.rs` runs the seven new commands. `records/trash.rs` calls `sent::recover` at unlock.

Tests: 19 in `ai::sent`, 11 in `ai::budget`, 4 in `records::ai_sent`, 1 in `ai::key` (a session with a code exchange, retries, a cancel, a 401 and a block leaves no key, code or verifier in `ai_egress`), and 3 in `scripts/ai-sent.test.ts`. They cover each acceptance criterion: the failing insert, the tripwire row, cancel and lock, a row per retry, the $4.99 refusal, two threads on two connections to one vault file, a held reserve, restored rows from another device, the January 1, 2027 copy, the 9th call, and 8 calls with 2 retries.

Choices and deviations:

- Only requests with a body get rows. The bodiless GETs for the key check, the ZDR list and the model list carry no vault data, and the catalog in `transport.rs` has no vault access, so they aren't logged.
- Nura has no tokenizer, so input tokens are estimated high, at one per three bytes. The same estimate drives the reserve and the 12,000-token limit.
- The web search fee is $0.02 a search: five results at OpenRouter's $4 per 1,000.
- "Delete all" moves reserves that still count into `ai_usage` before it deletes, so clearing the record can't free room under the cap.
- A reply that reaches Nura without `usage.cost` keeps its reserve.
- Delivery copy lives in Rust (`Stage::copy`), since the turn loop returns it. The cap copy is in `sent.ts`, because `{here}` comes from `device.ts`.
- `send` streams. Structured calls with `stream: false` (ticket 18) need a whole-body path through the same row writes.
- The real `Db` for `Shared` doesn't check the lock epoch. Ticket 12 passes `current` for that.

Full lib suite: 975 passed, 9 ignored. Clippy, fmt, `bun run check` and `bun test scripts` (127 passed) are clean. An OCR review of the change found one medium problem, which is fixed: a 200 reply without `usage.cost` released its reserve and charged nothing. It now keeps the reserve.

### 2026-12-06: review fixes

An OCR review of 539cb98 found two medium problems, both fixed with tests:

- `budget::reserve` priced a call with `max_tokens` 0 at its input alone, so an unbounded reply could pass the cap. Such a call now has no reserve and is held as unpriced.
- `ai_sent_list` returned the newest 1,000 rows and no more, so Settings couldn't list every request over 13 months. It now takes an optional `offset` and returns pages of 200, newest first. A page shorter than 200 is the last.

Left as low: `costText` shows a cost under $0.001 as "$0.000".
