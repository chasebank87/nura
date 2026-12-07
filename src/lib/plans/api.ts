import { call, type Receipt, type Row } from "$lib/app/call";
import { day, plural } from "$lib/app/format";
import type { ListedPolicy } from "$lib/policies/api";
import type { Chosen, Filters, ForSale, Grid, Key, Listing, Offered } from "./compare";
import type { DownloadStatus, Outcome, Progress } from "./download";

export type PlanType = {
  id: string; name: string; description: string | null; active: number; version: number; plans: number; interests: number;
  stand_in_commission: number | null; stand_in_residual: number | null;
};
export type Dataset = {
  plan_year: number; source: string; release: string | null; imported_on: string; months: number; old: boolean;
  /** "csv" for Nura's own layout, "file" for CMS files the user picked, "download" for a download. */
  origin: "csv" | "file" | "download"; files: { name: string; size: number | null; last_modified: string | null }[]; pbp: boolean;
};
export type Match = { state: "available" | "not_available" | "unknown"; reason: string; dataset: Dataset | null };
export type Plan = {
  id: string; name: string; plan_type_id: string; type_name: string; carrier: string; plan_year: number | null;
  cms_contract: string | null; cms_plan: string | null; cms_segment: string | null; premium: number | null;
  coverage: string | null; description: string | null; document_url: string | null; default_commission: number | null; default_residual: number | null;
  retired_on: string | null; retired_reason: string | null; retired: number; review: string; version: number; policies: number;
};
export type MatchedPlan = Plan & { match: Match };
export type Candidate = Plan & { exists: boolean; cms: string };
export type Detail = {
  record: Plan; interested: { id: string; name: string; status: string; do_not_contact: number }[]; policies: ListedPolicy[];
  counts: Record<string, number>; documents: { id: string; name: string }[]; duplicates: { id: string; name: string; carrier: string }[];
  service_area: string[]; area_reason: string; dataset: Dataset | null;
};
export type Affected = { customer_id: string; name: string; do_not_contact: boolean; policies: ListedPolicy[]; has_task: boolean };
export type CmsPlan = { plan_year: number; contract: string; plan: string; segment: string; name: string; carrier: string; kind: string; premium: number | null; catalog_id: string | null };
export type CmsId = [string, string, string];
export type Comparison = { cms: CmsPlan; existing: Plan | null; differences: { field: "name" | "carrier" | "premium"; own: string | number | null; cms: string | number | null }[] };
export type Picked = { name: string; text: string };
export type Files = { plans: Picked; areas: Picked; regions: Picked | null };
export type ImportPreview = {
  missing: { file: string; headers: string[] }[]; plans: number; areas: number; counties: number; plans_without_area: number;
  problems: { file: string; reason: string; count: number; lines: number[] }[]; replaces: number; ready: boolean;
};

/** A zip or folder picked in the native panel. Only Rust knows its path. */
export type ChosenFiles = { token: string; name: string; folder: boolean };
export type CmsFilesPreview = {
  year: number; year_found: number | null; release: string | null;
  files: { name: string; size: number; last_modified: string | null }[];
  refused: { file: "landscape" | "pbp"; reason: string; expected: string | null; columns: string[]; year: number | null }[];
  plans: number; types: { plan_type: string; plans: number }[]; snp_plans: number; drug_plans: number;
  counties: number; plans_without_area: number;
  left_out: { file: "landscape" | "pbp"; reason: string; count: number }[];
  unmatched: { state: string; county: string; rows: number; territory: boolean }[];
  missing: { figure: string; file: string; columns: string[] }[];
  windows_1252: string[]; pbp: boolean; pbp_plans: number; replaces: number; ready: boolean;
};

export const cmsFiles = {
  pick: (folder: boolean) => call<ChosenFiles | null>("cms_files_pick", { folder }),
  preview: (year: number, landscape: string, pbp: string | null) => call<CmsFilesPreview>("cms_files_preview", { year, landscape, pbp }),
  run: (year: number, landscape: string, pbp: string | null) => call<CmsFilesPreview>("cms_files_import", { year, landscape, pbp }),
};

/** Plain names for the stored comparison figures. */
export const figureNames: Record<string, string> = {
  premium_total: "Total monthly premium", premium_c: "Part C premium", premium_d: "Part D premium", part_b_reduction: "Part B premium reduction",
  deductible: "Medical deductible", moop_in: "In-network out-of-pocket maximum", moop_combined: "Combined out-of-pocket maximum",
  moop_out: "Out-of-network out-of-pocket maximum", copay_pcp: "Primary care visit", copay_specialist: "Specialist visit",
  copay_emergency: "Emergency room", copay_urgent: "Urgent care", hospital_stay: "Hospital stay", drugs: "Drug coverage",
  part_d_deductible: "Part D deductible", drug_deductible: "Drug deductible", tier_1: "Drug tier 1", tier_2: "Drug tier 2",
  tier_3: "Drug tier 3", tier_4: "Drug tier 4", tier_5: "Drug tier 5", dental_max: "Dental yearly maximum", eyewear: "Eyewear allowance",
  hearing_aids: "Hearing aids", otc: "Over-the-counter allowance", fitness: "Fitness", stars_overall: "Overall star rating",
  stars_c: "Part C star rating", stars_d: "Part D star rating",
};

export const plans = {
  list: () => call<Plan[]>("plan_list"),
  get: (id: string) => call<Detail>("plan_get", { id }),
  save: (id: string | null, patch: Row, expected: number | null, confirmed: boolean) => call<Receipt>("plan_save", { id, patch, expected, confirmed }),
  duplicates: (id: string | null, values: Row) => call<Plan[]>("plan_duplicates", { id, values }),
  copyCandidates: (from: number | null, to: number) => call<Candidate[]>("plan_copy_candidates", { from, to }),
  copy: (ids: string[], year: number) => call<Receipt>("plan_copy", { ids, year }),
  reviewed: (id: string) => call<Receipt>("plan_reviewed", { id }),
  affected: (id: string) => call<Affected[]>("plan_affected", { id }),
  retire: (id: string, fields: Row, customers: string[], due: string | null, expected: number) => call<Receipt>("plan_retire", { id, fields, customers, due, expected }),
  followUp: (id: string, customers: string[], due: string | null) => call<Receipt>("plan_follow_up", { id, customers, due }),
  reactivate: (id: string) => call<Receipt>("plan_reactivate", { id }),
  remove: (id: string) => call<Receipt>("plan_delete", { id }),
  matches: (customer: string | null, year: number) =>
    call<{ county_fips: string | null; dataset: Dataset | null; plans: MatchedPlan[] }>("plan_matches", { customer, year }),
};

export const planTypes = {
  list: () => call<PlanType[]>("plan_type_list"),
  save: (id: string | null, patch: Row, expected: number | null) => call<Receipt>("plan_type_save", { id, patch, expected }),
  remove: (id: string) => call<Receipt>("plan_type_delete", { id }),
};

export const cms = {
  datasets: () => call<{ plan_year: number; plans: number; counties: number; dataset: Dataset }[]>("cms_datasets"),
  preview: (files: Files, year: number) => call<ImportPreview>("cms_preview", { files, year }),
  run: (files: Files, year: number, release: string) => call<ImportPreview>("cms_import", { files, year, release }),
  find: (year: number, customer: string | null, text: string) => call<CmsPlan[]>("cms_find", { year, customer, text }),
  compare: (year: number, id: CmsId) => call<Comparison>("cms_compare", { year, id }),
  add: (year: number, id: CmsId) => call<Receipt>("cms_add", { year, id }),
  /** Adds several plans in one step. Plans already in the catalog are skipped. */
  addMany: (year: number, ids: CmsId[]) => call<Receipt>("cms_add_many", { year, ids }),
  apply: (plan: string, year: number, id: CmsId, fields: string[], expected: number) => call<Receipt>("cms_apply", { plan, year, id, fields, expected }),
};

/** Plans sold in one county, side by side. Everything is read from data already on this Mac. */
export const comparison = {
  list: (year: number, customer: string | null, county: string | null, filters: Filters) =>
    call<Listing>("compare_list", { year, customer, county, filters }),
  grid: (year: number, ids: Key[]) => call<Grid>("compare_grid", { year, ids }),
  choose: (year: number, customer: string, county: string | null, plan: Key, compared: Key[]) =>
    call<Chosen>("compare_choose", { choice: { year, customer, county, plan, compared } }),
  /** CMS plans in the customer's county that are not in the catalog, for the sale form. */
  salePlans: (year: number, customer: string | null, showSnp: boolean) => call<Offered>("compare_sale_plans", { year, customer, showSnp }),
  /** The catalog plan for a CMS plan, added when it is not there. Same path as "Choose". */
  saleAdd: (year: number, id: Key) => call<ForSale>("compare_sale_add", { year, id }),
};

/** The opt-in download from www.cms.gov. The window only asks; Rust checks and makes every request. */
export const cmsDownload = {
  status: () => call<DownloadStatus>("cms_download_status"),
  turn: (on: boolean) => call<DownloadStatus>("cms_download_turn", { on }),
  /** `manual` false is the weekly check, which does nothing until a week has passed. */
  check: (manual: boolean) => call<Outcome>("cms_download_check", { manual }),
  accept: (year: number) => call<Outcome>("cms_download_accept", { year }),
  dismiss: (year: number) => call<DownloadStatus>("cms_download_dismiss", { year }),
  progress: () => call<Progress | null>("cms_download_progress"),
  /** iPhone and iPad: states to keep on top of the ones where customers live. */
  states: (more: string[]) => call<DownloadStatus>("cms_download_states", { more }),
};

export const cmsId = (p: Plan) => [p.cms_contract, p.cms_plan, p.cms_segment].filter(Boolean).join("-") || null;
export const yearName = (year: number | null) => (year === null ? "Unknown year" : String(year));
export const isRetired = (p: Plan, today: string) => p.retired_on !== null && p.retired_on <= today;
export const reviewMarks = (text: string) => JSON.parse(text) as string[];

/** The year to sell for: the year of the effective date, or next year during fall enrollment. */
export function salesYear(today: string, effective = ""): number {
  if (/^\d{4}/.test(effective)) return Number(effective.slice(0, 4));
  return Number(today.slice(0, 4)) + (Number(today.slice(5, 7)) >= 10 ? 1 : 0);
}

const reasons: Record<string, string> = {
  county_listed: "The customer's county is in the plan's service area.",
  county_not_listed: "The customer's county is not in the plan's service area.",
  type_without_data: "CMS data doesn't cover this plan type.",
  no_year: "The plan has no year.",
  no_dataset: "There is no CMS data for this year.",
  no_id: "The plan has no CMS ID.",
  no_segment: "The plan has no segment, and CMS lists several.",
  id_absent: "The plan's ID is not in this year's CMS data.",
  no_county: "The customer has no county.",
  no_area: "The CMS data has no usable service area for this plan.",
};
export const matchReason = (reason: string) => reasons[reason] ?? "The match is unknown.";
export const matchName = (state: Match["state"]) => ({ available: "Available", not_available: "Not available", unknown: "Unknown" })[state];
export const matchTone = (state: Match["state"]) => (({ available: "good", not_available: "bad", unknown: "warn" }) as const)[state];
export const dataAge = (d: Dataset) => `CMS data from ${day(d.imported_on)}${d.old ? `, ${plural(d.months, "month")} old` : ""}`;

/** Policies without a catalog plan, such as those a printout added, linked to plans in bulk. */
export type LinkItem = { id: string; customer_id: string; customer: string; county_fips: string | null; status: string; effective_date: string | null };
export type LinkCandidate = {
  plan_id: string | null; cms: CmsId | null; year: number | null; name: string; carrier: string; plan_type: string;
  score: number;
  /** Sold in the county asked about. Null when that can't be checked. */
  sold_here: boolean | null;
  commission: number | null; residual: number | null;
};
export type LinkGroup = {
  key: string; carrier: string; product: string; plan_type: string; year: number | null;
  /** The county all its customers have, or null when they have none. */
  county: string | null; county_name: string | null;
  /** CMS data has service areas for the year, so plans can be checked by county. */
  area_known: boolean;
  policies: LinkItem[]; candidates: LinkCandidate[];
};
/** Empty text asks for the group's suggestions. Other text searches every plan of the year. */
export type LinkAsk = { year: number | null; carrier: string; plan_type: string; product: string; county: string | null; text: string; anywhere: boolean };
/** `county` is saved on the customers of these policies who have none. */
export type LinkChoice = { policies: string[]; plan_id: string | null; cms: [number, string, string, string] | null; county: string | null };
export const linking = {
  groups: () => call<LinkGroup[]>("link_groups"),
  suggest: (ask: LinkAsk) => call<LinkCandidate[]>("link_suggest", { ask }),
  link: (choices: LinkChoice[]) => call<Receipt>("link_plans", { choices }),
};
