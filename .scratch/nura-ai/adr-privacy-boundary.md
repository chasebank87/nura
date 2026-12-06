# ADR: the egress boundary for the Nura assistant

Status: proposed, 2026-12-05
Spec: `spec.md` in this folder
Owner decisions this ADR depends on: D1 (handles only) and D4 (conversations sync), recorded in `spec.md` under "Owner's decisions".

## Context

Nura has never sent customer data off the device. The only outbound HTTP is the opt-in CMS plan download, and `src-tauri/src/privacy.rs` holds tests that fail the build if any other file opens a connection, names another host, or pulls in an HTTP or TLS crate. The webview cannot reach the network (`tauri.conf.json:15`, `connect-src 'self' ipc:`). The existing network spec bans AI requests outright (`openspec/changes/build-local-desktop-app/specs/network-privacy/spec.md:19`).

The assistant needs a third-party LLM through OpenRouter. The owner's rule is that only publicly accessible information may go to it, and that nothing else leaves the device. Four findings from research shape how to apply that rule:

1. **A name in this CRM is not neutral.** In *Americans for Beneficiary Choice v. HHS* (N.D. Tex., Aug. 18, 2025, ECF 71 at 4), the court said a beneficiary's name, address and phone number collected to find an MA or Part D plan "qualifies as 'protected health information'". Every row in the vault carries that context: being listed in Nura means being a Medicare prospect or client of this agent. https://storage.courtlistener.com/recap/gov.uscourts.txnd.389872/gov.uscourts.txnd.389872.71.0.pdf
2. **OpenRouter is not a contracted recipient.** It documents HIPAA-enabled workspaces, but no public page gives BAA terms (https://openrouter.ai/docs/api_reference/videos mentions them in passing). Even with zero data retention, OpenRouter samples some prompts for "Anonymous Input Categorization" with no opt-out (https://openrouter.ai/docs/guides/privacy/data-collection) and screens all traffic for CSAM (https://openrouter.ai/docs/guides/features/zdr). Every request must be assumed readable on the far side.
3. **Free text carries the real risk.** The schema has no columns for health conditions, income, Medicaid or gender. That information lives in notes, `current_coverage`, task titles, activity notes, document names and scans, and the same fields are where prompt-injection text would sit. Plan identity carries it too: a D-SNP implies Medicaid, a C-SNP implies a chronic condition.
4. **Insights don't need identities.** "Where is my book concentrated", "who turns 65 next quarter", "which plans in my counties are leaving next year" can all be answered from counts. Names only matter on the user's own screen.

The owner chose "handles only" (D1): no name, phone, email, address or full ZIP goes to OpenRouter, and the app swaps real names back in locally.

## Decision

All outbound content is built in Rust from a closed set of wire types, and the build fails if a vault column has not been given an egress class. Prompts are not a control. Specifically:

1. **Per-column egress classes.** A new `src-tauri/src/ai/egress.rs` gives every column of every vault table one class: `Reference`, `Dimension`, `Measure`, `Coarse` or `Local`. A test walks the fully migrated schema, the same way `sync/classes.rs:367-396` does, and fails on any unclassed column. New columns default to `Local`; any other class is a reviewed change. The field table is in `spec.md` §4.2.
2. **Person-level data never leaves.** Names, phones, emails, addresses, ZIP5, birth dates, member IDs, policy numbers, SSN, MBI, `last4`, match tags, allowance, notes and every other free-text field are `Local`. The model sees opaque handles (`p_`, `s_`, `ch_`, `e_`, `pl_`, `f_`, `src_`) and writes references as tokens the app renders locally. The handle map lives in the vault. No tool returns a person handle; only the user can introduce one, by picking a person in the composer, asking from a customer's page, or accepting a redactor swap shown as a chip.
3. **Aggregates follow one release policy.** Model-visible book figures come from completed months, quarters and plan years, not live data. A count, sum, median or rate with 1 to 10 distinct people behind it serializes as `{"lt": 11}`. A complement rule suppresses a cell when dropping one filter would leave a difference of 1 to 10. Secondary suppression covers rows and columns, and a per-conversation ledger suppresses a new cell that would difference against one already released. Breakdowns use fixed bins, at most two dimensions and two filters. Age goes as bands with 90+ grouped. Geography goes as state, county, or ZIP3 where the ZIP3 area holds more than 20,000 people. Unknowns, totals and warnings are cells too.
4. **One gate, one transport.** Only `src-tauri/src/ai/outbound.rs` can build an `Outbound`, from one of four typed request kinds (chat, digest narration, news quarantine, web research). Chat requests are rebuilt each turn from canonical stored parts, never from raw completions, rejected arguments or display text. Only `src-tauri/src/ai/transport.rs` can call the Swift function `ns_ai_request`. The Swift file `swift/shared/AiRequest.swift` may name only `openrouter.ai` and a fixed path list. No Rust HTTP or TLS crate enters the build. `privacy.rs` changes from one allowed (file, host) pair to an explicit table. AI tools never call existing functions that mix private and public data (`compare::list` returns `catalog_id`; `reports::Figure` carries record ids); they use their own projections, checked by a differential test.
5. **A normalized tripwire runs last.** Before the FFI call, `tripwire::scan` parses the body, walks every string value, normalizes it (NFKC, case folding, zero-width and bidi characters removed, digits-only and alphanumeric-only copies), and matches it against an in-memory index of the vault's names, attendee names, phones, emails, member IDs, policy numbers, birth dates and addresses, plus SSN and MBI patterns. A hit blocks the request, nothing is sent, and the block is logged. A hit is a bug, not an expected event.
6. **The user's own text is egress.** A local redactor swaps recognized vault names, phones, emails and member or policy numbers for handles shown as chips, prompts on a lone first or last name, blocks SSN and MBI patterns, and masks unknown phone, email and address patterns. In a conversation that holds a person handle, it coarsens ZIPs, ages and dates, and blocks any health or benefit term with no override. Names typed in a form the redactor doesn't recognize are sent as typed; the composer and consent dialog say so.
7. **Everything sent is logged.** Each request's exact bytes, the routing options, the model and provider that served it, and the cost go into `ai_egress` before the response is used. The log is device-only and visible from each answer and from Settings.
8. **Public text is untrusted data.** CMS strings and news items pass through `sanitize()` and sit in fields marked `"untrusted": true`. News is summarized in a separate tool-free call that has no book data, and only its schema-checked JSON reaches the main agent. The digest narration call sees finding ids and released cells, and returns finding ids and action enums. Web search runs only after the user confirms its topic and place or carrier in a dialog, in a fresh request that holds nothing else. Figures in answers are tokens that point at typed tool results; a bare number is marked as unchecked.
9. **Writes need the user.** Action tools end the model's turn. Nura shows a native confirmation with real names rendered locally, bound to the frozen set and each person's current consent, and the write goes through `Batch` with the label "Nura" so it can be undone.
10. **External MCP clients get a subset.** When the stdio relay ships (phase 5), it serves only `Reference` tools, released aggregates, and count-only versions of the tools that select people, through the same wire types, with tighter limits (one filter, snapped periods, a daily cap). Pairing is keyed on the launching app's code signature, not its self-reported name. Each result is logged in `ai_egress` with the client's verified name, and the relay fails closed when the vault is locked.

## Consequences

- The owner's "name, phone, ZIP, address" carve-out is narrower in practice: those values are shown on screen but never sent. Every use case the owner described still works (spec §4.4).
- Small books get heavy suppression in county-level breakdowns. The user still sees exact numbers locally; the model sees `{"lt": 11}` and a chart handle.
- County-level aggregates are not HIPAA Safe Harbor, which allows nothing finer than state except qualifying ZIP3. They rely on small-cell suppression, as CMS's own enrollment files do. Counsel should confirm this (open question Q1). If counsel says no, the class for `customer.county_fips` changes from `Dimension` to `Local`, and state and ZIP3 remain.
- The release policy keeps small groups out of provider logs and stops differencing inside one conversation. It does not stop someone holding the agent's API key from comparing many conversations. The threat model is retention and logging on the provider side, not an active attacker with the key. Settings states the residual risk.
- The redactor can't recognize every way a person might be named. The block on health details in a client conversation limits the damage, and the composer tells the user to use @.
- Until counsel answers on county counts and `person_brief`, the release config sends state and ZIP3 only and turns `person_brief` off.
- The privacy tests in `privacy.rs` change on purpose, with each new (file, host) entry named in the spec. Reviewers can see any widening.
- Free-text features ("summarize my notes on this client") cannot use OpenRouter at all. A later on-device model could, in a separate spec.
- The `openspec` network-privacy and workspace specs need MODIFIED requirements: AI requests become allowed under this boundary, and "Nura" names both the mascot and the assistant.

## Alternatives considered

**Send public identifiers when they help (the owner's original wording).** Rejected by the owner in D1. The court reading above makes name, phone and address in this context PHI, OpenRouter has no signed BAA with the agent, and no insight needs them.

**Send identifiers only after a per-request confirmation.** Rejected. It moves the decision to the moment the user is least likely to weigh it, and handles already cover the "ask about one person" case.

**Keep book aggregates on the device too (GPT Sol's council proposal).** Under this design the model would see only public reference data and news, Rust would match public changes to the book locally, and no statistic about the agent's book would leave. It is the strictest option and needs no counsel review. Rejected as the default because the owner's main use is pattern-finding in the book, and a model that cannot see any book figure cannot explain or rank them. It survives as open question Q6, a "Keep book figures on this device" switch, which costs little because every insight card already works with AI off.

**Rust HTTP client (reqwest or ureq).** Rejected. It breaks `no_http_or_tls_crate_is_in_the_tree` and `a_macos_build_has_no_http_or_tls_client` and adds a second TLS stack. The Swift pattern in `CmsDownload.swift` already works on both platforms.

**OpenRouter's server-side web search on the main agent.** Rejected. The model writes the queries and OpenRouter sends them to Exa or another engine outside ZDR (https://openrouter.ai/docs/guides/features/zdr), so Rust never sees them. It is allowed only in the quarantined research call described in point 8.

**OpenRouter's Sensitive Info Guardrail as the filter.** Rejected as a control. It runs on OpenRouter's servers, after the data has left (https://openrouter.ai/docs/guides/features/guardrails/sensitive-info).

**OpenRouter presets for the system prompt and routing.** Rejected. Anyone with dashboard access could change routing or tools without a code change. The prompt, tools and routing are compiled in.

**A local HTTP MCP server.** Rejected. Browsers can reach it, it is open to DNS rebinding, and the MCP security guidance steers local servers to stdio (https://modelcontextprotocol.io/docs/2026-07-28/tutorials/security/local-server-security.md).
