# OpenRouter transport through Swift with streaming

Status: needs-triage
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
