// Settings › Market news: the stale line and the consent dialog's hosts. Every value is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { staleText, type FeedView } from "../src/lib/ai/news-text";
import { day } from "../src/lib/app/format";

const feed = (over: Partial<FeedView>): FeedView => ({ feed: "cms_newsroom", label: "CMS newsroom", checked: null, succeeded: null, stale: false, since: null, ...over });

test("a stale feed says since when it couldn't check, and a working one says nothing", () => {
  const since = Date.UTC(2026, 10, 30, 12) / 1000;
  expect(staleText(feed({ stale: true, since }))).toBe(`CMS newsroom: couldn't check since ${day("2026-11-30")}`);
  expect(staleText(feed({ stale: false, since }))).toBeNull();
  expect(staleText(feed({ stale: true }))).toBe("CMS newsroom: couldn't check yet");
});

test("the stale date is the user's own day, not the UTC one", () => {
  // 11:30 p.m. on November 30 where the test runs, whatever its time zone.
  const late = new Date(2026, 10, 30, 23, 30).getTime() / 1000;
  expect(staleText(feed({ stale: true, since: late }))).toBe(`CMS newsroom: couldn't check since ${day("2026-11-30")}`);
  const early = new Date(2026, 11, 1, 0, 30).getTime() / 1000;
  expect(staleText(feed({ stale: true, since: early }))).toBe(`CMS newsroom: couldn't check since ${day("2026-12-01")}`);
});

test("the consent dialog lists both hosts and turns nothing on by itself", () => {
  const page = readFileSync(join(import.meta.dir, "..", "src/lib/ai/MarketNews.svelte"), "utf8");
  expect(page).toContain('title="Turn on Market news?"');
  expect(page).toContain("www.cms.gov");
  expect(page).toContain("www.federalregister.gov");
  expect(page).toContain("The requests hold no customer data");
  // The switch only opens the dialog; the dialog's confirm turns it on.
  expect(page).toMatch(/if \(on\) return void \(asking = true\);/);
  const settings = readFileSync(join(import.meta.dir, "..", "src/routes/settings/nura/+page.svelte"), "utf8");
  expect(settings).toContain("<MarketNews />");
  expect(settings).not.toContain('Label for="{uid}-news">Market news');
});
