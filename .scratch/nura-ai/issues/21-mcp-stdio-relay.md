# MCP stdio relay for Claude Desktop and Claude Code

Status: needs-triage
Blocked by: 14, 25
Phase: 5
Spec: `spec.md` §9.2, §5.4

## Goal

External MCP clients on the Mac can use Nura's public and aggregate tools through a small helper that relays to the running app. Pairing is keyed on the client's code signature, and MCP gets tighter release limits than the in-app agent.

## Scope

- Spike first. Confirm how to read the parent process's audit token and code-signing identity (team ID and bundle ID) on macOS, and that a second signed binary in `Nura.app/Contents/MacOS/` passes notarization. Record results in Comments before the rest.
- `nura-mcp`, signed with the app, built with `rmcp` pinned to an exact version (3.12.1 today, features `transport-io` and `transport-async-rw`).
- Both protocol eras: `server/discover` and request `_meta` for MCP 2026-07-28, and the `initialize` handshake for 2025-11-25 clients, each with its own tests.
- Relay only: newline-delimited JSON-RPC over a Unix socket, mode 0600, in a 0700 folder under Application Support. The helper never opens the vault and holds no secrets.
- Fails closed: app not running, vault locked or feature off returns `isError` with "Open Nura and unlock it to use these tools."
- Client identity: the helper sends the parent's signer to the app on connect. The app keys pairing on the signer, not `clientInfo`. An unsigned or unverifiable parent shows as "Unverified app ({path})", needs approval every session, and never matches a verified pairing.
- Pairing dialog: "Claude Desktop (signed by Anthropic) wants to read your book's totals and public plan data. It sends what it reads to its own AI provider, which may keep it." Allow or Deny, stored in `ai_mcp_client` (device-only, Mac only), revocable in Settings.
- Tool subset (ADR point 10): MCP "yes" and "counts only" tools with `readOnlyHint: true`. "Counts only" returns the count cell without a set handle; their forward-looking counts use the Monday weekly snapshot (ticket 03). No `describe(p_)`, `find(person)`, proposal tools, actions or `web_research`. `market_news` without `my_areas`.
- MCP release policy: periods snap to months, quarters or years; filters limited to one dimension; a daily ledger per client; 200 aggregate calls a day and 60 calls a minute per client.
- Results are the same wire types, pass `tripwire::scan`, and get an `ai_egress` row with the client's verified name. Raw JSON-RPC traffic isn't stored.
- `privacy.rs`: an allowlist entry for the socket code.
- Settings: "Let other AI apps use Nura's tools" (off by default), the paired clients list, and a copyable `claude_desktop_config.json` snippet with the helper's absolute path. No MCP on iOS, no local HTTP.

## Acceptance criteria

- Red-team case 18: `describe` isn't in `tools/list`, and a call to it fails and is logged.
- `tools/list` returns exactly the "yes" and "counts only" tools. `turning_65` returns a count and no `s_`.
- `tools/list` includes `plan_search`, `plan_service_area`, `market_summary`, `rank_plans` and `figure_math`, and leaves out `find`, `describe`, `rows`, `show`, `app_status`, `plan_tasks`, `compare_plans_for` and every action (`tools.md` §5.1, §8.1, §9.2).
- A two-filter `book_breakdown` from MCP returns the fixed error code.
- The 201st aggregate call in a day and the 61st in a minute are refused.
- A client that changes its `clientInfo` name but keeps its signer matches its pairing. An unsigned parent never does.
- With the vault locked, every call returns the fixed `isError` text.
- A seeded leak in a result is blocked before it reaches the socket.
- Socket 0600, folder 0700, checked in a test.
- Both handshake paths pass their tests.
- Claude Desktop with the snippet lists the tools and runs `plans_in_area` in a manual test.

## Test notes

- An in-process test client over the socket, synthetic vault. Manual Claude Desktop check recorded in Comments.

## Notes

- Files: a `nura-mcp` bin target, an MCP module under `src-tauri/src/ai/`, `src-tauri/src/privacy.rs`, signing config in `tauri.conf.json`.
- References: https://github.com/modelcontextprotocol/rust-sdk, https://modelcontextprotocol.io/specification/2026-07-28/changelog.md, https://modelcontextprotocol.io/specification/2026-07-28/basic/transports.md, https://modelcontextprotocol.io/docs/develop/connect-local-servers, https://modelcontextprotocol.io/docs/2026-07-28/tutorials/security/local-server-security.md

## Comments
