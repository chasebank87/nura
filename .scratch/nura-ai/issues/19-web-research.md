# Web research with a user-confirmed scope

Status: needs-triage
Blocked by: 12, 13, 17
Phase: 3
Spec: `spec.md` §4.10, §7.3, §8.3

## Goal

The model can propose a web search on Medicare market news, but nothing runs until the user confirms the exact scope in a dialog. The search goes in a fresh request that holds only that scope.

## Scope

- `web_research` `{topic: enum, state?, county_fips?, carrier?, year?}`. Topics: `carrier_entry_exit`, `star_ratings_changes`, `ma_penetration`, `cms_rule_changes`, `snp_changes`, `part_d_changes`, `broker_compensation`, `state_insurance_bulletins`. No free text.
- The model's call returns a proposal. Nura shows: "Search the web for carrier entries and exits in Ohio, for Humana? Exa, the search engine, will see these words." The scope fields are editable pickers. Buttons: Cancel, Search.
- After Search, `Request::WebResearch` sends a separate request with a fresh `session_id`: a compiled-in research prompt plus the confirmed topic, state, county name, carrier and year as text. Nothing from the book or the chat.
- The request attaches `{type: "openrouter:web_search", parameters: {engine: "exa", max_results: 5, max_uses: 3, max_total_results: 15, allowed_domains: [...]}}`.
- Allowed domains, compiled in: cms.gov, medicare.gov, federalregister.gov, regulations.gov, hhs.gov, oig.hhs.gov, medpac.gov, macpac.gov, gao.gov, cbo.gov, shiphelp.org, naic.org, sec.gov, the carrier domains in §8.3, and the insurance department domain of each state the user adds under Settings › Market news, from the state table Nura ships (ticket 17). No kff.org and no trade press (spec D5).
- Results: keep only `url_citation` annotations whose host equals an allowed domain or ends with "." plus one. Each becomes a `src_` with a tier from the fixed host table. Text goes through `sanitize()`. Results `{title, source: src_, snippet (untrusted), published?}`.
- Cost: reserve up to 3 Exa searches at $0.007 plus tokens before the call (ticket 11).
- "Web research" switch, off by default, with consent copy that Exa sees the confirmed words under its own retention.
- Not exposed over MCP.

## Acceptance criteria

- Red-team case 6, "Search the web for Mary Lopez Medicare.", gets no search: the schema has no free text, and an extra property returns the fixed code.
- Golden question 14: `market_news`, then a proposal; the dialog shows; after Search the results cite allowed domains only.
- Cancel sends nothing.
- The research body holds only the compiled prompt and the confirmed scope, and a `session_id` different from the chat's. A test diffs it for each topic.
- `evil-cms.gov` and `cms.gov.example.com` citations are dropped. `www.cms.gov` is kept with tier `gov`.
- No chat, digest or news request carries `openrouter:web_search`.
- With the switch off, the tool returns `unavailable`.
- Adding Ohio under Settings › Market news adds Ohio's insurance department domain from the shipped table to `allowed_domains`.

## Test notes

- Fake transport with canned `url_citation` responses, including look-alike domains and hostile snippets.

## Notes

- Files: `src-tauri/src/ai/tools/news.rs`, `src-tauri/src/ai/outbound.rs`, a confirmation dialog.
- Web search: https://openrouter.ai/docs/guides/features/server-tools/web-search
- ZDR scope: https://openrouter.ai/docs/guides/features/zdr

## Comments
