// The words of "Fill in missing info". Every person here is invented.
import { expect, test } from "bun:test";
import type { Candidate, Entry, Fill, Plan } from "../src/lib/scan/api";
import { applyDetail, candidateLine, differLine, fieldLine, fillLine, headline, lookLine, nuraLine, openItems, parts, picked, questionLabel, replaced, replaceLine, rowLine, skippedLine, title, toggled, unreadLine, usedOf, viewOf } from "../src/lib/scan/fill";

const summary = (more: Partial<Plan["summary"]> = {}): Plan["summary"] => ({
  customers: 3, values: 7, by_field: [["zip", 3], ["county_fips", 3], ["phone", 1]], questions: 2, checks: 1, changed: 0, nothing: 0,
  skipped: { not_in_nura: 10, no_name: 2, by_you: 0, unread_lines: 0 }, ...more,
});

const fill = (more: Partial<Fill>): Fill => ({ row: "r1", field: "zip", value: "45040", printed: "45040", from: "paper", marks: [], settled: false, shown: null, spots: [], ...more });

const entry = (more: Partial<Entry>): Entry => ({
  id: "r1", kind: "ready", how: "auto", paper_name: "RUTH ALVAREZ", paper: [], customer: { id: "c1", name: "Ruth Alvarez" },
  version: 1, fills: [], differences: [], candidates: [], conflicts: [], rows: [], spots: [], ...more,
});

const candidate = (more: Partial<Candidate>): Candidate => ({ id: "c1", name: "Ruth Alvarez", fit: "same", agree: [], differ: [], hints: [], values: [], version: 1, ...more });

test("the summary counts customers, fields, open items and skipped rows", () => {
  const s = summary();
  expect(headline(s)).toBe("Nura can fill 3 customers.");
  expect(headline(summary({ customers: 1 }))).toBe("Nura can fill 1 customer.");
  expect(headline(summary({ customers: 0 }))).toBe("Nothing is ready to fill yet.");
  expect(headline(summary({ customers: 0, questions: 0, checks: 0 }))).toBe("Nothing to fill.");
  expect(fieldLine(s.by_field)).toBe("ZIP for 3, County for 3, Phone for 1.");
  expect(fieldLine([])).toBe("");
  expect(openItems(s).map((o) => o.text)).toEqual(["2 questions", "1 value to check"]);
  expect(openItems(summary({ questions: 1, checks: 2, changed: 1 })).map((o) => o.text)).toEqual(["1 question", "2 values to check", "1 changed"]);
  expect(skippedLine(s)).toBe("12 rows skipped: 10 aren't in Nura, 2 have no name Nura could read.");
  expect(skippedLine(summary({ skipped: { not_in_nura: 1, no_name: 0, by_you: 1, unread_lines: 0 } }))).toBe("2 rows skipped: 1 isn't in Nura, 1 skipped by you.");
  expect(skippedLine(summary({ skipped: { not_in_nura: 0, no_name: 0, by_you: 0, unread_lines: 3 } }))).toBe("");
  expect(unreadLine(3)).toBe("3 printed lines couldn't be read.");
  expect(unreadLine(0)).toBe("");
});

test("a question says what agrees and what differs", () => {
  expect(candidateLine(candidate({}))).toBe("Only the name matches.");
  expect(candidateLine(candidate({ agree: ["zip", "phone"], differ: ["birth_date"] }))).toBe("Same ZIP and phone. Birth date differs.");
  expect(candidateLine(candidate({ agree: ["street", "zip", "phone"] }))).toBe("Same street, ZIP and phone.");
  expect(candidateLine(candidate({ fit: "near", hints: ["email"] }))).toBe("Same email. Suffix differs.");
  expect(candidateLine(candidate({ fit: "middle" }))).toBe("Middle name differs.");
  expect(candidateLine(candidate({ agree: ["member_id"] }))).toBe("Same member ID.");
  expect(candidateLine(candidate({ differ: ["member_id"] }))).toBe("Member ID differs.");
  expect(nuraLine(candidate({ values: [["birth_date", "1951-01-30"], ["phone", "(555) 555-0107"], ["address", "9 Oak Ave"], ["zip", "45011"]] })))
    .toBe(`Born ${new Date(1951, 0, 30).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" })} · (555) 555-0107 · 9 Oak Ave · ZIP 45011`);
  expect(nuraLine(candidate({}))).toBe("");
  expect(questionLabel(entry({}), candidate({ agree: ["zip"] }))).toBe("Is this the same person? Ruth Alvarez on paper. Ruth Alvarez in Nura, same ZIP.");
  expect(title("VAN DER BERG, MARY-ANN O'NEIL")).toBe("Van Der Berg, Mary-Ann O'Neil");
  expect(title("Ruth deVries")).toBe("Ruth deVries");
});

test("fills and differences read as plain lines", () => {
  expect(fillLine(fill({ from: "address" }))).toBe("ZIP 45040, from the address");
  expect(fillLine(fill({ field: "county_fips", value: "39165", shown: "Warren County, OH", from: "zip" }))).toBe("Warren County, OH, from the ZIP");
  expect(fillLine(fill({ field: "phone", value: "(555) 555-0142" }))).toBe("Phone (555) 555-0142");
  // A County column chose among the counties of the ZIP.
  expect(fillLine(fill({ field: "county_fips", value: "39017", shown: "Butler County, OH", printed: "Butler", from: "paper" }))).toBe("Butler County, OH");
  expect(differLine({ row: "r1", field: "phone", now: "(555) 010-0100", paper: "(555) 555-0142", used: false, open: false, spots: [] })).toBe("Phone. In Nura: (555) 010-0100. On paper: (555) 555-0142");
  expect(replaceLine({ row: "r1", field: "phone", now: "(555) 010-0100", paper: "(555) 555-0142", used: true, open: false, spots: [] })).toBe("Phone (555) 555-0142, replaces (555) 010-0100");
});

test("the confirm dialog says when a value in Nura is replaced", () => {
  const diff = (used: boolean) => ({ row: "a", field: "phone", now: "1", paper: "2", used, open: false, spots: [] });
  const plan: Plan = { summary: summary(), entries: [entry({ differences: [diff(true), diff(false)] }), entry({ kind: "question", differences: [diff(true)] })] };
  expect(replaced(plan)).toBe(1);
  expect(applyDetail(0)).toBe("Only empty fields change. You can undo this until Nura locks.");
  expect(applyDetail(1)).toBe("Empty fields are filled, and 1 value you chose from paper replaces what Nura has. You can undo this until Nura locks.");
  expect(applyDetail(2)).toBe("Empty fields are filled, and 2 values you chose from paper replace what Nura has. You can undo this until Nura locks.");
});

test("the parts of the review, and what a row takes from paper", () => {
  const plan: Plan = {
    summary: summary(),
    entries: [
      entry({ id: "a", fills: [fill({}), fill({ row: "a", field: "address", marks: ["low_confidence"] })], differences: [{ row: "a", field: "phone", now: "1", paper: "2", used: true, open: false, spots: [] }] }),
      entry({ id: "b", kind: "question" }),
      entry({ id: "c", kind: "changed" }),
      entry({ id: "d", kind: "gone" }),
      entry({ id: "e", kind: "nothing" }),
      entry({ id: "f", kind: "ready", conflicts: [{ field: "zip", values: [["f", "45040"], ["g", "45036"]], chosen: "g" }] }),
    ],
  };
  const p = parts(plan);
  expect(p.questions.map((e) => e.id)).toEqual(["b"]);
  expect(p.checks.map((e) => e.id)).toEqual(["a"]);
  expect(p.changed.map((e) => e.id)).toEqual(["c", "d"]);
  expect(p.ready.map((e) => e.id)).toEqual(["a", "f"]);
  expect(p.nothing.map((e) => e.id)).toEqual(["e"]);
  expect(usedOf(plan, "a")).toEqual(["phone"]);
  expect(usedOf(plan, "g")).toEqual(["zip"]);
  expect(toggled(["phone"], "phone")).toEqual([]);
  expect(toggled([], "zip")).toEqual(["zip"]);
});

test("a date that fills reads as a day", () => {
  expect(fillLine(fill({ field: "birth_date", value: "1958-04-12" }))).toBe(`Birth date ${new Date(1958, 3, 12).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" })}`);
});

test("a list row says what fills in one line, and what needs a look", () => {
  const diff = (field: string, used: boolean) => ({ row: "r1", field, now: "1", paper: "2", used, open: false, spots: [] });
  const ruth = entry({ fills: [fill({}), fill({ field: "county_fips", value: "39165", shown: "Warren County, OH", from: "zip" })] });
  expect(rowLine(ruth)).toBe("ZIP 45040 · Warren County");
  expect(lookLine(ruth)).toBe("");
  // A value still to check is not in the line yet, and a paper value the user chose is.
  const harold = entry({ fills: [fill({}), fill({ field: "phone", value: "(555) 555-0107", marks: ["low_confidence"] })], differences: [diff("phone", true), diff("email", false), diff("address", false)] });
  expect(rowLine(harold)).toBe("ZIP 45040 · Phone from paper");
  expect(lookLine(harold)).toBe("1 value to check · 2 values differ");
  const joan = entry({ conflicts: [{ field: "zip", values: [["a", "45040"], ["b", "45036"]], chosen: null }, { field: "phone", values: [["a", "1"], ["b", "2"]], chosen: "a" }] });
  expect(lookLine(joan)).toBe("Choose a ZIP");
});

test("the list is the view for a long review, unless this device chose", () => {
  expect(viewOf(null, 8)).toBe("cards");
  expect(viewOf(null, 9)).toBe("list");
  expect(viewOf("cards", 40)).toBe("cards");
  expect(viewOf("list", 2)).toBe("list");
  expect(viewOf("table", 40)).toBe("list");
});

test("unticked rows are skipped in one call, and the count leaves them out", () => {
  const plan: Plan = {
    summary: summary({ customers: 4 }),
    entries: [
      entry({ id: "a", customer: { id: "c1", name: "Ruth Alvarez" }, rows: ["a2"], differences: [{ row: "a", field: "phone", now: "1", paper: "2", used: true, open: false, spots: [] }] }),
      entry({ id: "b", customer: { id: "c2", name: "Harold Finch" } }),
      entry({ id: "c", customer: { id: "c3", name: "Flora Moss" }, differences: [{ row: "c", field: "phone", now: "1", paper: "2", used: true, open: false, spots: [] }] }),
      entry({ id: "d", customer: { id: "c4", name: "Nina Cole" } }),
      entry({ id: "q", kind: "question" }),
    ],
  };
  expect(picked(plan, new Set())).toEqual({ customers: 4, replacing: 2, steps: [] });
  const some = picked(plan, new Set(["a", "d", "q"]));
  expect(some.customers).toBe(2);
  expect(some.replacing).toBe(1);
  // Every row of a person, and nothing for an entry that isn't ready.
  expect(some.steps).toEqual([
    { id: "a", target: null, state: "skipped" },
    { id: "a2", target: null, state: "skipped" },
    { id: "d", target: null, state: "skipped" },
  ]);
  expect(picked(plan, new Set(["a", "b", "c", "d"])).customers).toBe(0);
});
