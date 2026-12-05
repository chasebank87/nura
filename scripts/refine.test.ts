// The More filters above the customer and policy lists.
import { expect, test } from "bun:test";
import { age } from "../src/lib/app/format";
import { active, type Field, NONE, options, refine, tidy } from "../src/lib/app/refine";

type Row = { id: string; birth: string | null; county: string | null; zip: string | null; types: string[]; policies: number; joined: string | null };
const row = (id: string, part: Partial<Row>): Row => ({ id, birth: null, county: null, zip: null, types: [], policies: 0, joined: null, ...part });
const rows = [
  row("odalys", { birth: "1958-03-10", county: "12086", zip: "33101", types: ["pt-advantage"], policies: 1, joined: "2026-01-15" }),
  row("bertrand", { birth: "1960-12-31", county: "12011", zip: "33301", types: ["pt-advantage", "pt-dental"], joined: "2026-06-01" }),
  row("quilla", { zip: "33109", joined: "2025-11-30T10:00:00" }),
];
const today = "2026-03-10";
const fields: Field<Row>[] = [
  { key: "state", label: "State", kind: "select", value: (r) => r.county?.slice(0, 2), name: (v) => (v === "12" ? "Florida" : v), none: "No county" },
  { key: "county", label: "County", kind: "select", value: (r) => r.county, name: (v) => ({ "12086": "Miami-Dade, FL", "12011": "Broward, FL" })[v] ?? v, none: "No county" },
  { key: "zip", label: "ZIP", kind: "text-prefix", value: (r) => r.zip },
  { key: "age", label: "Age", kind: "number-range", value: (r) => age(r.birth, today) },
  { key: "type", label: "Interested in", kind: "select", value: (r) => r.types, none: "Nothing" },
  { key: "in_force", label: "Has a policy in force", kind: "yes-no", value: (r) => r.policies > 0 },
  { key: "joined", label: "Joined", kind: "date-range", value: (r) => r.joined },
];
const ids = (chosen: Record<string, string>) => refine(rows, fields, chosen).map((r) => r.id);

test("age counts whole years on the given day", () => {
  expect(age("1958-03-10", "2026-03-10")).toBe(68);
  expect(age("1958-03-11", "2026-03-10")).toBe(67);
  expect(age("1960-12-31", "2026-12-30")).toBe(65);
  expect(age(null, today)).toBeNull();
  expect(age("not a date", today)).toBeNull();
});

test("a range with one end empty is open on that end, and rows without a value drop out", () => {
  expect(ids({ "age.from": "66" })).toEqual(["odalys"]);
  expect(ids({ "age.to": "66" })).toEqual(["bertrand"]);
  expect(ids({ "age.from": "65", "age.to": "68" })).toEqual(["odalys", "bertrand"]);
  expect(ids({ "age.from": "abc" })).toEqual(["odalys", "bertrand", "quilla"]);
  expect(ids({ "joined.from": "2026-01-01" })).toEqual(["odalys", "bertrand"]);
  expect(ids({ "joined.to": "2025-12-31" })).toEqual(["quilla"]);
  expect(ids({ "joined.from": "2026-01-15", "joined.to": "2026-01-15" })).toEqual(["odalys"]);
});

test("ZIP matches from the start", () => {
  expect(ids({ zip: "331" })).toEqual(["odalys", "quilla"]);
  expect(ids({ zip: " 333" })).toEqual(["bertrand"]);
  expect(ids({ zip: "101" })).toEqual([]);
});

test("No county finds the people without one, and is offered only when someone has none", () => {
  expect(ids({ county: NONE })).toEqual(["quilla"]);
  expect(ids({ state: "12" })).toEqual(["odalys", "bertrand"]);
  const county = fields[1];
  expect(options(county, fields, {}, rows)).toEqual([
    { value: "12011", text: "Broward, FL", count: 1 },
    { value: "12086", text: "Miami-Dade, FL", count: 1 },
    { value: NONE, text: "No county", count: 1 },
  ]);
  expect(options(county, fields, {}, rows.slice(0, 2)).map((o) => o.text)).toEqual(["Broward, FL", "Miami-Dade, FL"]);
  // Other filters narrow the choices, and what is chosen stays.
  expect(options(county, fields, { zip: "333", county: "12086" }, rows)).toEqual([
    { value: "12011", text: "Broward, FL", count: 1 },
    { value: "12086", text: "Miami-Dade, FL", count: 0 },
  ]);
});

test("a row with several values matches each of them", () => {
  expect(ids({ type: "pt-dental" })).toEqual(["bertrand"]);
  expect(ids({ type: "pt-advantage" })).toEqual(["odalys", "bertrand"]);
  expect(ids({ type: NONE })).toEqual(["quilla"]);
  expect(options(fields[4], fields, {}, rows).map((o) => [o.value, o.count])).toEqual([["pt-advantage", 2], ["pt-dental", 1], [NONE, 1]]);
});

test("yes and no", () => {
  expect(ids({ in_force: "yes" })).toEqual(["odalys"]);
  expect(ids({ in_force: "no" })).toEqual(["bertrand", "quilla"]);
});

test("filters add up, and a saved choice keeps only set values of known fields", () => {
  expect(ids({ state: "12", in_force: "no" })).toEqual(["bertrand"]);
  const chosen = { in_force: "", "age.to": " 70 ", gone: "x", zip: "33" };
  expect(tidy(fields, chosen)).toEqual({ zip: "33", "age.to": "70" });
  expect(Object.keys(tidy(fields, chosen))).toEqual(["zip", "age.to"]);
  expect(active(fields, chosen)).toBe(2);
});
