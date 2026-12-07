# MCP stdio relay for Claude Desktop and Claude Code

Status: resolved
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

### 2026-12-07 (agent)

#### Spike

- Parent identity. `getppid()` gives the parent's pid. `task_name_for_pid` gives its task name port, and `task_info(TASK_AUDIT_TOKEN)` gives its audit token. `SecCodeCopyGuestWithAttributes` with `kSecGuestAttributeAudit` turns the token into a `SecCode` for that one process, so a reused pid can't stand in for it. `SecCodeCheckValidity` checks the signature, and `SecCodeCopySigningInformation` gives `kSecCodeInfoTeamIdentifier`, `kSecCodeInfoIdentifier` and the leaf certificate, whose subject names the organization ("Developer ID Application: Example Inc (TEAM)" gives "Example Inc"). After reading the token the helper checks `getppid()` again. If the parent exited, the helper now has a different parent and the read fails. Code: `swift/macos/McpSigner.swift`, `src/ai/mcp/signer.rs`.
- The app's side. Nura reads the socket peer's audit token with `getsockopt(SOL_LOCAL, LOCAL_PEERTOKEN)`. It trusts the signer the helper reports only when the peer's code is valid and carries Nura's own team ID. An unsigned build of Nura has no team, so it trusts no helper, and every client shows as "Unverified app ({path})".
- Not confirmed here, for the owner. (1) Whether `task_name_for_pid` works from a hardened-runtime, notarized `nura-mcp` when Claude Desktop launches it. If it fails, the client shows as unverified, which fails safe. (2) Whether notarization accepts the second binary. `nura-mcp` is a `src/bin` target of the same package, and the Tauri bundler copies every bin target into `Contents/MacOS/` and signs it. I couldn't run a notarized build. `tauri.conf.json` needed no change, because the bundler signs every binary in `Contents/MacOS` with the app's identity.

#### What was built

- `nura-mcp` (`src/bin/nura-mcp.rs`, `src/ai/mcp/helper.rs`). It uses `rmcp` pinned at `=3.12.1` with `server`, `transport-io` and `transport-async-rw`, and tokio on macOS only. The tool list comes from the registry at build time. Each call goes over the socket. The helper never opens the vault and holds no secret. With the app not running, a call gets "Open Nura and unlock it to use these tools."
- The socket (`src/ai/mcp/socket.rs`) is `<app folder>/mcp/nura.sock`, mode 0600, in a 0700 folder owned by the user. It carries newline-delimited JSON-RPC: `nura/hello` with the parent's signer, then `tools/call`. Lines are capped at 1 MiB. Nura starts listening at launch (`lib.rs`). When the vault is locked or a switch is off, it answers with the fixed text.
- Policy (`src/ai/mcp/mod.rs`):
  - Only MCP "yes" and "counts only" tools are listed, with `readOnlyHint: true`. A call to any other tool gets `unknown_tool` and an `ai_egress` row.
  - "Counts only" results lose every `s_` handle.
  - `book_breakdown` takes no `in` and at most one filter (`too_many_filters`). `market_news` refuses `my_areas`. `ytd` snaps to the plan year.
  - Each client has one conversation a day, and with it a daily ledger and pinned snapshot.
  - A client gets 60 calls a minute (`too_many_calls`) and 200 aggregate calls a day (`daily_limit`). Aggregate means every offered tool outside `tools::PUBLIC`.
  - Each result passes `tripwire::scan`. A hit gets a `blocked` row with no body, and the client gets a fixed message.
  - Each reply gets an `ai_egress` row with the client's verified name as destination. JSON-RPC traffic isn't kept.
- Pairing keys on `TEAM:identifier`. The dialog uses the spec's words, with Allow and Deny, and the answer goes in `ai_mcp_client` (`records/ai_mcp.rs`). An unverified app is asked once per session and never stored.
- Settings (`src/lib/ai/OtherApps.svelte`, `src/lib/ai/mcp.ts`). The page has the switch (off by default, with a consent dialog), the paired apps with Remove, and the `claude_desktop_config.json` snippet with the helper's absolute path. The commands are `ai_mcp_status`, `ai_mcp_turn` and `ai_mcp_forget`. On iOS the switch stays off.
- `privacy.rs`. Socket words (`UnixListener`, `UnixStream`, `tokio::net`, `LOCAL_PEER` and others) may appear only in `src/ai/mcp/socket.rs`. Only `signer.rs` and its Swift file name the `ns_mcp_` bridge. The `NETWORK` table is unchanged, and no HTTP crate entered the tree.
- `records/ai_sent.rs`. `count_in` counts the day's aggregate calls. `unknown_since` now touches only OpenRouter rows, so MCP rows stay `sent`.
- Red-team 18 moved from "waits for ticket 21" to the relay's own tests.

#### Tests

`ai::mcp::tests`: the tool list and its schemas, red-team 18, `turning_65` counts with no `s_`, the two-filter breakdown and the `ytd` snap, the 201st aggregate call, the 61st call in a minute, pairing by signer (a new `clientInfo` matches, unverified apps never match and are asked each session, deny and forget), the locked and switched-off cases, a seeded leak blocked before the socket, Settings. `ai::mcp::tests::wire` runs the socket, with modes 0600 and 0700 checked, and an in-process MCP client on the synthetic vault: the 2025-11-25 `initialize` path, the 2026-07-28 `server/discover` plus `_meta` path with a renamed client, Nura closed, and the assistant off. `ai::mcp::signer` tests the parsing, and one test reads the test binary's own signature through Swift. `privacy` has two new checks. `scripts/ai-mcp.test.ts` covers the snippet and the copy. I also ran the built `nura-mcp` by hand on stdio with no app running: `initialize`, then `tools/list`, then a call that got the fixed text.

#### Deviations and readings

- MCP lists no `outputSchema`, because "counts only" results drop a field the in-app schema requires. Results go as one text block of the wire JSON.
- rmcp keeps its default list of protocol versions (2024-11-05 through 2026-07-28), so an older Claude Desktop still connects. The tests cover the two eras the spec names.
- "Periods snap" means `ytd` becomes the plan year. Every other MCP period form is already a month, quarter or plan year.
- Refusals (`unknown_tool`, the limits, bad input) also get an `ai_egress` row, because the client receives them. Refused aggregate calls count toward the 200.
- The per-minute window lives in memory, so it resets when Nura restarts. The daily cap counts `ai_egress` rows, so it survives a restart.
- The MCP conversation is an ordinary `ai_conversation` with no messages. It syncs like the others, and the chat history doesn't list it.

#### Left for the owner

- The manual check. Build and sign the app, turn on "Let other AI apps use Nura's tools", paste the snippet into Claude Desktop's `claude_desktop_config.json`, restart Claude Desktop, check that it lists the tools, and run `plans_in_area`. Record here what the pairing dialog showed as the name. No real MCP client was run here, and no request left the Mac.
- The notarization and `task_name_for_pid` questions from the spike.

### 2026-12-07 (agent, review)

The build step left the work uncommitted, so the review committed it as it stood ("Ticket 21: MCP stdio relay for other AI apps on the Mac") and reviewed that commit with OCR.

Fixed:

- A team ID alone didn't prove a signer. `kSecCodeInfoTeamIdentifier` comes from the code directory, and an ad hoc signature can write any team there, so a parent could claim Claude Desktop's signer and match its pairing. `McpSigner.swift` now counts a team only when `SecCodeCheckValidity` passes `anchor apple generic and (certificate leaf[subject.OU] = "TEAM" or certificate leaf[field.1.2.840.113635.100.6.1.9] exists)`. The second half admits Mac App Store apps, which Apple signs itself. The same check covers Nura's test of its own helper on the socket. I checked the requirement by hand with `codesign --verify -R`: the installed Claude.app passes with its own team and fails with another, and Xcode from the App Store passes. There's no automated test, because a test can't build an ad hoc binary that claims a team.
- Calls to tools MCP doesn't offer skipped the per-minute limit, and every refusal wrote an `ai_egress` row, so a client could fill the log as fast as it could call. Now every call counts toward the minute, and only the first refusal of a minute gets a row. The client still gets the same `too_many_calls` answer each time.
- Each unverified session had its own ledger, daily cap and minute, so reconnecting reset them. Every unverified app now shares one ledger (`ai_mcp::conversation_id("unverified", day)`) and one set of limits. Each session still asks for approval, and an unverified session is still never stored.
