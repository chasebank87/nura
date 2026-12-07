// Web research: the dialog's question, the pickers' start and what Search sends. Every value is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { CARRIERS, EXA_SEES, TOPICS, named, picked, question, scopeOf, years } from "../src/lib/ai/research";

test("the dialog asks the spec's question with the words Exa will see", () => {
  const p = picked({ topic: "carrier_entry_exit", state: "OH", carrier: "humana" });
  expect(`${question(p, "Ohio")} ${EXA_SEES}`).toBe("Search the web for carrier entries and exits in Ohio, for Humana? Exa, the search engine, will see these words.");
  expect(question(picked({ topic: "part_d_changes", year: 2027 }), "")).toBe("Search the web for Part D changes, in 2027?");
  expect(question(picked({ topic: "snp_changes", state: "OH", county_fips: "39049" }), "Franklin County, Ohio")).toBe("Search the web for Special Needs Plan changes in Franklin County, Ohio?");
});

test("Search sends only the fields the user kept, and anything unknown starts empty", () => {
  expect(scopeOf(picked({ topic: "ma_penetration" }))).toEqual({ topic: "ma_penetration" });
  expect(scopeOf(picked({ topic: "carrier_entry_exit", state: "OH", county_fips: "39049", carrier: "humana", year: 2027 }))).toEqual({ topic: "carrier_entry_exit", state: "OH", county_fips: "39049", carrier: "humana", year: 2027 });
  const odd = picked({ topic: "lawsuits", carrier: "Mary Lopez", query: "Mary Lopez Medicare" });
  expect(scopeOf(odd)).toEqual({ topic: TOPICS[0][0] });
  expect(Object.keys(odd)).toEqual(["topic", "state", "county", "carrier", "year"]);
});

test("Search waits until the question names the state and county it would send", () => {
  const p = picked({ topic: "snp_changes", state: "OH", county_fips: "39049" });
  expect(named(p, "", "")).toBe(false);
  expect(named(p, "Ohio", "")).toBe(false);
  expect(named(p, "Ohio", "Franklin County")).toBe(true);
  expect(named(picked({ topic: "snp_changes" }), "", "")).toBe(true);
  const page = readFileSync(join(import.meta.dir, "..", "src/lib/ai/Research.svelte"), "utf8");
  expect(page).toContain("disabled={busy || !shown}");
});

test("the lists match the tool's closed enums", () => {
  const rust = readFileSync(join(import.meta.dir, "..", "src-tauri/src/ai/outbound.rs"), "utf8");
  for (const [, words] of TOPICS) expect(rust).toContain(`=> "${words}"`);
  for (const [id, name] of CARRIERS) {
    expect(rust).toContain(`=> "${id}"`);
    expect(rust).toContain(`=> "${name}"`);
  }
  expect(years(new Date(2026, 11, 7))).toEqual(["2025", "2026", "2027", "2028"]);
});

test("Settings asks before turning web research on and names Exa's retention", () => {
  const page = readFileSync(join(import.meta.dir, "..", "src/lib/ai/WebResearch.svelte"), "utf8");
  expect(page).toContain('title="Turn on web research?"');
  expect(page).toContain("Exa sees these words and keeps them under its own retention policy");
});
