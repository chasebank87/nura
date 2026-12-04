// Pure rules of the comparison screen. The values and their text come from Rust.
import type { Dataset } from "./api";

/** One stored figure of one plan. `text` is what the screen shows and what the timeline keeps. */
export type Cell = {
  kind: string; low: number | null; high: number | null; per: string | null; days: string | null; note: string | null;
  file: string | null; columns: string | null; text: string;
};
export type Listed = {
  contract: string; plan: string; segment: string; name: string; carrier: string; kind: "advantage" | "drug";
  plan_type: string | null; snp_type: string | null; drugs: boolean | null; pbp: boolean;
  premium: Cell; moop: Cell; stars: Cell; catalog_id: string | null;
};
export type Listing = {
  year: number; county: string | null; county_name: string | null; needs_county: boolean; candidates: string[];
  dataset: Dataset | null; download: boolean; plans: Listed[]; total: number; hidden_snp: number; types: string[]; carriers: string[];
};
export type Sort = "premium" | "moop" | "stars";
export type Filters = {
  plan_type: string | null; drugs: boolean | null; carrier: string | null; max_premium: number | null; max_moop: number | null;
  min_stars: number | null; show_snp: boolean; sort: Sort;
};
export type Line = { figure: string; label: string; cost: boolean; cells: Cell[]; same: boolean; lowest: number[] };
export type Compared = {
  contract: string; plan: string; segment: string; name: string; carrier: string; kind: string; plan_type: string | null;
  snp_type: string | null; pbp: boolean; figures: boolean; catalog_id: string | null;
};
export type Grid = { year: number; dataset: Dataset | null; plans: Compared[]; groups: { key: string; label: string; rows: Line[] }[]; same: number };
export type Key = [string, string, string];
export type Chosen = { batch: string; id: string; added: boolean; activity: string };

/** The most plans side by side. */
export const MOST = 4;

export const keyOf = (p: { contract: string; plan: string; segment: string }): Key => [p.contract, p.plan, p.segment];
export const keyText = (k: Key) => k.join("-");

/** Adds a plan to the ones being compared. A fifth is refused, so the agent can say which one to replace. */
export function addPlan(chosen: Key[], next: Key): { chosen: Key[]; full: boolean } {
  if (chosen.some((k) => keyText(k) === keyText(next))) return { chosen, full: false };
  if (chosen.length >= MOST) return { chosen, full: true };
  return { chosen: [...chosen, next], full: false };
}

/** Puts `next` where `old` was, keeping the order of the columns. */
export const replacePlan = (chosen: Key[], old: Key, next: Key): Key[] => chosen.map((k) => (keyText(k) === keyText(old) ? next : k));

export const removePlan = (chosen: Key[], gone: Key): Key[] => chosen.filter((k) => keyText(k) !== keyText(gone));

const notes: Record<string, string> = {
  medicare_defined: "The plan charges the amount Medicare sets each year. The file gives no figure.",
  not_answered: "The plan's benefit file doesn't answer this.",
  unreadable: "The value in the file couldn't be read.",
  empty: "The file leaves this empty.",
  too_new: "The plan is too new to be rated.",
  not_enough_data: "CMS had too little data to rate the plan.",
  not_given: "The file doesn't give a total.",
  no_pbp: "No PBP benefit files were imported for this year.",
  not_in_pbp: "This plan isn't in the PBP benefit files.",
  not_in_file: "The PBP file has no row for this plan.",
  column_missing: "The column this figure needs is missing from the file.",
  differs_by_county: "The file gives different values in different counties.",
  repeated: "The file lists this plan more than once with different values.",
  drug_plan: "A drug plan has no medical benefits.",
  csv_only: "Plans imported from Nura's own CSV layout have only name, carrier and premium.",
  not_stored: "This figure wasn't stored for the plan.",
};

/** Why a value is unknown, in words. Null when the value is known. */
export function unknownWhy(cell: Cell): string | null {
  if (cell.kind !== "unknown") return null;
  return (cell.note && notes[cell.note]) ?? "The files don't give this value.";
}

/** Where a value came from, such as `pbp_b7_health_prof.txt, column pbp_b7a_copay_amt_mc_min`. */
export function sourceText(cell: Cell): string {
  if (!cell.file) return "Not in any imported file.";
  const columns = (cell.columns ?? "").split(", ").filter(Boolean);
  if (columns.length === 0) return cell.file;
  return `${cell.file}, ${columns.length === 1 ? "column" : "columns"} ${columns.join(", ")}`;
}

/** The note a cell shows on hover: the reason it is unknown, then its source. */
export const cellNote = (cell: Cell) => [unknownWhy(cell), sourceText(cell)].filter(Boolean).join(" ");

/** "D-SNP" and the other types, said plainly. */
export const snpName = (snp: string) =>
  ({ "D-SNP": "Special Needs Plan for people with Medicare and Medicaid", "C-SNP": "Special Needs Plan for a chronic condition", "I-SNP": "Special Needs Plan for people in a facility" })[snp] ??
  `Special Needs Plan, ${snp}`;

/** Ages over a year are shown above the grid. */
export const ageNotice = (d: Dataset | null) => (d?.old ? `This CMS data is ${d.months} months old. Plans and figures may have changed.` : null);

/** CMS plans the sale form can add to the catalog. `reason` says why the list is empty. */
export type Offered = {
  year: number; county: string | null; county_name: string | null; reason: "no_customer" | "no_county" | "no_dataset" | null;
  plans: Listed[]; hidden_snp: number; retired: number;
};
export type ForSale = { id: string; added: boolean; batch: string | null };

/** The heading of the sale form's group of CMS plans. */
export const OFFERED_TITLE = "From CMS data, not in your catalog yet";
/** A longer list gets a search box. */
export const SEARCH_FROM = 8;

/** The box shows for a long list, and stays while it holds a search, so the search can be cleared. */
export function showSearch(count: number, search: string): boolean {
  return count >= SEARCH_FROM || search !== "";
}

/** What the group leaves out: hidden Special Needs Plans and plans retired in the catalog. */
export function offerHidden(o: Offered): string {
  const parts: string[] = [];
  if (o.hidden_snp > 0) parts.push(`${o.hidden_snp} Special Needs ${o.hidden_snp === 1 ? "Plan is" : "Plans are"} hidden. Show all to see them.`);
  if (o.retired > 0) parts.push(`${o.retired} ${o.retired === 1 ? "plan is" : "plans are"} retired in your catalog, so ${o.retired === 1 ? "it isn't" : "they aren't"} listed.`);
  return parts.join(" ");
}

/** The line under a CMS plan's name. A value the files don't give says "Unknown". */
export function offerLine(p: Listed): string {
  const value = (cell: Cell) => (cell.kind === "unknown" ? "Unknown" : cell.text);
  const parts = [
    p.carrier,
    p.plan_type ?? (p.kind === "drug" ? "Drug plan" : "Medicare Advantage"),
    `Premium ${value(p.premium)}`,
    ...(p.kind === "drug" ? [] : [`Out-of-pocket maximum ${value(p.moop)}`]),
    p.stars.kind === "stars" ? p.stars.text : `Star rating ${value(p.stars)}`,
  ];
  return parts.join(", ");
}

/** Plans whose name, carrier or CMS ID holds every word typed. */
export function searchOffered(plans: Listed[], text: string): Listed[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return plans;
  return plans.filter((p) => {
    const hay = `${p.name} ${p.carrier} ${p.contract}-${p.plan}-${p.segment}`.toLowerCase();
    return words.every((w) => hay.includes(w));
  });
}

/** Why the group is empty, in words. */
export function offerEmpty(o: Offered, year: number): string {
  switch (o.reason) {
    case "no_customer":
      return "Choose a customer to see the CMS plans sold in their county.";
    case "no_county":
      return "The customer has no county, so CMS plans can't be listed.";
    case "no_dataset":
      return `There is no CMS data for ${year}.`;
    default:
      if (o.hidden_snp > 0 || o.retired > 0) return offerHidden(o);
      return `Every CMS plan sold here in ${year} is in your catalog.`;
  }
}

/** The groups and rows on show. "Only show differences" drops rows that match, and a group left with none. */
export function shownGroups(groups: Grid["groups"], hideSame: boolean): Grid["groups"] {
  if (!hideSame) return groups;
  return groups.map((g) => ({ ...g, rows: g.rows.filter((r) => !r.same) })).filter((g) => g.rows.length > 0);
}

/** The total monthly premium of the plan in column `i`, or null when the grid has no such row. */
export function premiumOf(grid: Grid, i: number): Cell | null {
  for (const g of grid.groups) {
    const row = g.rows.find((r) => r.figure === "premium_total");
    if (row) return row.cells[i] ?? null;
  }
  return null;
}
