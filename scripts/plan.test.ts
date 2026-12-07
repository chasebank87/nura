// Nura's plan: the Today card and the review sheet. Every row here is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Row } from "../src/lib/plan/api";
import { ASKED, CHECK_FIRST, DEFAULT_SPEC, STILL_OPEN, TITLE, addLabel, byDay, cardLine, channelLabel, resultLine, specFromQuery } from "../src/lib/plan/sheet";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");

const row = (key: string, due: string): Row => ({ key, playbook: "stalled_prospect", customer: key, title: `Check in with ${key}`, due, channel: "call", reason: "No contact on record" });

test("the card counts follow-ups and the sheet adds the checked rows", () => {
  expect(TITLE).toBe("Nura's plan for this week");
  expect(cardLine(14)).toBe("14 follow-ups ready to review");
  expect(cardLine(1)).toBe("1 follow-up ready to review");
  expect(addLabel(14)).toBe("Add 14 tasks");
  expect(addLabel(1)).toBe("Add 1 task");
  expect([CHECK_FIRST, STILL_OPEN, ASKED]).toEqual(["Check before contacting", "Still open from before", "They asked me to contact them"]);
  expect(channelLabel("mail")).toBe("Mail");
  expect(channelLabel(null)).toBe("No contact");
});

test("a Review button's address opens the sheet with the model's spec", () => {
  expect(specFromQuery(new URLSearchParams(""))).toBeNull();
  expect(specFromQuery(new URLSearchParams("plan=this_week"))).toEqual(DEFAULT_SPEC);
  expect(specFromQuery(new URLSearchParams("plan=next_14_days&focus=new_lead_follow_up,turning_65,everyone&cap=3"))).toEqual({
    horizon: "next_14_days",
    focus: ["new_lead_follow_up", "turning_65"],
    daily_cap: 3,
  });
  expect(specFromQuery(new URLSearchParams("plan=forever&cap=99"))).toEqual(DEFAULT_SPEC);
});

test("rows group by due day, soonest first, and a result names why rows were left out", () => {
  const days = byDay([row("b", "2026-12-08"), row("a", "2026-12-07"), row("c", "2026-12-07")]);
  expect(days.map((d) => [d.due, d.rows.map((r) => r.key)])).toEqual([["2026-12-07", ["a", "c"]], ["2026-12-08", ["b"]]]);
  expect(resultLine({ batch: "b", created: 10, left_out: [] })).toBe("Added 10 tasks.");
  expect(resultLine({ batch: null, created: 0, left_out: [["k", "channel"], ["j", "channel"]] })).toBe("No tasks were added. 2 left out: no permission for this channel.");
});

test("Today holds the plan card, and a pr_ token renders as its review button", () => {
  const today = read("src/routes/+page.svelte");
  expect(today.indexOf("<PlanCard />")).toBeGreaterThan(today.indexOf('<div class="split">'));
  const card = read("src/lib/plan/PlanCard.svelte");
  expect(card).toContain("{cardLine(card.data.count)}");
  expect(card).toContain("specFromQuery(page.url.searchParams)");
  expect(read("src/lib/ai/Token.svelte")).toContain('shown.kind === "review"');
  // The sheet has a checkbox per row, and none on "Check before contacting".
  const sheet = read("src/lib/plan/PlanSheet.svelte");
  const check = sheet.slice(sheet.indexOf("sheet.check_first as h"), sheet.indexOf("sheet.left_out.length"));
  expect(check).not.toContain("Checkbox");
  expect(sheet).toContain("<Checkbox checked={!unchecked.has(row.key)}");
});
