# What Nura sent, and the monthly budget

Status: needs-triage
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
