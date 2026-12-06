# Public feeds and CMS market files through PublicFetch

Status: needs-triage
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
