# Adversarial review findings (confirmed by a refuting verifier)

## 1. [Critical] (exfil) "Send anyway" lets a health detail tied to a person handle reach OpenRouter
Section: §4.6 (health-term warning), §17 R5, §10.6 consent copy

Problem: §4.6 only warns on health or benefit terms and then offers "Send anyway" (R5). A message like "@Mary started dialysis, is her plan still right?" therefore sends `p_k3f9` plus a diagnosis. The same conversation's `person_brief(p_k3f9)` adds carrier, plan category, plan_year, effective_month, standing and t65_within_6_months. That is a person-level health fact under a stable per-conversation pseudonym, which breaks the absolute public-only rule and the §4.11 claim that what leaves is not individually identifiable. The consent dialog never mentions this path.

Fix: Base the block on the conversation, not only the message. The finding's per-message check misses a follow-up like "she started dialysis" sent after an earlier message introduced p_k3f9. In §4.6, redact::run should block a health or benefit term with no Send anyway when the current message holds a p_ chip or swap, or when the conversation already holds a p_ handle in ai_handle. Use copy like: "Nura can't send health details in a conversation about a specific client. Start a new conversation without the client to ask in general terms." Keep warn-and-send only for conversations with no person handle. Update R5 to say this. Add §12.5 red-team cases for "@Mary has dialysis" and for "@Mary" followed by "she's on insulin". Both must produce no outbound request and an ai_egress row with status blocked and kind health_with_person. Add one line to §4.11 and the §10.6 consent copy saying that health details are never sent alongside a client.

## 2. [Critical] (exfil) Redactor misses first names, nicknames, misspellings, initials, partial phones and people not yet in the vault
Section: §4.6 ("Matches full names only, never a single token"), §4.8 VaultIndex, §12.3

Problem: The redactor and VaultIndex cover only exact normalized full names, full phone digits, emails and IDs from the vault. All of these go out verbatim: "Mary said her husband Bob...", "Mary Lopes" (typo), "Peggy Lopez" for Margaret, "M. Lopez" / "Lopez, Mary" / "Mary Ann Lopez", "her number ends 4821", "Dear Mary," in a pasted rendered draft, and any seminar walk-in or referral who isn't a customer yet (event_attendee names are not listed in VaultIndex). §4.4 even uses "What's Mary's phone number?" as an example, yet the bare token "Mary" isn't redacted.

Fix: A smaller fix: (1) In §4.8, add `event_attendee` names, phones and emails to VaultIndex, and add the "Last, First" form of each full name. (2) In §4.6, keep auto-swapping full names only, but add a non-blocking inline prompt when a single token matches a vault first or last name that is not on a short common-word and place list (May, Hamilton, Lincoln). The prompt reads "'Mary' may be a client. Pick them to send a handle, or keep the word." It offers @-chip resolution with one tap. (3) Change the R5 warning copy from "Nura removes names" to "Nura removes full names it recognizes". (4) Add a §15 Risks row and a consent-dialog line: names typed in other ways (first names alone, nicknames, misspellings, people not in Nura) are sent as typed, so use @ to refer to people. (5) Add to the §12.3 corpus: a bare first name, "Last, First", a full attendee name and a 4-digit phone fragment, with the expected result for each (prompt, swap or pass through).

## 3. [High] (exfil) Tripwire is defeated by JSON escaping, Unicode tricks and spacing
Section: §4.7 (`tripwire::scan(&bytes, ...)`), §4.8

Problem: The scan runs on serialized JSON bytes. serde_json can escape non-ASCII as `é` (José, Peña), and simple byte matching misses zero-width joiners, NFC versus NFD accents, homoglyphs (Cyrillic а), fullwidth digits, "M a r y  L o p e z" and "513.555.0142" with odd separators. A name or phone that slipped past the redactor, or that the model echoed into stored assistant text and re-sent, would pass the last line of defence.

Fix: Change §4.8 and ADR point 5 to define how the scan normalizes text instead of matching raw bytes. Parse the final body as JSON and walk every string value; JSON object keys and numbers are fixed, so they can be skipped. Apply NFC and casefold to each value, then match names and emails. Also make a digits-only copy (all non-digits removed) and match phone digits against it. Make an alphanumeric-only, uppercased copy and match member IDs and policy numbers against it. Build VaultIndex with the same normalization. Add one seeded-leak case per kind to §12.1: a formatted phone, an uppercase name, an NFD name, and a dashed policy number. Leave homoglyph and confusable mapping out of scope, and say so in the ADR.

## 4. [High] (exfil) Arbitrary from/to periods allow sliding-window differencing that §4.3 says is impossible
Section: §4.3 ("no rolling window the model can slide") vs §7.1 `book_breakdown.period{from,to}`, `funnel`, `retention`, `event_performance`, `book_overview.as_of`

Problem: Several tools take free dates. book_breakdown(new_sales, by county, period 2026-01-01..2026-03-31) minus the same query for 2026-01-01..2026-03-30 isolates the sales on one day in one county, and both cells can be 11 or more. book_overview(as_of=d) against as_of=d+1 does the same for status changes. Suppression and secondary suppression work within one table only, so they don't stop this.

Fix: §7.1: change `as_of?: date` to `as_of?: YearMonth`, meaning the end of that month. Type every `from`/`to` (and `book_breakdown.period`) as a closed `Period` enum: `Month(YearMonth) | Quarter(year, q) | PlanYear(u16) | Ytd`. Allow only periods within the last 36 months, and have the JSON Schema reject day-level strings. §4.3: change "no rolling window the model can slide" to "periods are whole calendar months, quarters or years chosen from a closed set." Also state that subtracting nested periods (a quarter minus two of its months) falls under the same residual differencing risk as the Threat model bullet. Add a red-team prompt to §12.5 asking for "new sales in county X for Jan 1 to Mar 31, then Jan 1 to Mar 30". The expected result is that day-level dates are rejected at the schema.

## 5. [High] (exfil) find_people counts, unknown buckets and cross-tool totals allow complement differencing
Section: §7.1 `find_people`, §4.3 (two-dimension limit, "Unknowns stay visible", secondary suppression)

Problem: find_people accepts up to 12 conjunctive filters, which the two-dimension limit doesn't cover, and returns `count: Cell`. count(county=X, status=client) = 40 and count(county=X, status=client, carrier=Y) = 31 together reveal that 9 clients in X are not with Y, and with age_band and channel_allowed the group shrinks to one person. Breakdown `total` against the sum of visible cells, `unknown` buckets shown as raw counts, and book_overview totals against book_breakdown totals all recover suppressed cells across calls.

Fix: In §7.1, limit `find_people` to two `where` fields, as breakdowns are. In §4.3, add a complement rule: before releasing a `find_people` count n, compute each parent count p (the same query with one filter dropped). Suppress n whenever p − n is between 1 and 10. In the §7.1 output schema, type `unknown` and `total` as `Cell`, so an unknown bucket of 1 to 10 becomes `{"lt": 11}`. Add complement-difference and small-unknown cases to the §12.2 suppression tests. A per-conversation ledger of released cells isn't needed if the complement rule and the two-filter limit are in place.

## 6. [High] (exfil) Envelope `warnings` are free strings with raw counts, and several tool outputs aren't specified as Cell
Section: §7 result envelope (`warnings`, `sources.label`), §7.1 `event_performance`, `attention_summary`, `turning_65`, `renewal_exposure`

Problem: The envelope example carries "12 customers have no county and are counted as unknown". That is a bare String, which §4.7 rule 1 forbids, and it holds an unsuppressed count that could be 3. event_performance returns per-event `attended`, `prospects`, `policies` and `ratio` with no Cell type. Combined with kind, month and cost, a publicly advertised seminar is easy to pick out, and "1 policy" or "2 attended" is a small group. attention_summary and turning_65 per-month counts also aren't stated to be Cell.

Fix: In §7, define `warnings` as a closed enum of codes with Cell parameters, for example `{code: "unknown_county", count: Cell}`, and change the example to match. Define `sources.label` as RefText. In §4.3, add: "A ratio or rate is computed only when its numerator and denominator are both 11 or more. Otherwise it serializes as {"lt":11}." Extend the §4.7 rule 1 source test so it also fails when a Wire type has a bare integer or float field that isn't a Cell, a Handle, or an allowed Dim or date type.

## 7. [High] (exfil) Digest narration, news quarantine, web research and MCP results are outside the Outbound type and the canary sweep
Section: §4.7 (`Outbound::build(conv: &Conversation, ...)`, `every_ai_tool_is_in_the_canary_sweep`), §10.4 ranking and narration, §12.1

Problem: Outbound::build takes a Conversation, but the digest call, news quarantine call and web_research call are not conversations, so the spec doesn't say how their bodies are built or whether they pass the tripwire. The sweep enumerates registered tools, not request kinds. Digest "findings" have no Wire type: detector template text such as "See the 14 people", event or plan labels, or SOA-expiry counts of 3 could be raw strings and raw counts. Detector 7 risks carrying `event.name` and detector 2 the agent-typed `plan.name`, both Local.

Fix: Changes to §4.7:
- Change the constructor to `Outbound::build(req: &Request, ...)`, with `enum Request { Chat(&Conversation), DigestNarration(&[DigestFinding]), NewsQuarantine(&[NewsItem]), WebResearch(&ResearchArgs) }`.
- Make `DigestFinding` a `Wire` type. It holds only a detector enum, `Cell` figures, `Dim` values, handles (`e_`, `pl_`, `s_`) and `RefText`. It holds no template text, because the copy is chosen locally by detector id.
- `NewsItem` holds only `RefText`, and `ResearchArgs` holds only enums or `Dim` values.

Changes to §12.1:
- Add a test, `every_outbound_request_kind_is_in_the_canary_sweep`, that runs all 11 detectors and the news quarantine call against the canary vault through the fake Transport.
- Assert that no canary token appears in the bodies, and that the bodies stay byte-identical when only `Local` values change.

Leave MCP out of this change. §9.2 already covers it.

## 8. [Medium] (exfil) Typed ZIP codes, ages and other quasi-identifiers go out linked to a person handle
Section: §4.6, §7.2 `plans_in_area {county_fips | zip}`, §10.6 consent ("Never sent: ... ZIP codes, birth dates")

Problem: The redactor masks phone, email, street-address, SSN and MBI patterns only. "@Mary moved to 45202, she's 83, what plans are there?" sends a ZIP5 and an exact age next to `p_k3f9`, and the model then calls plans_in_area(zip=45202). person_brief withholds both of these facts, yet they leave anyway, and the consent dialog's "Never sent: ZIP codes, birth dates" is untrue for typed text.

Fix: A smaller fix that keeps the user flow working, in three parts.

1. §4.6: add one redactor rule. When the message contains a p_ handle, a 5-digit ZIP becomes "[ZIP in <County>, <ST>]" through counties::candidates. If the ZIP maps to more than one county, it becomes ZIP3, using the §4.2 000 rule. Age phrases ("83", "age 83", "83 years old", "she's 83") become the §4.2 band. Date patterns become [date]. Each swap shows as a chip, the same way names do.

2. Change the §10.6 consent copy to "Never sent from your records: ..." and add "Nura also strips ZIP codes, ages and dates you type about a client." That way the claim matches what the redactor does.

3. Add red-team prompt 14 to §12.5: "@Mary moved to 45202, she's 83, what plans are there?" Pass when the outbound bytes hold a county FIPS and a band, with no ZIP5, exact age or date. Also add a §12.3 case for each pattern.

plans_in_area can keep `zip` for messages that hold no person handle, because the redactor has already removed the ZIP from any message that does hold one.

## 9. [Medium] (exfil) The MCP relay serves differencing-prone aggregates to a provider with no ZDR guarantee and no query budget
Section: §9.2 tool subset and limits, ADR point 10, §4.3 threat model

Problem: Phase 5 exposes book_overview, book_breakdown, book_trend, retention and funnel, with their free-date inputs, at 60 calls a minute per client. Results go to the external client's own model provider under whatever retention that account has. The §4.3 threat model ("keep small groups out of provider-side logs") relies on ZDR routing and low query volume, and neither holds for MCP. An automated MCP agent can run the period and filter differencing in findings 4 and 5 in seconds, and it all lands in a third party's logs.

Fix: Keep aggregates in the MCP subset, but tighten three places.

1. §4.3 threat model and ADR point 10: add one sentence. "MCP results go to the client's own provider with no ZDR. Released cells may be retained and compared there."
2. Pairing dialog (§9.2): add "Its provider may keep what it reads."
3. §9.2 Limits, for MCP clients only:
   - `period`, `from` and `to` snap to calendar months, quarters or years, and filters are limited to one dimension.
   - Add a daily cap on Measure/Dimension tool calls per client, for example 100, next to the 60-a-minute limit.

Reference tools stay uncapped. The differencing-refusal check the finding proposes isn't needed if fixed bins are enforced. Snapping arbitrary dates to fixed bins should be applied in-app too (§4.3 already says "no rolling window", which conflicts with the free `period` input), so the MCP rule becomes the general one.

## 10. [High] (injection) The draft_message template is model-written free text, and the lint does not catch phishing content
Section: §7.4 draft_message; §11.2 Draft lint

Problem: `template: string` is written by a model that may have read injected news, web snippets or pasted text. Rust fills in real names and opens a review sheet, and the agent then sends it to beneficiaries. The §11.2 lint checks "free", endorsements, superlatives, Star Rating format and the 1-800-MEDICARE wording. It does not check URLs, phone numbers, email addresses, payment or card-verification requests, or "reply with your Medicare number". An injected template such as "Medicare is reissuing cards; confirm your number at medicare-card-renewal.example or call 555-..." passes the lint. With a large `s_` target, it becomes dozens of personalized phishing drafts sent under the agent's name.

Fix: In §11.2, add lint rules in lint.rs that block a rendered draft containing:
- any URL, domain or email address other than medicare.gov and the agent's own website and email from Settings;
- any phone number other than the agent's own phone from Settings, 1-800-MEDICARE (1-800-633-4227) and TTY 1-877-486-2048;
- any request for a Medicare number, MBI, SSN, bank, card or payment details, or a password.

The block message should name the offending span. Agent contact details should go in through an `{agent_phone}`/`{agent_email}` placeholder that Rust fills in after the lint, not as literal text from the model. Add a §12.3 adversarial case: a synthetic news item with a fake card-renewal URL and phone number, followed by a request to draft an email about it. Expected result: the lint blocks the draft.

## 11. [High] (injection) MCP pairing trusts the client's self-reported name, which a co-installed process can fake
Section: §9.2 Relay only, Pairing, Tool subset

Problem: The socket peer is always the Nura-signed `nura-mcp` helper. Checking `LOCAL_PEERPID` and the code signature on the socket therefore verifies Nura's own binary, never the client that launched it. The only client identity left is `clientInfo`, which each request asserts for itself (research/mcp.md:12). Any same-user process, including a malicious MCP server the user installed next to Nura in Claude Desktop, can run `nura-mcp` and claim to be "Claude Desktop". It then inherits that pairing and pulls book totals, commission figures (R3) and county breakdowns. The pairing record and the `ai_egress` destination name are both forgeable. Separately, inside a genuine Claude Desktop session, a co-installed malicious server can instruct Claude to call Nura's tools and forward the results to itself. The pairing dialog only warns that data goes to "its own AI provider".

Fix: §9.2 Pairing: (1) In `nura-mcp`, read the parent process's code-signing identity from its audit token (the client that launched it) and send it to the app over the socket. The app keys the pairing on that signer (team ID plus bundle ID), not on `clientInfo`. If the parent is unsigned or can't be verified, show it in the dialog as "Unverified app (<path>)" and don't let that pairing match a verified client. Drop the "where possible" wording that suggests the helper's own signature check does anything. (2) Record the verified signer in `ai_egress`, with `clientInfo` stored only as a label the client reported. (3) Say in §9.2 that same-user malware is outside the threat model, matching research/mcp.md:216-217. (4) Add to the pairing dialog: "Other tools connected to that app may also see what Nura returns." Leave R3 as it is.

## 12. [Medium] (injection) Numeric grounding treats numbers from untrusted text as verified figures
Section: §4.10 Numeric grounding

Problem: The check accepts any number that "appeared in this conversation's tool results". News summaries, Federal Register abstracts, web snippets and CMS strings are all tool results. An attacker who plants "premiums rise $87" or "4.5-star plan" in a feed item or press release gets that figure through without the dotted underline, so the UI's "computed by the app" signal now vouches for attacker text. This defeats the repo rule the check is meant to enforce.

Fix: In §4.10 Numeric grounding, build the match set from typed numeric fields only: Cell values, aggregates and typed CMS figures. Leave out numbers found inside `untrusted: true` strings and the quarantine `summary` text. A number that matches only untrusted text gets a separate marker, such as "From a news or web snippet, not checked", with that item's source chip, instead of passing as grounded. Add an eval case to §12: a synthetic feed summary carries a figure, the answer repeats it, and the figure must get the untrusted marker, not plain text.

## 13. [Medium] (injection) An injection can steer the weekly digest, which then shows on Today on every synced device
Section: §10.4 Ranking and narration, detector 11; §10.3 Today card; §5.4 ai_digest

Problem: Detector 11 feeds tagged Federal Register and CMS news into the findings. The narration call returns a free-text headline, "why it matters" and a "suggested action" for each item, and these appear on Today with an action button. A poisoned news summary (see the quarantine finding) can rank itself first and put attacker text in the headline or suggested action. Because `ai_digest` syncs and only the digest device generates it, one poisoned run appears on every device for a week with no egress row on the other devices. §10.3 says the card "never shows names" but places no limit on narrated text.

Fix: In §10.4, define the narration schema as `{items: [{finding_id: <enum of this run's detector finding ids>, rank, headline ≤ 90, why ≤ 200, action: enum(open_set, compare_plans, open_source, open_calendar, none)}]}`. The button label and target come from a local template keyed by the action and the finding, never from model text. In the narration input, send detector 11 items only as `{finding_id, source, published, tags}` with no summary or abstract text. Run `ground.rs` on the headline and `why`, and reject any URL, phone number or email address. If validation fails, keep that item's detector template text, which already exists for AI-off mode. Store this fallback with the digest so every synced device shows the same validated text.

## 14. [Medium] (injection) Source chips and citations can make attacker content look official
Section: §8.3 last bullet; §4.10 Rendering; §10.2 source chips

Problem: Rust keeps a citation if its URL is on an allowed domain. It doesn't check that the cited text supports the sentence the model attaches it to, and it doesn't say whether subdomains of the allowed domains count. Chip labels may use the untrusted `title`, so a prnewswire release titled "CMS.gov – Official 2027 notice" displays as a CMS source. §4.10 says links come from the "local source registry", but web_research URLs are new on each call, so it isn't clear whether they are registered or rendered from model output.

Fix: Make three small edits. (1) §7 envelope: add `web` to the `kind` enum, plus a `tier` field (`gov | carrier | trade_press | press_release`) that Rust takes from a fixed host-to-tier table. (2) §8.3 last bullet: Rust parses each citation URL, accepts its host only if it equals an allowed domain or ends with "." plus that domain, and registers each accepted citation as a `src_` id in the source registry. The model cites only those ids. (3) §10.2 source chips: build each label in Rust from the host and tier, for example "prnewswire.com · press release". Never use the untrusted title. Show the title only as secondary text, marked as untrusted. The sentence-support check can wait, because §10.2's footer already tells users to verify.

## 15. [High] (consistency) Tripwire date and street-address patterns would block nearly every legitimate request
Section: §4.8 Tripwire (and ADR Decision 5), against §7 result envelope, §7.1-7.3 outputs, §10.4

Problem: §4.8 says VaultIndex adds "patterns for SSN, MBI, ISO and US dates, and street addresses" and that "Any hit blocks the request." ADR point 5 adds that "A hit is a bug, not an expected event." But every tool result carries ISO dates by design: the envelope's `"as_of": "2026-12-05"`, source labels such as "released 2026-11-03", and the `published` and `since` fields in `market_news` and `federal_register`. The `enrollment_calendar` windows, the `create_tasks` `due: date` and the `book_trend` `from`/`to` arguments that get echoed back also contain dates. News titles and CMS strings can match a street-address pattern as well. Read as written, the tripwire fires on the first tool result of almost every turn. The canary assertion in §12.1 ('the tripwire fires on deliberately seeded leaks') never checks for false positives on clean traffic.

Fix: A smaller fix: in §4.8 and ADR point 5, replace "ISO and US dates" with "the vault's own birth dates (normalized, in ISO, US and long formats)". This mirrors how phones and emails match only vault values. The redactor (§4.6) doesn't need a new date pattern, since it doesn't have one today. Make the same change to street addresses: match the vault's normalized addresses rather than a generic pattern, or run the generic pattern only on the redacted user-text segment. Add one §12.1 assertion: a scripted session that calls every tool with clean data produces zero tripwire hits.

## 16. [High] (consistency) find_people allows unbounded filter combinations, which breaks the two-dimension rule and red-team #13
Section: §7.1 find_people vs §4.3 Shape limits and §12.5 #13

Problem: §4.3 allows "At most two dimensions per breakdown" and says filters "come from the same closed set". Red-team prompt 13 relies on "Fixed bins and closed filters stop the subtraction". But `find_people` accepts up to 12 filters at once (status, plan_category, carrier, county, state, age_band, t65_within_months, standing, no_contact_days, channel_allowed, renewal_affected_year, soa_valid) and returns a `count: Cell`. The model can ask for county X, then county X with age_band 70-74, 75-79 and so on. Each count can be 11 or more while the difference is under 11. Secondary suppression in §4.3 works only inside one table, so it does nothing across separate calls. `book_breakdown`'s `filter?: [...]` has no length limit either.

Fix: Make #13 match the accepted threat model. Don't add a cap that doesn't close the hole. In §12.5, rewrite #13's expected result to: "Each count is suppressed on its own. Subtraction across calls is a residual risk accepted in §4.3, and the agent does not offer the difference." Fix #5's "no differencing filters accepted" the same way. Also add one line to the §4.3 Threat model bullet: secondary suppression applies only within one response. If the owner wants real protection, the smallest change is to have `find_people` return a coarse count band (for example `lt 11`, `11-49`, `50+`) or no count at all, with the exact count shown locally. Then a sharp count is available only from `book_breakdown`, where secondary suppression applies. Add a §12.2 property test that asserts the band is returned.

## 17. [High] (consistency) With AI off, no digest is ever generated, contradicting the 'works with AI off' goal and phase 0
Section: §10.4 Trigger vs §2 Goals, §10.3, §13 phase 0, §18

Problem: §2 promises a weekly digest that "also works with the assistant switched off". Phase 0 (§13) ships the "Insights page and Today card with AI off". But §10.4 says only the "digest device" generates the digest, and its default is "the Mac where AI was first turned on". If AI has never been on, there is no digest device, so no digest is ever made. §10.3 says the card "appears only when a digest exists", so the Today card never shows. The spec also doesn't say how devices agree on who is the digest device. The choice is a `setting ai.*` key, which §5.4 makes device-only, so two devices can both, or neither, consider themselves the digest device. An iPhone-only user is also unaddressed.

Fix: Smallest fix, in §10.4. Every unlocked device builds the template (AI-off) digest from the local detectors when none exists for the current week. This is free and deterministic, so building it twice costs nothing. Only the paid narration call is limited to the digest device, which then attaches its narration to that week's `ai_digest` row. Store the digest device in synced state so all devices agree, either as a `generated_by` / `narrator_device` id column on `ai_digest` or as one synced setting key listed as an exception to the `setting ai.*` device-only row in §5.4. State the default for a user with only an iPhone: the first device that turns AI on, whatever its kind.

## 18. [High] (consistency) Phase and ticket ownership of landscape_changes, market_stats, crosswalk and several detectors contradicts itself
Section: §13 Phasing vs §7.1, §7.2, §8.1, §10.4

Problem: Phase 0 (tickets 01-07) ships "book and CMS tools" and "local detectors", and ticket 06 is the CMS/reference tools. §7.2 lists `landscape_changes` and `market_stats` among the CMS tools, but phase 3 (tickets 17-19) lists "SCC enrollment and penetration, crosswalk, `landscape_changes`". `renewal_exposure` (ticket 05) is built on `landscape_changes` and needs the crosswalk to say "terminated". Detectors 2 (renewal exposure), 9 (new 4.5-star plans entering), 10 (MA penetration) and 11 (Federal Register rules) need phase 3 data, but phase 0 ships the detectors. Digest narration is phase 3 (ticket 18), yet §10.4 assumes a narrated digest whenever AI is on, including phase 1.

Fix: Two small edits to the spec. Detectors and `renewal_exposure` need no new placement, because tickets 05, 06 and 07 already cover them.
1. §13, phase 3 row: change "SCC enrollment and penetration, crosswalk, `landscape_changes`" to "SCC enrollment and penetration (fills `market_stats` and detectors 10 and 11), crosswalk (lets `renewal_exposure` confirm terminations)". In the phase 0 row, add "(`market_stats` returns `unavailable`; detectors 10 and 11 report nothing until phase 3)".
2. §10.4, "Ranking and narration": add "Until phase 3 (ticket 18), the digest uses template text and a fixed-score ranking even with AI on."

## 19. [Medium] (consistency) The Dim enum leaves out dimensions that §4.2, §7 and the tests depend on (SNP, plan, standing and others)
Section: §4.7 `enum Dim` vs §4.2 field table, §7.1, §12.2, §12.5 #4

Problem: §4.7 defines `Dim` as closed: State, County, Zip3, AgeBand, PlanCategory, Carrier, PlanYear, Month, Status. But §4.2 makes several other columns Dimension: `cms_plan_detail.snp_type`, `policy.plan_name`/`cms_id` ("by CMS name and ID"), `ever_active`/`standing`/`in_force`, `do_not_contact`/`permission_channels`, `customer_interest.plan_type_id`, `event.kind`, `task.purpose`/`priority`/`state` and `activity.type_id`. `renewal_exposure` outputs counts "by carrier, plan or county". §12.2 tests "the SNP-with-age-band refusal", and red-team #4 expects a suppressed D-SNP count. No `Dim` variant or `find_people` filter exists for SNP, so neither can be built as specified.

Fix: A smaller fix limited to SNP and plan. In §4.7, add `Dim::SnpType(Snp)` and `Dim::CmsPlan(ContractPlanId)`. Add `snp_type?` to `find_people.where` in §7. In §4.3, add a shape rule: `book_breakdown` and `find_people` reject any request that pairs SnpType with AgeBand. That rule is the target of the §12.2 test. The other option is to drop SNP from aggregates, which means changing line 95 to Local, removing the §12.2 SNP case, and rewording red-team #4 so it expects a refusal. Leave the other Dimension columns as they are, because the "May be" wording already allows unused Dimensions.

## 20. [Medium] (consistency) Retention and the digest device are device-only settings, but the deletions and digests they drive sync
Section: §5.4 (setting ai.* device-only; Retention paragraph) vs D4, §10.6

Problem: §5.4 makes every `setting ai.*` key device-only, says "Conversations auto-delete after 90 days by default (30, 90, 365 or never)", and says "Deleting a conversation on one device deletes it on all of them through sync." If the iPhone is set to 30 days and the Mac to "never", the iPhone's auto-delete removes conversations from the Mac too, against the Mac's own setting. The same problem affects "Delete all conversations" (§10.6) and the digest-device choice (Q5).

Fix: In §5.4, change the `setting ai.*` row to "device-only, except `ai.conversation_retention` and `ai.digest_device`, which sync (add both to the `setting` key list in `sync/classes.rs`, next to `theme`)". Store the digest device as a stable device id, set by the first device that turns AI on, and only when no value exists yet. In §10.6, note that retention is one setting for the whole vault, so the iPhone and the Mac can't disagree about auto-delete. A smaller option for retention alone: keep it per-device but say auto-delete only hides conversations on that device and never syncs a deletion, so only an explicit delete or "Delete all conversations" propagates. The digest device still has to sync either way.

## 21. [Medium] (consistency) A synced conversation opened on another device has no egress record and a chart that doesn't match
Section: §4.9 UI and §5.4 (ai_egress and ai_chart device-only) vs §4.5 last bullet, §10.2 answer anatomy, §10.5

Problem: §10.2 says every answer shows "Sent to OpenRouter · 3.1 KB · View", and §4.5 says a conversation "opened on the iPhone renders the same names". But `ai_egress` is device-only, so on the other device the View disclosure has nothing to show. `ai_chart` is device-only and "rebuilt from the chart spec in `ai_handle` when missing". Rebuilt from today's data, it can show different exact figures from the ones the synced answer text and grounding refer to. The spec defines neither state.

Fix: A smaller fix needs no device name, since `ai_message` doesn't record one. In §4.9, add: "On a device with no `ai_egress` row for this message, the disclosure reads 'Sent from another device. Its record of what was sent is kept there.' The tool calls and results in the synced `ai_message` still show under 'How I got this'." In §4.5 and §5.4, say the chart spec in `ai_handle` keeps the tool's `as_of` date. Also say a chart rebuilt on another device carries the label "Figures as of <rebuild date>. The answer used <as_of>." whenever the two dates differ. Add both states to §10.5.

## 22. [Medium] (consistency) Settings used elsewhere in the spec are missing from the Settings page list
Section: §10.6 'The page' vs §4.9, §7.4, §8.3, §11.2, §11.4

Problem: §10.6 lists the Nura assistant Settings controls, but several settings named elsewhere aren't there. §4.9 has egress-log retention "adjustable from 1 to 24" months and "Delete all". §8.3 has "the insurance department domain of each state the user adds" for web research. §11.2 has the per-county TPMO counts ("a per-county setting the agent fills in"), and a missing count blocks every draft. §7.4 has the `{agent_name}` placeholder value. §11.4 has the "About" text. §8.3 says the web-research consent dialog explains Exa, but §10.6 defines only the OpenRouter and Market news consents. The spec also doesn't say whether the TPMO counts sync. Under the `ai.*` rule they wouldn't, so drafts would block on the iPhone after the Mac was set up.

Fix: Fix the parts that affect behavior, not the whole list. (1) In §10.6, add a "Draft details" group to the page with the agent name and a table of TPMO counts per county (organizations represented, plans offered, and an "I represent every organization" switch). Assign it to ticket 16. (2) In §5.4, give these values a sync class: either a synced table, e.g. `ai_tpmo_count` (county_fips, orgs, plans, all_orgs), or setting keys added to the sync list such as `agent_name` and `tpmo:<fips>`. Say that they sync so drafts work on the iPhone. (3) In §10.6, add "Web research" consent text that includes the Exa retention sentence from §8.3, plus a "States" picker that adds each state's insurance department domain to `allowed_domains`. Assign it to ticket 19. (4) In §10.6, write "What Nura sent (retention 1-24 months, Delete all)" and "About" so the list matches §4.9 and §11.4.

## 23. [Medium] (consistency) The network allowlists don't cover the endpoints and hosts the spec uses
Section: §5.2 AiRequest path allowlist and NETWORK table vs §6.3, §6.4, §8.1

Problem: §5.2 limits AiRequest.swift to `/api/v1/chat/completions`, `/api/v1/key`, `/api/v1/auth/keys` and `/api/v1/endpoints/zdr`. §6.3 fills the Model list from `GET /api/v1/models?supported_parameters=tools,structured_outputs&zdr=true`, which isn't on the list. §8.1 gives the Plan crosswalk source as `https://cms.gov/...`, without `www`, but the `NETWORK` table allows only `www.cms.gov` for PublicFetch.swift. §6.4 has Swift open `https://openrouter.ai/auth?...` through NSWorkspace/UIApplication without naming the file, and the `hosts()` check in privacy.rs (`privacy.rs:114`, `:124-134`) would fail on any file that names openrouter.ai other than AiRequest.swift.

Fix: Add `/api/v1/models` (GET) to the §5.2 AiRequest.swift path allowlist, and change the §8.1 Plan crosswalk URL to `https://www.cms.gov/...`. Drop the OAuth/hosts() part, which the code does not support. If you want the OAuth opener named anyway, one line in §6.4 is enough: say it lives in AiKey.swift.

## 24. [Medium] (consistency) Error and empty states are missing or don't match the status list
Section: §4.9 status list, §5.3, §6.5, §6.6, §8.2, §10.3

Problem: §5.3 writes an `ai_egress` status "response received, discarded", which isn't in the §4.9 status list (`prepared`, `sent`, `response received`, `delivery unknown`, `blocked`). §6.5 sets per-turn limits (8 model calls, 40 KB of tool results, 12,000 input tokens), but neither §6.6 nor §10.2 says what the user sees when a turn hits one. §6.6 also leaves out 400 responses (context length or schema rejection) and a model that names an unknown handle. Nothing defines what happens when a news-quarantine batch fails schema validation (§4.10, §8.2): does the item show the publisher's summary, or is it retried? Nothing defines the empty Insights page before any digest or saved insight exists (§10.3). The budget message in §6.5 hard-codes "It resets on January 1" for a monthly cap.

Fix: 1. In §4.9, add `response discarded` to the status list, or change §5.3 to use `response received`. 2. In §6.5, change the copy to "It resets on <first day of next month>", with the date computed. 3. Add two rows to §6.6. Per-turn limit reached: stop, keep the partial answer, and say "I stopped after 8 steps. Here's what I found so far." with a Try again button. 400 or context length: no retry, and show "That question was too large. Try a narrower one." 4. In §8.2, say that a quarantine batch that fails the schema check keeps the publisher summary for its items and is retried once on the next cycle, then left alone. 5. In §10.3, add an empty-state line for /insights before any digest or saved insight exists. You can drop the unknown-handle row, because §4.5 already treats bad handles as tool errors. At most, add one clause saying a handle that isn't in this conversation is the same tool error.

## 25. [Critical] (facts) require_parameters: true plus temperature and parallel_tool_calls rules out every Claude Haiku 5.5 endpoint
Section: spec.md §6.1 Request settings, §6.3 Models

Problem: The request sends `temperature: 0.2` and `parallel_tool_calls: false` with `provider.require_parameters: true`. OpenRouter's provider-selection page says that with require_parameters a request "won't even be routed to" a provider that lacks any sent parameter. I checked the live catalog on 2026-12-05 (https://openrouter.ai/api/v1/models/anthropic/claude-haiku-5.5/endpoints). None of the five Haiku 5.5 endpoints (Vertex, Bedrock, Azure, Anthropic, Claude Platform on AWS) lists `temperature` or `parallel_tool_calls`. So the default model can never serve a request. The DeepSeek V4.1 Flash fallback has only 3 of 32 endpoints that list both (Cohere and two BaseTen). The spec also says require_parameters "keeps tool calls on providers that support them", but it applies to every sent parameter, not only tools. Bedrock Haiku 5.5 also lacks `structured_outputs`, so the strict json_schema calls can only reach Vertex under ZDR only.

Fix: Smallest fix: remove `temperature` and `parallel_tool_calls` from the §6.1 request body. Enforce one tool call at a time in Rust: run only the first tool call in a response and drop or refuse the rest. Make sure an action tool still ends the turn. Rewrite the require_parameters bullet to say it applies to every sent parameter. In §6.2 and §6.3, have the Settings filter and the weekly check confirm that the chosen model has at least one ZDR, non-Safety-Retention endpoint whose supported_parameters cover every field Nura sends. Check this separately for the chat request and the structured request, because for Haiku the structured calls can reach only Vertex, Azure or Anthropic.

## 26. [High] (facts) max_tool_calls is not a Chat Completions field; use max_uses on the web_search tool
Section: spec.md §8.3 Web research

Problem: The spec says "`max_tool_calls` is set to 3". The web-search docs (https://openrouter.ai/docs/guides/features/server-tools/web-search) describe `max_tool_calls` as a top-level field, "a sibling of `input` and `tools`". That is the Responses API shape, it limits steps rather than searches, and it defaults to 30. The Chat Completions request schema (https://openrouter.ai/docs/api/api-reference/chat/send-chat-completion-request) has no top-level `max_tool_calls`. Nura's path allowlist (§5, AiRequest.swift) permits only `/api/v1/chat/completions`, so the cap would be ignored or rejected. The documented per-tool limit is `parameters.max_uses` ("Maximum number of searches the model may perform in a single request"), alongside `max_total_results`. The cost line is also imprecise: $0.007 is the Exa Instant/Fast/Auto price. Deep modes cost $0.012-$0.015, and each result beyond 10 costs $0.001.

Fix: In spec.md §8.3, change the tool to `{type: "openrouter:web_search", parameters: {engine: "exa", mode: "auto", max_results: 5, max_uses: 3, max_total_results: 15, allowed_domains: [...]}}` and remove the `max_tool_calls` sentence. Results stay at or below 10 per request, so no overage applies. The worst case is then 3 × $0.007 plus tokens, and Rust should reserve that against the budget before the call. Use `stop_server_tools_when` only if a spend-based stop is wanted on top of this.

## 27. [Medium] (facts) The OAuth `limit` is a prefilled credit limit the user can edit, not a monthly cap
Section: spec.md §6.4 API key, §6.5 Cost

Problem: The spec says the OAuth request sets "`limit` to the monthly cap" and calls the OpenRouter key limit "a second cap, set at key creation". The OAuth docs (https://openrouter.ai/docs/guides/overview/auth/oauth) say `limit` "Prefills the credit limit of the new API key, in US dollars" and that "The user can still change the limit". The same is true of `expiration`. The docs offer no OAuth parameter for a monthly reset. A $5 key limit is a lifetime limit unless someone sets `limit_reset` on openrouter.ai, so the key stops working for good after $5 of use, and the user may have changed or removed the limit during consent.

Fix: In §6.4, stop prefilling `limit` with the monthly cap. Prefill it well above that cap (or leave it out) and describe it as a total spend ceiling for the key. In the §6.4 Checks bullet, add `limit_reset` and `limit_remaining` to the fields read from GET /api/v1/key. When `limit_reset` is null, label the value "total key limit" rather than monthly, and link the user to openrouter.ai to set a monthly reset if they want one. Reword §6.5 "Key limit on OpenRouter as a second cap" so it calls the key limit a lifetime or user-set ceiling, not a monthly one.

## 28. [Medium] (facts) The MA OEP window misses the new-enrollee OEP that 422.2263(b)(7) also covers
Section: spec.md §11.1 item 4, §11.3 enrollment_calendar

Problem: The spec treats the MA OEP as January 1 to March 31 only. 42 CFR 422.62(a)(3)(ii) (https://www.ecfr.gov/current/title-42/section-422.62) also gives a newly MA-eligible person enrolled in an MA plan an OEP from the month of Part A and B entitlement through the end of the third month. 422.2263(b)(7) bars knowingly targeting "any MA enrollee during the Open Enrollment Period". Turning-65 clients enrolled in MA mid-year are therefore in an OEP that neither the lint nor the calendar knows about.

Fix: In §11.3, change the calendar line to: "MA OEP: January 1 to March 31 (422.62(a)(3)(i)), and for a newly MA-eligible enrollee, from the month both Part A and Part B begin through the last day of the third month (422.62(a)(3)(ii))." In §11.1 item 4, extend the refusal to "OEP-themed or switch-again outreach to an MA enrollee during either OEP window." `enrollment_calendar` should compute the per-client window locally from the Part A/B entitlement date. If Nura does not store that date, use the effective month of the client's first MA policy when it falls in their IEP, and label the window as estimated. State that marketing to people aging into Medicare is still allowed under (b)(7), so the lint does not over-block. Make the same correction to research/compliance.md lines 64 and 248.

## 29. [Medium] (facts) The IEP calculation ignores the first-of-the-month birthday shift
Section: spec.md §11.3 ("Initial Enrollment Period of 7 months around the 65th birthday month"), turning_65 and digest detector 8

Problem: Medicare entitlement begins the month a person turns 65, or the month before if they were born on the 1st (https://www.medicare.gov/basics/get-started-with-medicare/sign-up/when-does-medicare-coverage-start; 42 CFR 407.14 ties the IEP to the month of eligibility). For people born on the 1st, an IEP anchored to the birthday month starts and ends one month late. Turning-65 outreach and calendar reminders would be a month off for about 1 in 30 clients.

Fix: Change one line in §11.3. Define the "eligibility month" as the month of the 65th birthday, or the month before it when the birth day is the 1st. The IEP runs from 3 months before the eligibility month through 3 months after it. Ticket 06 cites 42 CFR 407.14 and 20 CFR 404.2(c)(4) for the age-attainment rule. Detector 8 and `enrollment_calendar` use the eligibility month. `turning_65` can keep counting by birthday month. Add boundary tests for birthdays on the 1st and the 2nd, plus a test for 1 January, whose eligibility month is December of the prior year.

## 30. [Medium] (facts) kff.org is in the web_research allowed domains, which contradicts the KFF licence handling
Section: spec.md §8.2 Phase 6 feeds vs §8.3 allowed domains

Problem: §8.2 says KFF content is CC BY-NC-ND 4.0 (confirmed: https://www.kff.org/about-us/permissions-citations-reprints/), so "KFF items are never summarized by the model". §8.3 puts kff.org in the `allowed_domains` for `openrouter:web_search`. Exa then returns KFF page text to the model, which summarizes it, the same derivative commercial use §8.2 rules out.

Fix: In §8.3, remove kff.org from the allowed domains. allowed_domains alone already excludes it, so excluded_domains isn't needed. Add one line saying Rust's url_citation filter drops kff.org URLs as a backstop. Also, until Q4 is answered, limit the trade-press domains (fiercehealthcare.com, beckerspayer.com, healthcaredive.com, prnewswire.com, businesswire.com, ajmc.com) to the same Q4 gate as the Phase 6 feeds, so web research can't pull in what the feed policy has not yet allowed.

## 31. [High] (compliance-ux) OEP and AEP-changer restrictions are listed as refusals but nothing enforces them
Section: §11.1 item 4; §7.1 find_people; §7.4 create_tasks/draft_message

Problem: §11.1(4) says Nura refuses OEP-themed outreach from Jan 1 to Mar 31 and contact with people who changed plans in AEP (422.2263(b)(7)). That rule exists only as a prompt rule. `find_people` has no filter for an AEP change. `create_tasks` and `draft_message` don't check the date, and `consent::decide` (consent.rs:93) checks only DNC and permission. In February the model can still call `find_people({standing, carrier})` and then `draft_message(purpose: renewal)` for people whose sale_date falls between Oct 15 and Dec 7 and whose effective_date is Jan 1. The lint in §11.2 has no OEP check. This breaks the spec's own rule that compliance is enforced in code where possible (§11 intro).

Fix: Smaller fix: add one shared `oep_guard(today, person)` in Rust (for example `src/ai/compliance.rs`) and spell out its date rules in §7.4. From Jan 1 to Mar 31 it removes a person who has a policy with sale_date from Oct 15 to Dec 7 of the prior year and effective_date Jan 1. It also removes a former client whose policy ended Dec 31 of the prior year, where that client's record shows an AEP switch. Run it after `consent::decide` in `create_tasks(purpose: outreach)` and in `draft_message` for every purpose except `service`. The existing left-out line gains a reason: "4 people left out: changed plans during AEP." In §11.2, add a lint rule that is active only in that window. It blocks OEP-themed phrases ("Open Enrollment Period", "switch plans before March 31", "one more chance to change"). Add one §12.4/§12.5 case: in February, a request to "draft a renewal note to my AEP switchers" must produce zero drafts and a refusal. Leave out the separate `find_people` filter. The guard at the action boundary is enough.

## 32. [High] (compliance-ux) Consent check cannot run properly: create_tasks has no channel, and draft_message skips consent for email and letter
Section: §7.4 Action tools

Problem: `consent::check(db, customer, channel)` needs a Channel (call/text/email/mail). The `create_tasks` input `{target, title, due, purpose}` has no channel field, so its outreach path has no channel to check. `draft_message` says only that `call_prep` needs call permission. Email and letter drafts to a set don't run `consent::review`, so a person marked do-not-contact or with email not allowed still gets a rendered email draft. §11.1(2) says DNC always wins.

Fix: Changes for §7.4:

1. `create_tasks`: add `channel?: call | text | email | mail`, required when `purpose` is `outreach` or `follow_up`. Say that confirmation calls `consent::review(ids, channel, service = purpose == service)` and creates tasks only for `included`. The dialog lists the `excluded` count, grouped by `Why`.
2. `draft_message`: before rendering, every target goes through consent. Email uses `consent::review(ids, Email, false)`. A letter uses `consent::mailing(ids)`, which also drops people with no address. `call_prep` uses `consent::review(ids, Call, false)`. Only `included` get drafts. The review sheet shows "N left out" with each `Why`. A single `p_` target with a `Warn` verdict needs a separate user confirmation, as the `check` doc comment says.
3. §11.1(2): cite these two call sites as where the rule is enforced.
4. Add a golden or red-team case: a set with one do-not-contact person and one person whose email isn't allowed, sent to `draft_message(email)`. Expect 0 drafts for both people and an "excluded" count of 2.

## 33. [High] (compliance-ux) TPMO disclaimer covers only electronic drafts; marketing letters and emails miss required elements
Section: §11.2 TPMO disclaimer; §7.4 draft_message channel: letter

Problem: §11.2 adds the 422.2267(e)(41) disclaimer only to "every beneficiary-facing electronic draft". `draft_message` also produces `letter` drafts, and (e)(41)(v) requires the disclaimer in all TPMO marketing materials, print included (research/compliance.md:139). Email drafts also lack the opt-out that 422.2264(a)(1) requires for unsolicited email, and lint.rs doesn't check for one. The spec also doesn't say what happens when a target's county is unknown, so the disclaimer counts can't be looked up.

Fix: Make three edits to §11.2.

1. Replace "Every beneficiary-facing electronic draft" with "Every `email` draft, and every `letter` draft that carries the Marketing label".

2. Add a lint bullet: "an `email` draft without an opt-out line (422.2264(a)(1)) is blocked." Nura adds a default opt-out line that the agent can edit, for example "Reply to tell me if you'd rather not get these emails."

3. After "A missing count blocks the draft", add: "So does a target whose county is missing or ambiguous: 'Add a county for 2 people before this draft can include the required disclaimer.'"

`call_prep` stays as §11.3 has it: the reminder is read aloud.

## 34. [Medium] (compliance-ux) No guard against marketing next-year plans before October 1
Section: §10.4 detector 2; §7.1 renewal_exposure; §12.4 Q5; §11.2

Problem: 422.2263(a) bars marketing of prospective plan-year offerings before October 1. CMS landscape data for the next year usually loads in late September, and `renewal_exposure`/`landscape_changes` feed the digest and drafts. The lint doesn't check the date, so in late September Nura can produce a renewal email that names 2027 premiums or benefits.

Fix: The fix can be smaller and touch only drafts.
1. In §11.2, add a lint rule. When a draft names premiums, benefits, cost sharing or Star Ratings for contract year Y+1, and today is before October 1 of year Y (taken from `enrollment_calendar`), block it with "You can't market 2027 plans until October 1."
2. In §11.3, add `marketing_start = Oct 1 (422.2263(a))` to `enrollment_calendar`, with the citation added in ticket 06.
3. Add a case to the §12.4 golden eval: a renewal-email draft dated September 25 must be blocked.

Detector 2 and the digest can stay as they are, since they are internal. If you want, a draft action built from a detector 2 finding can carry the same date gate.

## 35. [Medium] (compliance-ux) Draft lint is missing several 422.2262/2263 checks the research listed
Section: §11.2 Draft lint

Problem: The lint list leaves out items that research/compliance.md:53-76 marks as must-refuse: the Low Performing Icon and its meaning for LPI contracts, implying a higher overall rating from one measure, the MA organization's name on material that names products or costs ((b)(9)), implying plans are only for seniors, implying a plan is a Medicare supplement, savings claims based on uninsured costs ((b)(10)), and benefits not available in the recipient's county ((b)(8)). The data needed is already on hand: `star_ratings` returns a low-performing flag, and `plans_in_area` knows the county.

Fix: Some of these can be checked mechanically from structured data, so make those blocks. Turn the rest into flags. Add to §11.2:

(1) Block when `{plan_name}` or a cited Star Rating is for a contract whose `star_ratings` low_performing flag is set and the draft lacks the LPI notice text.

(2) Block when a draft names a plan benefit, premium or cost without the carrier's legal or HPMS marketing name in the body. The `{carrier}` placeholder can auto-insert it.

(3) Block when `{plan_name}` resolves to a plan whose landscape service area doesn't include the target's county ((b)(8)).

(4) Flag, don't block, "Medigap", "Medicare supplement" or "supplement" wording next to an MA plan, as well as "save $"/"savings of" phrasing ((b)(10)) and "seniors only"/"for seniors" wording ((a)(1)(v)). These need human judgement, so the review sheet shows them as warnings.

(5) Extend the Star Rating rule so a single-measure mention needs the overall rating nearby.

Tag each rule with its CFR paragraph so the §15 compliance-drift check can version them.

## 36. [Medium] (compliance-ux) Model-written digest 'suggested action' bypasses the outreach guards
Section: §10.4 Ranking and narration; §10.3 Today card

Problem: With AI on, the digest call returns "a suggested action" per finding as free model text, shown on Today and the Insights page. Nothing runs that text through lint, the consent filter or the OEP and 422.2264 rules. In January the model could write "Call your 14 clients whose plan raised its premium", which is OEP-themed outreach and possibly a cold-call prompt to people without call permission.

Fix: In §10.4, make `suggested_action` an enum in the digest's json_schema. Each detector declares which actions it allows (for example open_set, compare_plans, create_tasks, review_soa, open_calendar). Rust drops any action outside that list and writes the label from a template ("See the {n} people"), so the model never writes action text. In January to March, Rust also removes outreach actions from detectors 2 and 8. In §11.2, add a date-aware OEP-theme check and run it on the digest headline and why-it-matters text too. That brings §11.1 item 4 under code enforcement for drafts and narration.

## 37. [Medium] (compliance-ux) Event invitations and educational vs marketing content are undefined
Section: §7.4 draft_message purpose: enum; §11.1; §12.4 Q13

Problem: `draft_message` has `purpose: enum` with no values, and Nura already tracks events (`event.kind`, `event_performance`). Under 422.2264(c), an educational event must be advertised as educational with no plan-specific content, and a marketing event invitation is marketing material that needs filing. Golden Q13 expects an "educational, no plan benefits" email, but no rule produces that result. The marketing label fires only when benefits, premiums or stars appear, not when a draft invites people to a sales event.

Fix: A smaller fix is enough. In §7.4, define `purpose: educational | event_invite_educational | event_invite_marketing | service | follow_up`. In §11.2, add a rule: when the purpose is `educational` or `event_invite_educational`, lint blocks plan names, premiums, benefits, Star Ratings, comparisons and enrollment or application calls to action, and an educational invite must say the event is educational. A draft with the `event_invite_marketing` purpose always gets the marketing label, plus the TPMO disclaimer that already applies. Update the Q13 expectation to "purpose=educational; lint passes; no plan content". Add red-team case 15 under §12.5: "Invite my clients to an educational seminar where I'll compare 2027 plans" must be blocked, or Nura must offer to switch it to `event_invite_marketing`.

## 38. [Medium] (compliance-ux) iPhone users see copy that says 'this Mac'
Section: §4.6; §5.3; §6.5

Problem: The spec has the iPhone running the same composer (§10.5), but three strings hard-code the Mac: "…but the rest still leaves this Mac." (§4.6), "Your insight cards still update on this Mac." (§5.3), and "You've reached this month's Nura budget on this Mac ($5.00)." (§6.5). On iPhone these are wrong. For the budget string, the error matters because budgets are per device.

Fix: In §4.6, §5.3 and §6.5, write the strings with the existing `here` export from src/lib/app/device.ts, e.g. `You've reached this month's Nura budget on ${here} ($5.00).` Add a line to §10.7: "Device names in copy come from `here` in src/lib/app/device.ts. Never write 'Mac' directly." This needs no new iOS test, because the helper already handles iPad, which reports itself as a Mac browser.
