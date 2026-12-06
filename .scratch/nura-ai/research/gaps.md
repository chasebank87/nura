# Completeness critique: gaps and contradictions in the Nura AI research reports, with answers

Snapshot date: 2026-12-05. File paths are relative to `/Users/chase/.t3/worktrees/nura/nura-ai-spec-a1e923a0580aa7ea`.

## 1. The privacy rule contradicts itself (P0; the spec must decide this first)

**The conflict:**
- The brief says public fields (name, phone, ZIP, address) may go to the LLM. It also says "never send real customer data anywhere."
- The compliance report quotes *ABC v. HHS* (N.D. Tex., ECF 71, p. 4). The court says a beneficiary's name, address and phone number collected to find a plan "qualifies as 'protected health information'" (https://storage.courtlistener.com/recap/gov.uscourts.txnd.389872/gov.uscourts.txnd.389872.71.0.pdf). In this CRM, being listed is itself enrollment context, so a name is not neutral "public" data.
- The data-model, mcp and openrouter reports still design for sending names, ZIPs and addresses per record.

**Resolution for the spec:** a person-level field never goes to OpenRouter.
- Tools return opaque per-session handles. Rust resolves them locally, for display only.
- The "public" class is limited to reference data (CMS tables, county and ZIP3 tables) and to aggregates.
- The user's "name, phone, ZIP, address" carve-out should be written down as **rejected**, with the reason. This is stricter than the brief, so flag it for the owner.
- `customer.address` is free text up to 500 characters (`src-tauri/src/records/customers.rs` limit per the data-model report). It can carry prompt injection, which is a second reason to keep it local.

## 2. OpenRouter BAA and HIPAA: the compliance report is wrong on one point

**What the report says:** OpenRouter "publishes no HIPAA BAA", and its ZDR docs never mention HIPAA. The only source was a third-party blog.

**What the docs show (verified 2026-12-05, from https://openrouter.ai/docs/llms-full.txt):** OpenRouter has **HIPAA-enabled workspaces**.
- https://openrouter.ai/docs/api_reference/videos: "Your workspace is HIPAA-enabled. The Videos API isn't available to HIPAA workspaces."
- https://openrouter.ai/docs/api_reference/responses/error-handling: `permission_denied` (403) covers "a HIPAA refusal".
- https://openrouter.ai/docs/guides/features/plugins/alignment: requests from a workspace "with HIPAA enabled, or its HIPAA status is unknown" get 403.
- https://openrouter.ai/docs/cookbook/coding-agents/bring-your-own-subscription: "Requests that require HIPAA … are billed to OpenRouter credits."

**What I could not find:** no public page describes the BAA terms or eligibility. `/docs/guides/privacy/hipaa.md` returns 404, and `llms.txt` has no HIPAA entry. A web search turned up nothing either. **UNVERIFIED:** whether a BAA is self-serve or sales-only, and which providers a HIPAA workspace routes to.

**Spec impact:**
- Correct the compliance report: a HIPAA path probably exists.
- It does not change the design. The user's rule says no customer data leaves the device, so the BAA stays out of scope.
- One option worth writing in: require a HIPAA-enabled workspace anyway, as defence in depth. It would make any accidental PHI leak a contracted disclosure rather than an impermissible one.

## 3. OpenRouter retention: a point the reports missed

- **Input sampling with no opt-out.** "Anonymous Input Categorization" samples some prompts even with logging off. The categorization is "done by model with a zero-data-retention policy" and stored without a link to the account. The docs give no opt-out (https://openrouter.ai/docs/guides/privacy/data-collection). So even with ZDR on, a prompt can reach a second model. The spec must assume every prompt may be read by OpenRouter-side systems. That is one more reason for aggregates and handles only.
- **One page, two URLs.** The compliance report's URL `/docs/guides/privacy/zero-data-retention` redirects to `/docs/guides/features/zdr` (verified). Cite the second.
- **CSAM screening.** The ZDR page calls the 2026-10-27 screening "planned", although that date has passed. The spec should treat it as in effect.

## 4. Safe Harbor details needed for aggregates (compliance report, incomplete)

From 45 CFR 164.514(b)(2)(i) (https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-164/subpart-E/section-164.514):
- **ZIP3:** allowed only when the 3-digit area holds more than 20,000 people. Otherwise it must be sent as `000`.
- **Dates:** only the year may be sent.
- **Ages:** ages over 89 must be grouped.

What the spec needs from this:
- **A ZIP3 blocklist in Nura.** HHS guidance lists 17 restricted ZIP3s (036, 059, 063, 102, 203, 556, 692, 790, 821, 823, 830, 831, 878, 879, 884, 890, 893), based on Census 2000. **UNVERIFIED this session.** The list is from memory; the guidance is at https://www.hhs.gov/hipaa/for-professionals/privacy/special-topics/de-identification/index.html.
- **Month-level T65 counts.** A "turning 65 by month" count derives from DOB at month precision. It is still an aggregate, but it needs the minimum cell size. The compliance report says <11, following CMS suppression (https://resdac.org/articles/cms-cell-size-suppression-policy). The reports-cms report proposed n<5. **Pick 11.**

## 5. Data-model facts resolved

| Open item | Answer | Ref |
|---|---|---|
| Does the frontend compute age and T65? (data-model: unverified) | Yes, client-side only. `nextBirthday` is at `:14`, `birthdays` at `:28`, and `turning65` (`age === 65`) at `:40`. `Birthdays.svelte` loads the full `customers.list` (name, birth_date) into the webview and shows names with a 182-day T65 window. Rust has no age logic. An AI aggregate needs a Rust port that returns counts only. | `src/lib/today/birthdays.ts:14,28,40`; `src/lib/today/Birthdays.svelte:5-8,15-16` |
| Gender, health, income, Medicaid columns | None in the schema (grep of `schema.sql` for gender, sex, medicaid and income: no hits). They can appear only in free text or by inference (D-SNP or C-SNP plan, LTC interest). | `src-tauri/src/records/schema.sql` |
| `cipher_memory_security` on the normal open (privacy-vault: unverified) | Yes. `configure()` sets `cipher_memory_security = ON`, plus `secure_delete`, `temp_store = MEMORY` and WAL. `connect()` sets only the key. | `src-tauri/src/vault/db.rs:282-295` (key at `:272-280`) |
| `consent::check` / `decide` lines | `decide(row, channel)` at `:93`; `check(db, customer, channel)` at `:116`. The compliance report's refs are correct. | `src-tauri/src/records/consent.rs:93,116` |

## 6. macOS entitlements: the two reports disagree

- privacy-vault says there is "no entitlements file (unverified)". The mcp report cites `Entitlements.release.plist`.
- **Answer:** both `src-tauri/Entitlements.dev.plist` and `src-tauri/Entitlements.release.plist` exist. `tauri.conf.json` doesn't reference them. They are applied at signing by `scripts/package-macos.sh:24` (release) and `scripts/mac-sync-dev.sh:32` (dev).
- The release plist holds only these keys: application-identifier, team-identifier, aps-environment and the iCloud container/services keys. It has **no `com.apple.security.app-sandbox`**, so it needs no `network.client` entitlement for OpenRouter.
- The spec should name `package-macos.sh` as the place where any future entitlement goes, not `tauri.conf.json`.

## 7. Other gaps the spec must close

1. **The existing spec forbids AI.** Spec and design text exclude an AI assistant:
   - `openspec/changes/build-local-desktop-app/specs/network-privacy/spec.md:19` ("no … AI … request")
   - `proposal.md:18,20`
   - `design.md:106` ("is not an AI")

   The new change needs MODIFIED deltas for these, not only new requirements. The `privacy.rs` tests (`src-tauri/src/privacy.rs:43-48`, `:123-134`, `:182-275`) must be changed explicitly.
2. **OAuth PKCE conflicts with the network lockdown.** A loopback callback means running a local HTTP listener. Navigation is locked to `tauri://localhost` (`src-tauri/src/lib.rs:217-224`). Two compatible options:
   - OpenRouter's no-`callback_url` mode, which shows the code on screen for the user to paste (https://openrouter.ai/docs/guides/overview/auth/oauth).
   - A pasted API key.

   No local listener in v1.
3. **Server-side web search bypasses the egress filter.** `openrouter:web_search` queries are written by the model and go to Exa, Parallel or Perplexity, outside ZDR (https://openrouter.ai/docs/guides/features/zdr). Rule: the tool is never attached to a request whose context has any book-of-business data, aggregates included, because the model could echo them into a query. Better still, run search from Rust behind a query validator (news report §7).
4. **MCP results are egress too.** Any external MCP surface (mcp report, option B) sends results to a third-party LLM. The same filter must apply. v1 should be in-process tools only (option A).
5. **Every new Tauri command must be classed.** It has to be run by the coverage test or listed in `NOT_RUN` (`src-tauri/src/sync/coverage.rs:1-5`). New tables (`ai_egress_log`, conversations) must go into `SYNCED` or `DEVICE_ONLY` (`src-tauri/src/sync/classes.rs:367-396`).
6. **`today_get` and `report_run` return record IDs and names.** These include `Figure.ids`, `amounts` and `base`, and the REVIEWS join on `c.name` (`src-tauri/src/records/today.rs:38-56`). A projection layer is required. There is no safe raw command to reuse.

Sources:
- [OpenRouter docs index (llms-full.txt)](https://openrouter.ai/docs/llms-full.txt)
- [OpenRouter data collection](https://openrouter.ai/docs/guides/privacy/data-collection)
- [OpenRouter ZDR](https://openrouter.ai/docs/guides/features/zdr)
- [OpenRouter Videos API](https://openrouter.ai/docs/api_reference/videos)
- [OpenRouter Alignment plugin](https://openrouter.ai/docs/guides/features/plugins/alignment)
- [OpenRouter Responses error handling](https://openrouter.ai/docs/api_reference/responses/error-handling)
- [OpenRouter bring-your-own-subscription](https://openrouter.ai/docs/cookbook/coding-agents/bring-your-own-subscription)
- [OpenAI BAA help (search result, no OpenRouter BAA page found)](https://help.openai.com/articles/8660679)
- [45 CFR 164.514](https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-164/subpart-E/section-164.514)
- [HHS de-identification guidance](https://www.hhs.gov/hipaa/for-professionals/privacy/special-topics/de-identification/index.html)
- [ResDAC cell-size suppression policy](https://resdac.org/articles/cms-cell-size-suppression-policy)
- [ABC v. HHS, ECF 71](https://storage.courtlistener.com/recap/gov.uscourts.txnd.389872/gov.uscourts.txnd.389872.71.0.pdf)

No code changed, so no OCR review ran. Downloaded docs are in `/private/tmp/claude-501/-Users-chase--t3-worktrees-nura-nura-ai-spec-a1e923a0580aa7ea/aef675b0-fb65-4d1d-8235-b025c7774754/scratchpad/crit/full.txt`.