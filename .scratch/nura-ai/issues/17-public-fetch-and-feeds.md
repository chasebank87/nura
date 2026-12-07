# Public feeds and CMS market files through PublicFetch

Status: resolved
Blocked by: 06, 08
Phase: 3
Spec: `spec.md` §7.2, §7.3, §8.1, §8.2

## Goal

Nura fetches CMS news, Federal Register documents and CMS market files from a fixed allowlist, parses them on the device, and stores them in a public cache outside the vault. The requests carry no user content.

## Scope

- `swift/shared/PublicFetch.swift`: GET only to a fixed (host, path) allowlist, conditional requests (ETag, If-Modified-Since), ephemeral session, `User-Agent: Nura`, 20 MB cap for files and 2 MB for feeds, no redirects off the allowlist.
- The `PublicFetch.swift` row in the `privacy.rs` `NETWORK` table: `www.cms.gov`, `www.federalregister.gov`.
- A Rust scheduler after unlock: feeds at most every 6 hours, CMS files monthly or annually.
- Parsers in `src-tauri/src/ai/news/`:
  - CMS Newsroom RSS: URL from the `href` inside `<title>`; `<pubDate>` in the form `Mon, 11/23/2026 - 16:33`;
  - Federal Register API for CMS, by type (RULE, PRORULE, NOTICE) and the term "Medicare Advantage";
  - Monthly MA Enrollment by State/County/Contract, keeping CMS's blanks;
  - MA State/County Penetration;
  - the plan crosswalk, on `www.cms.gov`;
  - the Star Ratings data tables: measure-level data and low-performing flags.
- XML parsing disables external entities and DTDs.
- Public cache: a separate SQLite file in the app folder with `news_item`, `cms_market_*`, star ratings tables and the crosswalk. Title, URL, date, source, the feed's own summary and gazetteer tags (states, counties, carriers, contract IDs). No article bodies. Not in a vault backup.
- Wire the cache to:
  - `market_stats` (ticket 06);
  - `market_news` and `federal_register` (§7.3), with `src_` sources;
  - the measure-level part of `star_ratings`;
  - crosswalk-confirmed terminations in `renewal_exposure`;
  - digest detectors 10 and 11.
- `market_news` with `my_areas` matches `book_areas` locally.
- Failure state: after three failures in a row, Settings shows "CMS newsroom: couldn't check since {date}" (per feed) and the news tools return `stale`.
- "Market news" switch, off by default, with a consent dialog that lists the hosts, like `src/routes/settings/plan-data/+page.svelte:53-77`.
- Under Settings › Market news, the user adds states. Each added state's insurance department domain comes from a table Nura ships, and joins the `web_research` allowed domains (ticket 19).

## Acceptance criteria

- `privacy.rs` host tests pass with the new row. A fixture naming another host in `PublicFetch.swift` fails them.
- Parser tests on saved fixtures for each source above, including the RSS quirks and blank enrollment cells.
- An XML fixture with an external entity parses without resolving it.
- Fetch requests are identical for two different vaults.
- With "Market news" off, no `PublicFetch` call happens.
- Three failed fetches show the stale line with the date and `market_news` returns `stale`.
- `renewal_exposure` reports crosswalk-confirmed terminations apart from "not found in next year's CMS data".
- Detectors 10 and 11 fire on fixture data.
- The cache file is outside the vault and not in a backup.

## Test notes

- Public fixture files saved once and checked in. No live fetch in CI.

## Notes

- Files: `swift/shared/PublicFetch.swift`, `src-tauri/src/ai/news/*`, `src-tauri/src/ai/tools/news.rs`, `src-tauri/src/privacy.rs`.
- Sources and URLs: §8.1.
- Add a check that the cache tables are `Reference` (ticket 01 note).
- No trade-press feeds. Spec D5 keeps government and carrier sources only.

## Comments

### 2026-12-07: built

What was built:
- `src-tauri/swift/shared/PublicFetch.swift`: `ns_public_get` does a GET of one allowlisted (host, path) on www.cms.gov or www.federalregister.gov. It uses an ephemeral session with no cookies, cache or credential store, sends `User-Agent: Nura`, TLS 1.2 and up, `If-None-Match` and `If-Modified-Since` from the cache, caps zips at 20 MB and feeds and pages at 2 MB, and refuses any redirect off the allowlist. It repeats Rust's address rule.
- `src-tauri/src/privacy.rs`: the `PublicFetch.swift` row in `NETWORK`, a test that a fixture naming a third host (or leaving one out) fails, a check of the real file's GET, session, user agent, caps and validators, and a test that only `src/ai/news/fetch.rs` reaches the bridge. `market` joins the record items `src/ai/` may name, and `tools/news.rs` gets one listed `sanitize` call.
- `src-tauri/src/ai/news/`:
  - `fetch.rs` checks addresses: the newsroom feed, one fixed Federal Register query (CMS, RULE/PRORULE/NOTICE, "Medicare Advantage", newest first, no date in it), four CMS landing pages, month release pages under the enrollment-data hub, crosswalk pages and `/files/zip/*.zip`. It holds the `Fetch` trait and the Swift bridge.
  - `rss.rs` takes the address from the `href` inside `<title>` and reads `Mon, 11/23/2026 - 16:33` (RFC 822 as a fallback).
  - `xml.rs` (quick-xml) never reads the DTD and resolves only character references and the five XML entities. Any other entity is dropped.
  - `federal.rs` reads the API's JSON.
  - `files.rs` finds links, opens zips and parses the SCC enrollment, penetration, crosswalk, measure stars and low-performing CSVs by header name. Blank or `*` counts stay blank.
  - `gazetteer.rs` tags states, counties (only in a state the item names), carriers and contract ids.
  - `domains.rs` is the table of state insurance department domains.
  - `mod.rs` holds the scheduler, the status and the commands.
- The scheduler: `market_news_check` runs from the shell after unlock and after the user turns Market news on. The newsroom and the Federal Register run at most every 6 hours. The enrollment and penetration files run while this month's release (from the 15th, else last month's) isn't cached, at most daily. The crosswalk and Star Ratings tables run while next year's (from October) isn't cached, at most weekly, or daily after a failure. The switch is read before every request. Validators are saved only when a whole feed works.
- `src-tauri/src/records/market.rs`: the public cache, `market.db` in the app folder beside `vault/`. It has `feed`, `fetched`, `news_item`, `cms_market_enrollment`, `cms_market_penetration`, `star_measure`, `star_low_performing`, `star_year` and `plan_crosswalk`, and keeps 13 months of market files and about 13 months of news. `ai/egress.rs` lists every cache column as `Reference` and tests it.
- Tools: `src/ai/tools/news.rs` adds `market_news` (scope `my_areas | state | county_fips`, `since`, `topics`) and `federal_register` (`since`, `types`). `market_stats` now reads the penetration and enrollment files and returns eligibles, MA enrollment, penetration, the county count, blank counties and a county's contracts, with CMS blanks sent as `{"lt": 11}`. `star_ratings` adds measure stars and CMS's low-performing list for up to 5 contracts. `renewal_exposure` adds `terminated` (crosswalk-confirmed) and `crosswalk`, apart from `not_found`. A feed with three failures in a row makes its tools return `stale` with what the cache still holds. With Market news off, or no cache, the tools return `unavailable`.
- Digest: detector 10 fires when a book county's MA penetration moved 2 points or more between the newest month and the oldest one kept. Detector 11 fires on items from the past week tagged with the book's states, plus untagged Federal Register rules and proposed rules. `insights::ensure` and `get` take the app folder.
- Frontend: `src/lib/ai/MarketNews.svelte` on Settings › Nura assistant. It has the switch, a consent dialog that lists both hosts and what is asked for, the "{feed}: couldn't check since {date}" lines, and the states picker. Also `src/lib/ai/news.ts`, `news-text.ts`, and the check in `Shell.svelte`.

Tests:
- `ai::news::tests::{the_newsroom_feed_takes_the_address_from_the_title_and_reads_its_dates, an_external_entity_parses_without_being_resolved, the_federal_register_keeps_rules_proposed_rules_and_notices_on_its_own_site, enrollment_keeps_cms_blanks_blank, penetration_reads_each_county_and_keeps_blanks, the_crosswalk_tells_a_renewal_from_a_termination, star_tables_give_measures_and_the_low_performing_list, a_check_fills_the_cache_from_fixed_addresses_only, requests_are_identical_for_two_different_vaults, with_market_news_off_nothing_is_asked, feeds_wait_6_hours_and_send_their_validators_and_files_wait_for_the_next_release, three_failures_in_a_row_make_a_feed_stale_since_its_last_success, added_states_bring_their_insurance_department_domains, the_cache_file_is_outside_the_vault_and_not_in_a_backup}`, plus unit tests in `fetch`, `xml`, `rss`, `files`, `gazetteer` and `domains`.
- `ai::tools::news::tests::{market_news_matches_a_state_a_county_and_the_books_own_areas, the_news_tools_are_unavailable_with_market_news_off_or_no_cache, federal_register_filters_by_type_and_turns_stale_after_three_failed_checks, market_stats_keeps_cms_blanks_for_a_county_and_sums_a_state, star_ratings_add_measure_stars_and_cms_low_performing_list, renewal_exposure_counts_crosswalk_terminations_apart_from_not_found}`.
- `ai::insights::tests::detectors_10_and_11_fire_on_the_market_fixtures`, `ai::egress::tests::every_public_cache_table_is_reference_and_none_is_in_the_vault`, `records::market::tests::*`, `privacy::{public_fetch_names_only_its_two_hosts, only_the_news_fetch_module_reaches_public_fetch}`.
- `scripts/ai-news.test.ts`: the stale line and the consent dialog.
- Fixtures in `src-tauri/src/ai/news/fixtures/` are synthetic, in the shape of each source. No test makes a request.

Deviations and readings:
- The fixtures are invented in each source's documented shape, because the ticket bars live fetches. Before release the owner should run one real check and compare: the newsroom path `/newsroom/rss-feeds`, the release-page names (`ma-enrollment-scc-YYYY-MM`, `ma-state-county-penetration-YYYY-MM`), where the crosswalk zip is linked and whether it holds a CSV (an .xlsx-only crosswalk isn't read), and the star tables' file names and header rows. The penetration index uses the spec's §8.1 path. The state department domains in `domains.rs` also need a check.
- The tools ship in the registry at phase 3, but `agent::PHASE` stays 2, so chats don't offer them yet. Raising it belongs with the last phase 3 ticket.
- The canary sweep now runs one generated call per turn. With every tool offered, the star_ratings and market_summary examples together went over the 12,000-token per-call limit (§6.5), 12,240 tokens against about 11,840 before these two tools. The tool list is about 25 KB, so later tickets will run into the same limit.
- `market_news` reads both sources. `topics` uses the `web_research` topic names, matched on the item's own words until ticket 18's quarantine tags topics. An item's `source` (`src_`) is also its id. A `since` in the future finds nothing rather than being refused.
- "Couldn't check since {date}" uses the last success, or the first failure when the feed never worked.
- `market_stats` has no SNP enrollment, because neither file holds it. A state's totals leave out counties with a blank count and report how many there were.
- Detector 11 also counts untagged Federal Register rules and proposed rules, since a national rule applies in every state.
- Turning Market news off keeps the cache, and the tools and digest stop reading it. `ai.news` and `ai.news_states` are device-only.
- `data_freshness` doesn't report the caches' ages yet.

### 2026-12-07: review

The build session ended before it committed, so the review first committed its work as is ("Ticket 17: public feeds and CMS market files through PublicFetch") and then reviewed that commit with OCR (34 of 34 reviewable files reviewed).

Fixed:
- `news/files.rs`: a market zip's CSVs could unzip to 400 MB each, across 200 entries, and a file over the cap was cut short and read as whole. Now all of a zip's CSVs together may unzip to 400 MB, and a file that passes the cap refuses the whole zip. Test: `a_zip_whose_csvs_unzip_past_the_cap_is_refused_not_cut_short`.
- `insights_get` locked the vault on the async runtime thread to read the app folder. A new `app::write_in` gives the folder inside the blocking task.
- The stale line in Settings used the UTC day, so an evening failure in the US showed the next day. It now uses the user's own day. Test in `scripts/ai-news.test.ts`.

Left open (low):
- `market_stats` for a county lists contracts from the enrollment file of the penetration file's month. When that month's enrollment file isn't cached, the list is empty and nothing says why.
- `market_news` is `Mcp::Yes`, but spec §7.3 says MCP gets it without `my_areas`. Phase 5's MCP server has to refuse `my_areas`.
- The gazetteer tags "Washington, D.C." as the state of Washington.
