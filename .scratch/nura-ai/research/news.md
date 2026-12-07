# Medicare market news and data sources for Nura: research report (as of 2026-12-05)

I checked every source marked **[verified]** live on 2026-12-05, using curl or WebFetch against the primary page or endpoint. **[unverified]** means the claim comes only from third-party pages or from my own knowledge. No product code is involved, so there are no file:line references.

---

## 1. CMS and federal sources (all free, US government works)

US government works have no copyright, so the main legal limit on reuse is CMS's notice that these are public-use files (no PHI). The real constraint for the spec is how politely we fetch.

| Source | URL | Access | Cadence | Notes |
|---|---|---|---|---|
| **CMS Newsroom RSS** | https://www.cms.gov/newsroom/rss-feeds | RSS 2.0 | Ad hoc, several a week | [verified] Returns `<rss>` with 10 items mixing press releases and fact sheets. Two defects: `<link>` holds URL-encoded anchor HTML (`https://www.cms.gov/%3Ca%20href...`), so the real path has to be taken from the `href` inside `<title>`. `<pubDate>` is not RFC-822 (`Mon, 11/23/2026 - 16:33`). The parser has to tolerate both. The old feed index pages (https://www.cms.gov/cmsfeeds/, https://www.cms.gov/outreach-and-education/outreach/cmsfeeds) now return 404 [verified]. |
| **CMS Newsroom HTML** | https://www.cms.gov/newsroom | HTML | Same | Fallback if the feed breaks. |
| **MLN Connects (GovDelivery)** | https://public.govdelivery.com/topics/USCMS_7819/feed.rss | RSS | Weekly (Thursdays) | [verified] 25 items, latest 2026-12-03. Provider-focused, so of low relevance to MA agents. Other CMS GovDelivery topic IDs exist, but I didn't map them [unverified]. |
| **MA/Part D Landscape files** | Landing: https://www.cms.gov/medicare/coverage/prescription-drug-coverage. CY2027: https://www.cms.gov/files/zip/cy2027-landscape-202611.zip. CY2026: https://www.cms.gov/files/zip/cy2026-landscape-202609.zip. History: https://www.cms.gov/files/zip/cy2006-cy2025-landscape-files.zip | Bulk ZIP (CSV/XLSX) | Annual release late Sep/early Oct, with re-issues (the CY2027 file is stamped 202611) | [verified] The CY2027 ZIP is 12.58 MB, Last-Modified 2026-11-03. Covers plan, premium, deductible, MOOP and star rating by state/county. File names carry a YYYYMM suffix that changes on re-issue, so discover the link by scraping the landing page rather than hard-coding it. |
| **State-by-state landscape fact sheets** | https://www.cms.gov/files/document/2027-medicare-advantage-part-d-landscape-state-state-fact-sheets.pdf | PDF | Annual | Taken from search results, not fetched [unverified]. |
| **Star Ratings data** | Landing: https://www.cms.gov/medicare/health-drug-plans/part-c-d-performance-data. 2027: https://www.cms.gov/files/zip/2027-star-ratings-data-tables-oct-8-2026.zip. Plus technical notes, measures and fact sheet PDFs | Bulk ZIP | Annual (early Oct; 2027 ratings published 2026-10-08), with occasional corrections | [verified] link present. Contract-level, not county-level: join on contract ID with the SCC enrollment or landscape files. Display measures ZIPs follow the pattern `/files/zip/YYYY-display-measures.zip` (2027 not seen yet). |
| **Monthly MA Enrollment by State/County/Contract (SCC)** | Index: https://www.cms.gov/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/monthly-ma-enrollment-state/county/contract. Release pages: `.../ma-enrollment-scc-YYYY-MM`. ZIP pattern: `https://www.cms.gov/files/zip/scc-enrollment-ma-YYYY-MM-zip.zip`, plus an `-alt-` variant | Bulk ZIP | Monthly, "by the 15th" | [verified] Latest listed is 2026-11. Counts of 10 or fewer are suppressed (blank cells), which supports aggregate-only use. |
| **MA State/County Penetration** | https://www.cms.gov/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/ma-state/county-penetration (release pages `.../ma-state-county-penetration-YYYY-MM`) | Bulk ZIP | Monthly | [verified] Latest 2026-11. Eligible beneficiaries, enrolled, and penetration % per county. |
| **Other files in the same hub** | https://cms.gov/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data | Bulk | Monthly or annual | [verified] Includes: PDP SCC, MA/PDP by state/county/plan type, MA/PDP contract service area by county, SNP data, plan directories, plan crosswalks (annual, useful for detecting carrier exits and consolidations), LIS by county, and benefits data. Hub page last modified 2026-11-24. |
| **data.cms.gov catalog** | https://data.cms.gov/data.json | DCAT JSON plus a per-dataset data API | Varies | [verified] Relevant: Medicare Monthly Enrollment (national/state/county, monthly), Medicare Geographic Variation by state/county (annual), MA Geographic Variation (annual), and the Part D formulary/pharmacy network files (monthly and quarterly). Datasets expose JSON APIs (`/data-api/v1/dataset/{id}/data`) [endpoint pattern unverified]. |
| **Federal Register API** | https://www.federalregister.gov/api/v1/documents.json?conditions[agencies][]=centers-for-medicare-medicaid-services&order=newest | REST JSON plus RSS (`documents.rss`), no key | Daily (business days), plus public inspection at `/api/v1/public-inspection-documents/current.json` | [verified] JSON returned 6,174 CMS documents; `.rss` returned `application/rss+xml`. Filter with `conditions[type][]=RULE\|PRORULE`, `conditions[term]=Medicare Advantage`, and `fields[]=`. The HTML docs page redirects bots to `unblock.federalregister.gov` (302), but the API itself is open. |
| **Medicare Plan Finder API** | None public | n/a | n/a | No public plan-level MPF API. https://developer.cms.gov/finder-api is the Healthcare.gov private-market Finder (key, 60-day expiry, 1,000 req/min) and does not cover Medicare [verified]. MPF areas of HPMS have an API for plan sponsors only (memo: https://www.hhs.gov/guidance/sites/default/files/hhs-guidance-documents/CMS/hpms_api_outreach_memo_final_02102020.pdf) [unverified that this still holds]. `plan-finder.data.medicare.gov` does not resolve (DNS failure) [verified]. Scraping medicare.gov's internal API is not recommended (ToS and brittleness). Use the landscape, PBP benefits and formulary files instead. |
| **MA rate announcements and ratebooks** | https://www.cms.gov/medicare/payment/medicare-advantage-rates-statistics/ratebooks-supporting-data/2027 | Bulk | Annual (Advance Notice late Jan/Feb, Rate Announcement early Apr) | From search [unverified fetch]. |
| **MedPAC** | https://www.medpac.gov/feed/ | RSS | Irregular | [verified] 10 items, latest 2026-11-17. |
| **GAO reports** | https://www.gao.gov/rss/reports.xml | RSS | Daily | [verified] 25 items. Needs keyword filtering. |
| **CBO** | https://www.cbo.gov/publications/all/rss.xml | RSS | Daily | [verified] 30 items. |
| **HHS-OIG reports** | https://www.oig.hhs.gov/rss/reports.xml | RSS | Irregular | curl returned HTTP 000 (TLS or bot block) but 30 items came back in the body. Fetchability is uncertain [unverified]. |
| **HHS news** | https://www.hhs.gov/rss/news.xml | RSS | — | Returned 403 to a non-browser UA [verified block]. |

## 2. KFF

- Medicare topic feed: https://www.kff.org/topic/medicare/feed/ and https://www.kff.org/medicare/feed/. Both are RSS with 20 items [verified]. Recent items include "Medicare Advantage 2027 Spotlight" and "MA Plan Availability Varies Widely by County for 2027". `.../topic/medicare-advantage/feed/` returns 404 [verified].
- Site feed: https://www.kff.org/feed/ [verified].
- Data: State Health Facts (MA penetration by state) has per-indicator CSV downloads in the UI. No public API [unverified]. CMS penetration files are the better source for county data.
- Terms: content is licensed CC BY-NC-ND 4.0, with no commercial use outside the license. Reprints are allowed unaltered, if readers aren't charged. Some data is copyrighted by third parties. Sources: https://www.kff.org/about-us/terms-of-use/ and https://www.kff.org/about-us/permissions-citations-reprints/ (from search, not fetched). **Implication:** Nura is a commercial tool, so store and show headline, link and a short excerpt only, never full text, and don't use LLM rewrites of KFF content as product content. Showing summaries to the agent with a link is a gray area; get legal review [unverified judgment].

## 3. SHIP and state insurance departments

- SHIP national TA center: https://www.shiphelp.org/feed. RSS, 10 items, latest 2026-11-28 [verified]. Consumer-oriented (fraud alerts, immigration-status rules). Per-state SHIP locator: https://www.shiphelp.org (HTML).
- State DOI bulletins: there's no common feed or API. Probes of TX, FL and CA DOI RSS URLs returned 404 or HTML [verified]. The NAIC directory (https://content.naic.org/state-insurance-departments) returns 403 to bots [verified]. Recommendation: a hand-curated per-state table of bulletin page URLs, fetched as HTML and diffed for changes, starting with the user's licensed states only. Expect each state to differ, and expect breakage.

## 4. Carrier press releases (entries, exits, footprint)

- Direct carrier newsroom RSS is mostly missing or blocked. Humana returned HTTP 000; UHG returned HTML, not RSS; CVS, Elevance and Molina IR returned 404 or 403 [verified].
- Workable channels:
  - **PR Newswire health insurance feed**: https://www.prnewswire.com/rss/health-latest-news/health-insurance-list.rss, RSS, 20 items [verified]. Includes carrier and regional plan releases. Needs keyword filtering.
  - **SEC EDGAR 8-K Atom per CIK**, e.g. `https://www.sec.gov/cgi-bin/browse-edgar?action=getcompany&CIK=0000049071&type=8-K&output=atom` (Humana): returned 200 and 40 entries with a declared UA [verified]. SEC requires a descriptive User-Agent with a contact address and limits clients to 10 req/s (https://www.sec.gov/os/accessing-edgar-data) [policy unverified this session]. The contact should be a support address for the app, not the user's.
  - **Structural truth from CMS data**: compare the annual plan crosswalk with landscape/service-area files year over year to detect county-level entries and exits. This is more reliable than press releases, and works offline.

## 5. Trade press RSS

| Outlet | Feed | Status |
|---|---|---|
| Fierce Healthcare (payers) | https://www.fiercehealthcare.com/rss/payers/xml (site: https://www.fiercehealthcare.com/rss/xml) | [verified] 25 items, latest 2026-12-04 |
| Healthcare Dive | https://www.healthcaredive.com/feeds/news/ | [verified] works. Topic feeds (e.g. `/topic/health-insurance/feed/`) return 403 or 404 |
| Becker's Payer Issues | https://www.beckerspayer.com/feed/ | [verified] 10 items, latest 2026-12-04 |
| AJMC | https://www.ajmc.com/rss | [verified] general; needs filtering |
| Modern Healthcare | none found | `/rss` and `/section/rss` return 403. No official feed page; newsletters only (https://www.modernhealthcare.com/newsletters). Paywalled. |
| InsuranceNewsNet | none confirmed | `/feed` and `/rss` return 403. Pages reportedly link a health/benefits RSS, but I couldn't find the URL [unverified] |
| Google News RSS query | `https://news.google.com/rss/search?q=medicare+advantage` | [verified] returns XML. Google News ToS restricts automated and commercial use [unverified]; not recommended for production |

Terms: I didn't read the ToS for these outlets. The standard practice is to store and show headline, link, date and the publisher's own feed description, link out, never fetch or store full article bodies, and keep a polite poll interval (≥ 30–60 min) with ETag/If-Modified-Since. Paywalled outlets (Modern Healthcare, parts of Fierce and Becker's) should stay link-only.

## 6. Web search options for the open-question path

| Option | Status (late 2026) | Price | Domain allowlist | Retention / privacy |
|---|---|---|---|---|
| **OpenRouter `openrouter:web_search` server tool** (https://openrouter.ai/docs/guides/features/server-tools/web-search) | [verified] live (beta). Replaces the **deprecated** `web` plugin and `:online` suffix | Exa $0.007/req (auto/fast), $0.012 deep, $0.015 deep-reasoning; Parallel $0.001–0.005; Firecrawl $0.005 + $0.0125/result; Perplexity $0.005; native is passed through. Overage $0.001 per result over 10. Plus tokens | `allowed_domains` / `excluded_domains`. Exa allows both together. Parallel, Firecrawl and Perplexity: one or the other. Native OpenAI ignores `excluded_domains`. Native Google can't filter (`auto` falls back to Exa; `native` returns 400) | **ZDR covers inference only, not search or fetch tools** (https://openrouter.ai/docs/guides/features/zdr) [verified]. Firecrawl is rejected under ZDR. |
| **OpenRouter `openrouter:web_fetch`** (https://openrouter.ai/blog/announcements/agentic-web-tools/) | [verified] announced 2026-05-07 | OpenRouter engine free; Exa/Parallel $0.001/fetch | `allowed_domains` / `blocked_domains` | Same caveat as above |
| **Exa API direct** (https://exa.ai/docs/reference/pricing) | [verified] | lite $4/1k, auto/fast $7/1k, deep $12/1k, contents $1/1k pages, answer $5/1k; $10/month free credits | `includeDomains` / `excludeDomains` and date filters (per OpenAPI spec https://exa.ai/docs/exa-spec.yaml) [names unverified] | ZDR on the Growth plan [verified]. A third party reports self-serve enterprise ZDR at $12k/yr [unverified] |
| **Tavily** (https://www.tavily.com/pricing) | [verified] live; acquired by Nebius (announced 2026-02-10) [unverified, from third parties] | Free 1,000 credits/month; PAYG $0.008/credit; $30/month for 4k. Basic search 1 credit, advanced 2 [unverified] | `include_domains` [unverified] | Not stated |
| **Brave Search API** (https://api-dashboard.search.brave.com/documentation/pricing) | [verified] | Search (web/news) $5/1k with $5/month credit; Answers $4/1k + $5/M tokens. Free tier removed Feb 2026 [unverified date] | Via `site:` operators or Goggles [unverified] | ZDR on Enterprise only [verified]. Independent index |
| **Perplexity Sonar via OpenRouter** | [verified via `/api/v1/models`] | sonar $1/$1 per M tokens + $0.005/search; sonar-pro $3/$15 + $0.005; sonar-pro-search $3/$15 + $0.018; reasoning-pro and deep-research also listed | `web_search_options` supported. Domain filter via Perplexity's `search_domain_filter` [unverified through OpenRouter] | The provider sees the query. Perplexity's retention terms not checked |
| **Google Custom Search JSON API** (https://developers.google.com/custom-search/v1/overview) | [verified] **closed to new customers; shut down 2027-01-01** | n/a for new customers | — | Don't use. The replacement (Vertex AI Search / "Agent Search") covers ≤ 50 domains and is a paid GCP product |
| **Bing Search API** (https://learn.microsoft.com/en-us/lifecycle/announcements/bing-search-api-retirement) | **Retired 2025-08-11** | — | — | Don't use. "Grounding with Bing" exists only inside Azure AI Agents |
| **NewsAPI.org** (https://newsapi.org/pricing) | Live. The free Developer plan is dev-only: 24h delay, 100 req/day, no production use | Paid plan ~$449/month [unverified] | `domains=` param | Poor fit: costly, and it adds little over curated RSS |
| **GDELT DOC 2.0** (https://api.gdeltproject.org/api/v2/doc/doc) | [verified] live, no key | Free | `domain:` / `sourcecountry:` operators | The live API reply says **max 1 request per 5 s**. Noisy; good only for trend counts ("MA news volume in state X") |

## 7. Privacy implications for search

1. **With OpenRouter's server-side `web_search`, the app cannot gate the query.** The model writes the query and OpenRouter runs it, so Rust never sees it first. If any customer field (even a public one like name or ZIP) is in that turn's context, the model can put it in a search query that goes to Exa, Parallel or Perplexity, outside OpenRouter's ZDR. **Recommendation:** don't attach `openrouter:web_search` or `web_fetch` to any request whose context holds customer-derived data. Use one of these instead:
   - (a) A separate "research" call whose prompt holds only geography, carrier and plan terms, with no book-of-business context.
   - (b) Better: expose search as a **client-side MCP tool** (`market_search(query, state?, county_fips?)`) that Rust runs against Exa or Brave directly, so Rust can validate the query before it leaves the device.
2. **Query validator for (b):** reject any query that matches a vault customer's name, phone, email, street address, MBI or DOB, using a local in-memory matcher. Also reject any digit run that looks like a phone, MBI or SSN. Allow state names, county names, FIPS codes, ZIP3 (not ZIP5, which could identify a person when combined with other context, an inference on my part), carrier and contract IDs (H/R/S numbers), and CMS terms. A county name plus "Medicare Advantage" is fine.
3. **Stricter than the stated rule:** the brief allows public fields such as name and address to go to the LLM, but **search queries should never carry person-level fields, public or not.** A person's name next to "Medicare" in a third-party search log reveals their insurance status [design recommendation].
4. Turn on OpenRouter account-wide ZDR (`provider.zdr: true` per request, plus the privacy settings toggle). Note that from 2026-10-27 OpenRouter screens all traffic, including ZDR traffic, for CSAM and may keep flagged items [verified on the ZDR page].
5. Curated feeds fetched by Rust send no user content at all, only GETs to fixed URLs. That's the strongest privacy position, so the curated feeds should be the default path.

## 8. Recommended fetch architecture

**Tier 1: curated allowlist, fetched by Rust on a schedule. No LLM is involved in fetching; this is the default path.**
- **RSS/Atom:** CMS Newsroom (with the parser workarounds in section 1), Federal Register API (CMS agency, `RULE`/`PRORULE`/`NOTICE`, term-filtered), KFF Medicare, MedPAC, Fierce payers, Healthcare Dive, Becker's Payer, PR Newswire health insurance, SHIPhelp, GAO and CBO (keyword-filtered), and EDGAR 8-K Atom for a fixed list of MA carrier CIKs.
- **Bulk CMS files:** fetched monthly (SCC enrollment, penetration, around the 15th) and annually (landscape in Oct and on re-issue; Star Ratings data tables in Oct; plan crosswalk; service area). Discover links by scraping the landing pages. Store everything in a local, non-vault SQLite cache. The data is public, so it doesn't need SQLCipher, but keep it apart from the vault.
- **Caching:** conditional GETs (ETag, If-Modified-Since), poll RSS every 1–6 h, and use a fixed generic User-Agent (except for EDGAR's required contact UA, which should be the app's support address).
- **Storage limits:** title, URL, date, source, the feed's own summary, and local tags (state and county mentions from a gazetteer match, carrier names, contract IDs). No article bodies.
- **MCP tools exposed to the model** (all read local cache data, no network at call time): `market_news(state, county_fips?, since?, topics?)`, `federal_register(since, type?)`, `cms_enrollment(state, county_fips, month?)`, `ma_penetration(...)`, `landscape(state, county, year)`, `star_ratings(contract_id, year)`, `carrier_footprint_changes(state, county, year)`.

**Tier 2: open questions, run as client-side search with an allowlist.**
- A Rust-run `market_search` tool calling Exa (`includeDomains` allowlist; lite or fast at $4–7 per 1k) or Brave ($5 per 1k), gated by the validator in section 7. Results come back as title, URL and snippet.
- Fallback with less control: the OpenRouter `openrouter:web_search` server tool with `engine: "exa"` (Exa allows both domain lists together) and `allowed_domains`, used only in the context-free research call (7.1a). Avoid `auto` and `native`, since native Google ignores filters and native OpenAI ignores the exclude list.
- **Domain allowlist:** cms.gov, medicare.gov, federalregister.gov, regulations.gov, hhs.gov, oig.hhs.gov, kff.org, medpac.gov, macpac.gov, gao.gov, cbo.gov, shiphelp.org, naic.org, fiercehealthcare.com, healthcaredive.com, beckerspayer.com, modernhealthcare.com (link-only, paywalled), insurancenewsnet.com, ajmc.com, prnewswire.com, businesswire.com, sec.gov, carrier domains (uhc.com, unitedhealthgroup.com, humana.com, aetna.com, cvshealth.com, elevancehealth.com, anthem.com, centene.com, wellcare.com, molinahealthcare.com, devoted.com, alignmenthealth.com, scanhealthplan.com, hcsc.com, cigna.com), plus each licensed state's DOI domain.
- **Excluded or not recommended:** Google CSE (shuts 2027-01-01), Bing (retired), NewsAPI (cost and terms), Google News RSS (terms), GDELT except for trend counts at ≤ 1 req/5 s.

**Things to settle in the spec:**
- Whether KFF and trade-press summaries shown in a commercial app fit CC BY-NC-ND and each outlet's terms: needs legal review.
- Exa parameter names from its OpenAPI spec.
- Perplexity's domain-filter pass-through on OpenRouter.
- Whether the Star Ratings 2027 display measures ZIP has been posted.