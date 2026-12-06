# OpenRouter transport through Swift with streaming

Status: resolved
Blocked by: 02
Phase: 1
Spec: `spec.md` §5.2, §6.1

## Goal

Rust can send an `Outbound` body to OpenRouter and stream the answer back, through a Swift file that can reach only `openrouter.ai` on a fixed list of paths. No HTTP or TLS crate enters the Rust tree.

## Scope

- `swift/shared/AiRequest.swift`, following `swift/shared/CmsDownload.swift`:
  - ephemeral `URLSession`, HTTPS only, host fixed to `openrouter.ai`, default port;
  - method and path allowlist: `POST /api/v1/chat/completions`, `GET /api/v1/key`, `POST /api/v1/auth/keys`, `GET /api/v1/endpoints/zdr`, `GET /api/v1/models`;
  - no cookies, cache or credential store; TLS 1.2 minimum; redirects refused;
  - body capped at 2 MB out and 4 MB in; 45 s to first byte and 180 s total;
  - the bearer header added in Swift from the Keychain item (ticket 09);
  - header `X-OpenRouter-Title: Nura` only, no `HTTP-Referer`.
- A delegate-based data task that calls `ns_ai_chunk(ctx, ptr, len)` per chunk, like `SyncBytes`/`take_bytes` (`sync/bridge.rs:265-300`). `ns_ai_cancel(id)` cancels.
- `src-tauri/src/ai/transport.rs`: takes only `&Outbound` and is the only caller of `ns_ai_request`. Parses SSE, skips `:` keep-alive lines, treats an `error` event inside a 200 stream as a failure, and treats a 200 body with `error` and no `choices` as a failure.
- Failures map to fixed codes. Upstream error bodies and response headers are not kept.
- A `trait Transport` seam with a fake, like `trait Web` in `records/cms/download.rs:140-143`.
- Each turn runs on its own thread. Deltas reach the page through the Tauri event `nura-ai` with the conversation id; the page re-reads through a command if it misses one.
- A cached ZDR endpoint list from `GET /api/v1/endpoints/zdr`, at most 24 hours old, for ticket 12's `provider.only`. Keep each endpoint's full provider slug with variant and region (`provider[/variant][/region]`) and its Safety Retention flag. A stale cache that can't refresh is reported as such, so callers fail closed.
- A cached model and price list from `GET /api/v1/models`, for the Settings model list (ticket 13) and the budget reservation (ticket 11).
- `privacy.rs`: replace `NETWORK_FILE` and `CMS_HOST` (`privacy.rs:44-48`) with the `NETWORK` table from §5.2, with the `AiRequest.swift` row. The `PublicFetch.swift` row waits for ticket 17. `AiKey.swift` makes no request and isn't in the table.

## Acceptance criteria

- `privacy::tests::only_the_ai_transport_reaches_the_ai_request`, modelled on `only_the_download_reaches_the_swift_request` (`privacy.rs:136-149`), fails if another file names `ns_ai_request`.
- The host tests iterate `NETWORK`. A fixture naming `example.com` in `AiRequest.swift` fails them.
- `no_http_or_tls_crate_is_in_the_tree` and `a_macos_build_has_no_http_or_tls_client` (`privacy.rs:182-275`) pass unchanged.
- SSE parser tests: a chunk split mid-line, `:` keep-alive lines, an `error` event after content, a 200 body with `error` and no `choices`, `[DONE]`.
- Swift refuses `GET /api/v1/chat/completions`, an unlisted path, a redirect and a body over 2 MB, each with a fixed code.
- The ZDR cache refreshes after 24 hours and reports stale when the refresh fails.
- Cancelling mid-stream stops chunk callbacks within one second in a manual Mac test.

## Test notes

- Rust tests use the fake transport. No test calls the real API.
- One manual run against OpenRouter with a throwaway key and a synthetic prompt. Record it in Comments.

## Notes

- Files: `swift/shared/AiRequest.swift`, `src-tauri/src/ai/transport.rs`, `src-tauri/src/privacy.rs`, the Swift bridge headers.
- Streaming: https://openrouter.ai/docs/api_reference/streaming
- Overview: https://openrouter.ai/docs/api_reference/overview
- Models: https://openrouter.ai/docs/api_reference/models

## Comments

### 2026-12-06: built

What was built:

- `src-tauri/swift/shared/AiRequest.swift`: ephemeral `URLSession` with no cookies, cache or credential store, TLS 1.2 minimum, HTTPS to `openrouter.ai` on the default port only. Allowed routes are `POST /api/v1/chat/completions`, `GET /api/v1/key`, `POST /api/v1/auth/keys`, `GET /api/v1/endpoints/zdr` and `GET /api/v1/models`, with no query string or fragment. Every redirect is refused. Bodies are capped at 2 MB out and 4 MB in. The idle timeout is 45 s (which covers the first byte) and the total is 180 s. Headers are `X-OpenRouter-Title: Nura`, `User-Agent: Nura` and the bearer header, with no `HTTP-Referer`. A delegate data task hands each 200 chunk to Rust through the `ns_ai_chunk(ctx, ptr, len)` callback. `ns_ai_cancel(id)` holds the transfer's lock, so once it returns no further chunk arrives. A non-200 reply keeps at most 64 KB of its body; Rust reads a code from it and drops it. Fixed codes run from -1 to -8.
- `src-tauri/src/ai/transport.rs`: `Route` (only `Chat(&Outbound)` carries a body), `trait Transport`, `OpenRouter` (the only caller of `ns_ai_request`), `Failure` codes with `before_send()` and `retryable()`, and an `Sse` parser. `stream()` keeps partial text when a failure comes partway; `call()` handles one-shot JSON replies. Turns run on their own thread (`start`, `cancel`, `cancel_all`), send deltas as the `nura-ai` event through `emitter(app)`, and the `ai_turn` command reads a turn again. `Catalog` caches the ZDR list (full `provider[/variant][/region]` slug, the Safety Retention flag, and tools and structured-output support) and the model and price list, each for at most 24 hours.
- `src-tauri/src/ai/transport/fake.rs`: the scripted fake transport, `pub` under `cfg(test)` so ticket 12 can use it.
- `src-tauri/src/privacy.rs`: the `NETWORK` table replaces `NETWORK_FILE` and `CMS_HOST`, and the tests iterate it. New tests: `only_the_ai_transport_reaches_the_ai_request` and `a_host_outside_the_table_fails_the_check`, whose `example.com` fixture in `AiRequest.swift` fails. `no_http_or_tls_crate_is_in_the_tree` and `a_macos_build_has_no_http_or_tls_client` pass unchanged.
- `src-tauri/src/sync/coverage.rs` runs `ai_turn`. `capabilities/default.json` gains `allow-ai-turn` (written by build.rs).

Tests: 19 in `ai::transport` and 2 new in `privacy`. The SSE tests cover a split at every byte (including inside a UTF-8 character), `:` keep-alives, multi-line data, an error event after content, `event: error`, a 200 body with `error` and no `choices`, `[DONE]`, and a missing `[DONE]`. The other tests cover status codes; the Swift refusals of `GET /api/v1/chat/completions`, an unlisted path and a body over 2 MB (-5 and -6); a redirect (-2); the route and host allowlist; the ZDR cache refreshing after 24 hours and reporting stale when the refresh fails; the model cache; turns and their events; and a cancel mid-stream with the fake. Full lib suite: 920 passed, 8 ignored. Clippy and fmt are clean.

Choices and deviations:

- Ticket 09 owns the key. For now `AiRequest.swift` reads a Keychain generic password with service `com.chasebank87.nura.openrouter` and account `key`. AiKey.swift should write that item, or move the reader into its own file. The code exchange route sends no bearer header.
- `GET /api/v1/models` takes no query string, because the allowlist refuses queries. Ticket 13 filters the full list on the device, using the model's `supported_parameters` and the cached ZDR list.
- The ZDR list has no streaming flag per endpoint, so only tools (`tools`) and structured outputs (`structured_outputs`) are recorded. An endpoint with no `safety_retention` flag counts as Safety Retention.
- Swift passes `Retry-After` to Rust as a number of seconds (0 to 3600) so the retries in §6.6 can honor it. No other header goes through. A 503 under strict routing can't be told apart from a plain 503 without reading the message, so both map to `unavailable`.
- The turn state is in memory. `cancel_all()` is for the lock and the off switch, which ticket 12 wires up along with the lock epoch.
- Not run, because the workflow forbids real requests and real keys: the manual run against OpenRouter with a throwaway key, and the manual Mac test that a cancel stops chunk callbacks within one second. The cancel guarantee holds by construction (the transfer lock), and a test checks it with the fake. The owner should run both once ticket 09 can store a key.

### 2026-12-06: review fixes

An OCR review of the ticket's commit found three medium problems and one flaky test. All four are fixed.

- **The model list now uses the spec's filter.** §6.3 and ticket 13 call `GET /api/v1/models?supported_parameters=tools,structured_outputs&zdr=true`. Swift refused every query, so Rust asked for the whole catalogue, which could pass the 4 MB cap. Swift now allows that one fixed query on that one route, and still refuses any other query, the bare path, and a fragment. `Route::Models.path()` returns the path with the query.
- **A 403 budget block is told apart from a guardrail or moderation block.** §6.6 says a budget block waits until `resets_at`, and the transport is the only code that reads the error body. A 403 whose `error.metadata` has `limit_source` or `resets_at` now maps to `Failure::Blocked`. Any other 403 stays `Forbidden`. `Streamed.resets_at` keeps that one number in Unix seconds. It accepts seconds, milliseconds or an RFC 3339 string, since the docs don't give the format. `call()` returns only the code; ticket 18 can widen it if structured calls need the time.
- **The catalog lock no longer spans a request.** `CATALOG` was a `Mutex<Catalog>` with `&mut self` methods, so a caller would hold it for up to 180 s while a refresh ran. Each list now has its own lock, held only to read or replace the list. Two callers that both find a list stale may both refresh it.
- **A flaky test is fixed.** `cancel_all()` forgets every finished turn in the shared `TURNS` map, so the turn tests raced each other. They now run one at a time.

Left open, all low: a late `ns_ai_cancel` for a finished id adds it to `cancelledEarly`, and that set is cleared past 64 entries. `TURNS` keeps each conversation's last answer in memory until `cancel_all`. The test-only `ns_ai_allowed` and `ns_ai_redirect_outcome` symbols ship in the binary, but they open no connection.
