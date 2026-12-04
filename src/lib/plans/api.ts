import { call, type Receipt, type Row } from "$lib/app/call";
import { day, plural } from "$lib/app/format";
import type { ListedPolicy } from "$lib/policies/api";

export type PlanType = { id: string; name: string; description: string | null; active: number; version: number; plans: number; interests: number };
export type Dataset = { plan_year: number; source: string; release: string | null; imported_on: string; months: number; old: boolean };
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
  apply: (plan: string, year: number, id: CmsId, fields: string[], expected: number) => call<Receipt>("cms_apply", { plan, year, id, fields, expected }),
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
