// The "Nura's week" card on Today and the Insights section. Every finding here is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { sectionOf } from "../src/lib/app/places";
import type { Finding, Insights } from "../src/lib/insights/api";
import { card, EMPTY, href, MOST, pinned, refLabels, weekName } from "../src/lib/insights/card";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");

const finding = (id: string, over: Partial<Finding> = {}): Finding => ({
  id,
  detector: id,
  score: 50,
  text: `${id} text`,
  figures: {},
  chart: null,
  set: { kind: "customer", ids: ["c0001", "c0002"] },
  actions: ["open_set"],
  button: "See the 2 people",
  link: null,
  ...over,
});

const data = (findings: Finding[] | null, on = true): Insights => ({
  on,
  current: findings ? { week: "2026-W49", findings } : null,
  earlier: [],
  saved: [],
});

test("the card is hidden only when insights are off", () => {
  expect(card(data([finding("lapses")], false))).toEqual({ state: "hidden" });
  expect(card(data(null, false))).toEqual({ state: "hidden" });
  expect(card(undefined)).toEqual({ state: "hidden" });
  expect(card(data([]))).toEqual({ state: "empty" });
  expect(card(data(null))).toEqual({ state: "empty" });
  expect(EMPTY).toBe("Nothing stood out this week.");
});

test("the card shows at most 3 findings, each with one action", () => {
  const five = ["consent_and_scope", "renewal_exposure", "calendar", "turning_sixty_five", "lapses"].map((id) => finding(id));
  const shown = card(data(five));
  if (shown.state !== "findings") throw new Error(shown.state);
  expect(MOST).toBe(3);
  expect(shown.items.map((i) => i.id)).toEqual(["consent_and_scope", "renewal_exposure", "calendar"]);
  expect(shown.more).toBe(2);
  for (const item of shown.items) expect(Object.keys(item).sort()).toEqual(["button", "href", "id", "text"]);
});

test("a finding's button opens its list, or the compare page for plans", () => {
  expect(href("2026-W49", finding("turning_sixty_five"))).toBe("/insights?week=2026-W49&finding=turning_sixty_five#finding-turning_sixty_five");
  const plans = finding("new_top_rated_plans", { actions: ["compare_plans"], set: null, link: "/plans/compare?county=39165&year=2027", button: "Compare plans in Warren County, OH" });
  expect(href("2026-W49", plans)).toBe("/plans/compare?county=39165&year=2027");
  expect(weekName("2026-W09")).toBe("Week 9, 2026");
});

test("the card's markup shows only template text and never a record", () => {
  const source = read("src/lib/insights/WeekCard.svelte");
  const shown = [...source.matchAll(/\{([^}#/:@]*)\}/g)].map((m) => m[1].trim()).filter((e) => /^item\./.test(e));
  expect(new Set(shown)).toEqual(new Set(["item.text", "item.button", "item.href"]));
  expect(source).not.toMatch(/members|\.label\b|set\.ids|\.name\b/);
  // A customer's name in a finding never reaches the card: the items carry text and button only.
  const named = card(data([finding("lapses", { text: "3 policies lapsed in May 2026.", button: "See the 3 policies" })]));
  expect(JSON.stringify(named)).not.toContain("c0001");
});

test("Insights is a Work section, in More on iPhone, with its own colour", () => {
  expect(sectionOf("/insights")).toEqual({ name: "Insights", to: "/insights", known: true });
  const shell = read("src/lib/app/Shell.svelte");
  expect(shell).toContain('["Work", ["Today", "Tasks", "Activities", "Events", "Insights"]]');
  expect(shell).toContain("Insights: Lightbulb");
  expect(shell).toMatch(/const tabs: Place\[\] = \[[^\]]*\];/);
  expect(/const tabs: Place\[\] = (\[[^\]]*\])/.exec(shell)![1]).not.toContain("Insights");
  const css = read("src/app.css");
  expect(css.match(/\[data-section="Insights"\]/g)?.length).toBe(2);
});

test("Today holds the card inside the split grid", () => {
  const today = read("src/routes/+page.svelte");
  const split = today.indexOf('<div class="split">');
  expect(split).toBeGreaterThan(0);
  expect(today.indexOf("<WeekCard />")).toBeGreaterThan(split);
});

test("saved insights are pinned to the Today card, newest first, even with weekly insights off", () => {
  const saved = ["a", "b", "c", "d"].map((id) => ({ id, title: `Insight ${id}`, body: "Plain text.", refs: "[]", charts: "[]", created_at: 1 }));
  const off = { ...data(null, false), saved };
  expect(card(off)).toEqual({ state: "hidden" });
  expect(pinned(off)).toEqual(saved.slice(0, MOST).map((s) => ({ id: s.id, title: s.title, href: `/insights#saved-${s.id}` })));
  expect(pinned(undefined)).toEqual([]);
  const week = read("src/lib/insights/WeekCard.svelte");
  expect(week).toContain('shown.state !== "hidden" || saved.length');
  const page = read("src/lib/insights/SavedInsight.svelte");
  expect(page).toContain('id="saved-{saved.id}"');
  expect(page).toContain("ai_insight_charts");
});

test("a saved insight's refs show only as kinds", () => {
  expect(refLabels(JSON.stringify([{ handle: "ch_abcdef", kind: "ch" }, { handle: "s_abcdef", kind: "s" }, { handle: "x_abcdef", kind: "x" }]))).toEqual(["a chart", "a list", "a record"]);
  expect(refLabels("not json")).toEqual([]);
  expect(refLabels("{}")).toEqual([]);
});
