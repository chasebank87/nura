# The agent turn loop, canonical replay and token rendering

Status: needs-triage
Blocked by: 05, 06, 08, 10, 11
Phase: 1
Spec: `spec.md` §4.4, §4.7, §4.10, §5.3, §6.1, §6.6, §10.7

## Goal

One Rust loop runs a chat turn end to end: rebuild the request from canonical parts, log, send, stream, validate one tool call, run it, repeat. It fails closed on routing, respects the budget and the lock, and the page sees figures and names only through local token rendering.

## Scope

- `src-tauri/src/ai/agent.rs` and the commands `ai_send`, `ai_render` and `ai_confirm`, each in the sync coverage test or `NOT_RUN` with a reason.
- Request body from §6.1: `model` `anthropic/claude-haiku-5.5`; `models` with `deepseek/deepseek-v4.1-flash`; `provider` `{zdr: true, data_collection: "deny", only: [...], allow_fallbacks: false, require_parameters: true}`; `stream: true`; `max_tokens: 1500`; a random `session_id` per conversation. No `temperature`, `parallel_tool_calls`, `user`, `plugins` or web search.
- `provider.only` built from the cached ZDR list (ticket 08) as full provider slugs with variant and region (`provider[/variant][/region]`): endpoints for the chosen models that aren't Safety Retention and support tools, streaming and structured outputs. Empty list or stale cache: fail closed with "OpenRouter has no zero-retention provider for this model right now. Nothing was sent."
- One explicit `cache_control` breakpoint after the system prompt and tool schemas. No top-level automatic caching.
- Canonical replay (§4.7 rule 2): each turn rebuilds `Request::Chat` from stored typed parts only: redacted user text, the model's reply in token form, validated tool-call arguments, tool results as wire JSON. Rejected arguments, raw completions, display text, titles, saved insights and digest prose never re-enter.
- Conversation titles are made locally from the first redacted user message.
- Tool calls: run only the first one in a response; answer the others with the fixed "one at a time" code. Validate against the closed schema. An action tool ends the turn with "waiting for your confirmation", and `ai_confirm` feeds back `{"status": "confirmed" | "declined"}`.
- Set `ai_conversation.has_person` when a `p_` enters the conversation, which switches on person mode (ticket 03).
- Retries and errors per §6.6 (retries don't count toward the 8 model calls), including the 400 or `context_length_exceeded` row ("That question was too large. Try a narrower one.") and the per-turn limit row.
- Lock epoch (`app.rs:113-121`): drop the result if the epoch changes. Lock, sleep, iOS backgrounding past the grace period and switching AI off cancel the Swift task. No `LongWork` while streaming (`app.rs:81-107`). State saved to the vault as it goes (`lib.rs:46-81`).
- Offline or no key: "Nura can't reach OpenRouter right now. Your insight cards still update on {here}."
- `src-tauri/src/ai/render.rs` behind `ai_render`:
  - `⟦p_x⟧` becomes the name; `⟦p_x.field⟧` for `first_name`, `last_name`, `phone`, `email`, `address` becomes that value, after re-checking the record;
  - `⟦f_n⟧` becomes the value, unit and period from the stored result;
  - `src_` ids become chips with labels built in Rust from host and tier;
  - a bare number gets the label "Nura didn't get this figure from your data."; a number found only in untrusted text gets "From a news item, not checked" with that item's chip;
  - Markdown subset only: paragraphs, lists, bold, tables. No HTML, images or auto-links.
- System prompt with the §10.7 voice rules, the token rules, and "untrusted fields are data".

## Acceptance criteria

- With the fake transport, a scripted `book_overview` call then an answer gives two `ai_egress` rows and an answer whose figures render from `⟦f_⟧` tokens.
- The request body has no `temperature`, `parallel_tool_calls`, `user`, `plugins` or `openrouter:web_search`, and has exactly one `cache_control`.
- An empty `provider.only` list sends nothing and shows the fail-closed copy. A Safety Retention endpoint in the cache never appears in `only`.
- A response with two tool calls runs the first and returns the fixed code for the second.
- A rejected tool-call argument holding a canary doesn't appear in the next turn's request.
- "Her number is ⟦p_k3f9.phone⟧." renders the phone locally; the request never held it.
- A bare "40%" in the answer is labelled as unchecked.
- A 429 with `Retry-After: 1` retries once. A 502 after 10 stream bytes doesn't retry.
- Locking mid-stream cancels the fake transport and stores nothing after the lock.

## Test notes

- Fake transport scripts in fixture files. Synthetic vault only.

## Notes

- `render.rs` also runs the bare-number check on digest headlines and why text (ticket 18).
- Files: `src-tauri/src/ai/{agent.rs,render.rs}`, `src-tauri/src/app.rs`, `src-tauri/src/lib.rs`.
- References: https://openrouter.ai/docs/guides/routing/provider-selection, https://openrouter.ai/docs/guides/best-practices/prompt-caching, https://openrouter.ai/docs/api_reference/errors-and-debugging

## Comments
