// Rules of the plan comparison screen that need no window.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { addPlan, ageNotice, cellNote, type Cell, type Grid, premiumOf, shownGroups, type Key, type Listed, type Offered, OFFERED_TITLE, offerEmpty, offerHidden, offerLine, removePlan, replacePlan, searchOffered, showSearch, snpName, sourceText, unknownWhy } from "../src/lib/plans/compare";

const cell = (part: Partial<Cell>): Cell => ({ kind: "amount", low: 0, high: null, per: null, days: null, note: null, file: null, columns: null, text: "$0.00", ...part });
const key = (n: number): Key => [`H000${n}`, "001", "000"];

test("a fifth plan is refused so the agent can choose which to replace", () => {
  let chosen: Key[] = [];
  for (const n of [1, 2, 3, 4]) chosen = addPlan(chosen, key(n)).chosen;
  expect(chosen).toHaveLength(4);
  expect(addPlan(chosen, key(2))).toEqual({ chosen, full: false });
  expect(addPlan(chosen, key(5))).toEqual({ chosen, full: true });
  expect(replacePlan(chosen, key(2), key(5))).toEqual([key(1), key(5), key(3), key(4)]);
  expect(removePlan(chosen, key(1))).toEqual([key(2), key(3), key(4)]);
});

test("every value names its file and column, and an unknown one says why", () => {
  const one = cell({ file: "pbp_b7_health_prof.txt", columns: "pbp_b7a_copay_amt_mc_min" });
  expect(sourceText(one)).toBe("pbp_b7_health_prof.txt, column pbp_b7a_copay_amt_mc_min");
  expect(sourceText(cell({ file: "pbp_Section_D.txt", columns: "pbp_d_comb_max_enr_amt_yn, pbp_d_comb_max_enr_amt" }))).toBe(
    "pbp_Section_D.txt, columns pbp_d_comb_max_enr_amt_yn, pbp_d_comb_max_enr_amt",
  );
  expect(sourceText(cell({}))).toBe("Not in any imported file.");
  expect(unknownWhy(one)).toBeNull();
  const unknown = cell({ kind: "unknown", low: null, note: "medicare_defined", file: "pbp_Section_D.txt", columns: "pbp_d_inn_deduct_yn", text: "Unknown" });
  expect(unknownWhy(unknown)).toContain("Medicare sets");
  expect(cellNote(unknown)).toBe(`${unknownWhy(unknown)} pbp_Section_D.txt, column pbp_d_inn_deduct_yn`);
  expect(unknownWhy(cell({ kind: "unknown", note: "something_new" }))).toBe("The files don't give this value.");
});

test("every reason Rust gives for an unknown value has words", () => {
  const files = ["cms/figures.rs", "cms/landscape.rs", "cms/files.rs", "cms/compare.rs"].map((f) => readFileSync(join(import.meta.dir, "../src-tauri/src/records", f), "utf8")).join("\n");
  const rust = new Set([...files.matchAll(/(?:Value|Cell)::unknown\("(\w+)"\)/g)].map((m) => m[1]));
  for (const note of ["drug_plan", "not_stored"]) rust.add(note);
  expect(rust.size).toBeGreaterThan(12);
  for (const note of rust) expect(`${note} ${unknownWhy(cell({ kind: "unknown", note }))}`).not.toBe(`${note} The files don't give this value.`);
});

test("Special Needs Plans and old data are named plainly", () => {
  expect(snpName("D-SNP")).toContain("Medicaid");
  expect(snpName("Other")).toBe("Special Needs Plan, Other");
  const set = { plan_year: 2027, source: "", release: null, imported_on: "2025-10-01", months: 14, old: true, origin: "file" as const, files: [], pbp: true };
  expect(ageNotice(set)).toBe("This CMS data is 14 months old. Plans and figures may have changed.");
  expect(ageNotice({ ...set, old: false })).toBeNull();
  expect(ageNotice(null)).toBeNull();
});

const listed = (part: Partial<Listed>): Listed => ({
  contract: "H0001", plan: "001", segment: "000", name: "Example Gold", carrier: "Example Health", kind: "advantage", plan_type: "HMO",
  snp_type: null, drugs: true, pbp: true, premium: cell({ text: "$0.00" }), moop: cell({ low: 450000, text: "$4,500.00" }),
  stars: cell({ kind: "stars", low: 45, text: "4.5 stars" }), catalog_id: null, ...part,
});
const offer = (part: Partial<Offered>): Offered => ({ year: 2027, county: "39165", county_name: "Warren County, OH", reason: null, plans: [], hidden_snp: 0, retired: 0, ...part });

test("a CMS plan in the sale form shows known values and says Unknown for the rest", () => {
  expect(offerLine(listed({}))).toBe("Example Health, HMO, Premium $0.00, Out-of-pocket maximum $4,500.00, 4.5 stars");
  const unknown = cell({ kind: "unknown", low: null, note: "too_new", text: "Unknown" });
  expect(offerLine(listed({ stars: unknown, moop: unknown }))).toBe("Example Health, HMO, Premium $0.00, Out-of-pocket maximum Unknown, Star rating Unknown");
  expect(offerLine(listed({ kind: "drug", plan_type: "PDP", name: "Example Rx" }))).toBe("Example Health, PDP, Premium $0.00, 4.5 stars");
  expect(offerLine(listed({ plan_type: null }))).toContain("Medicare Advantage");
});

test("searching CMS plans needs every word in the name, carrier or ID", () => {
  const plans = [listed({}), listed({ name: "Sample Care", carrier: "Sample Insurance", contract: "H0002" })];
  expect(searchOffered(plans, "").map((p) => p.name)).toEqual(["Example Gold", "Sample Care"]);
  expect(searchOffered(plans, "sample care").map((p) => p.name)).toEqual(["Sample Care"]);
  expect(searchOffered(plans, "h0001-001").map((p) => p.name)).toEqual(["Example Gold"]);
  expect(searchOffered(plans, "gold sample")).toEqual([]);
});

test("an empty CMS group says why", () => {
  expect(offerEmpty(offer({ reason: "no_customer", county: null }), 2027)).toContain("Choose a customer");
  expect(offerEmpty(offer({ reason: "no_county", county: null }), 2027)).toContain("no county");
  expect(offerEmpty(offer({ reason: "no_dataset" }), 2027)).toBe("There is no CMS data for 2027.");
  expect(offerEmpty(offer({ hidden_snp: 2 }), 2027)).toContain("Special Needs");
  expect(offerEmpty(offer({}), 2027)).toBe("Every CMS plan sold here in 2027 is in your catalog.");
  expect(OFFERED_TITLE).toBe("From CMS data, not in your catalog yet");
  expect(offerEmpty(offer({ retired: 1 }), 2027)).toBe("1 plan is retired in your catalog, so it isn't listed.");
});

test("the group says what it leaves out", () => {
  expect(offerHidden(offer({}))).toBe("");
  expect(offerHidden(offer({ hidden_snp: 1, retired: 2 }))).toBe("1 Special Needs Plan is hidden. Show all to see them. 2 plans are retired in your catalog, so they aren't listed.");
});

test("the search box shows for 8 or more plans, and while it holds a search", () => {
  expect(showSearch(7, "")).toBe(false);
  expect(showSearch(8, "")).toBe(true);
  expect(showSearch(7, "gold")).toBe(true);
});

test("only differences hides matching rows and any group left empty", () => {
  const row = (figure: string, same: boolean) => ({ figure, label: figure, cost: true, cells: [cell({}), cell({})], same, lowest: [] });
  const groups: Grid["groups"] = [
    { key: "costs", label: "Costs", rows: [row("premium_total", false), row("deductible", true)] },
    { key: "drugs", label: "Drugs", rows: [row("drug_deductible", true)] },
  ];
  expect(shownGroups(groups, false)).toBe(groups);
  const shown = shownGroups(groups, true);
  expect(shown.map((g) => g.key)).toEqual(["costs"]);
  expect(shown[0].rows.map((r) => r.figure)).toEqual(["premium_total"]);
});

test("the replace dialog reads each plan's premium from the grid", () => {
  const premium = { figure: "premium_total", label: "Premium", cost: true, cells: [cell({ text: "$0.00" }), cell({ low: 2900, text: "$29.00" })], same: false, lowest: [0] };
  const grid: Grid = { year: 2027, dataset: null, plans: [], same: 0, groups: [{ key: "costs", label: "Costs", rows: [premium] }] };
  expect(premiumOf(grid, 1)?.text).toBe("$29.00");
  expect(premiumOf(grid, 5)).toBeNull();
  expect(premiumOf({ ...grid, groups: [] }, 0)).toBeNull();
});
