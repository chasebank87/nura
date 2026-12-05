import { call, type Receipt, type Row } from "$lib/app/call";
import { day } from "$lib/app/format";

export type PolicyStatus = "pending" | "active" | "cancelled" | "ended";
type PolicyRow = {
  id: string; customer_id: string; customer_name: string; do_not_contact: number; plan_id: string | null; plan_name: string; plan_type: string; carrier: string;
  plan_year: number | null; sale_date: string | null; effective_date: string | null; end_date: string | null; status: PolicyStatus; state: string;
  /** 1, 0, or null when a date it depends on is missing. */
  in_force: 1 | 0 | null;
  policy_number: string | null; commission: number | null; residual: number | null; review: string; version: number;
};
/** A row of the policy list, with where the customer lives and their birth date, for filters. */
export type ListedPolicy = PolicyRow & { customer_county_fips: string | null; customer_zip: string | null; customer_birth_date: string | null };
export type PolicyRecord = PolicyRow & { cms_id: string | null; notes: string | null; unmatched_reason: string | null; snapshot_is_current: number };
export type Policy = {
  record: PolicyRecord; customer: { id: string; name: string; status: string; county_fips: string | null };
  residuals: { id: string; from_month: string; amount: number | null }[];
  history: { id: string; old_status: PolicyStatus | null; new_status: PolicyStatus; effective_on: string | null; reason: string | null; recorded_at: number }[];
  documents: { id: string; name: string }[]; moves: PolicyStatus[];
  /** Healthy Options Allowance, as a printout says it. Only the page of one policy shows it. */
  allowance: { value: "qualified" | "not_qualified" | null; on: string | null };
};
export type Total = {
  formula: "in_force" | "run_rate" | "commission" | "residual" | "pipeline"; from: string | null; to: string | null; statuses: string[]; cents: number;
  undated: number; missing: number; policy_ids: string[]; undated_ids: string[]; missing_ids: string[]; estimated: number; estimated_ids: string[];
};
export type Totals = { in_force: number; commission: Total; residual: Total; run_rate: Total; pipeline: Total };

export const policies = {
  list: (customer: string | null = null) => call<ListedPolicy[]>("policy_list", { customer }),
  get: (id: string) => call<Policy>("policy_get", { id }),
  save: (id: string | null, patch: Row, expected: number | null) => call<Receipt>("policy_save", { id, patch, expected }),
  status: (id: string, to: string, fields: Row, expected: number) => call<Receipt>("policy_status", { id, to, fields, expected }),
  residual: (id: string, fromMonth: string, amount: number | null) => call<Receipt>("policy_residual", { id, fromMonth, amount }),
  removeResidual: (id: string, change: string) => call<Receipt>("policy_residual_remove", { id, change }),
  confirmAmounts: (id: string) => call<Receipt>("policy_confirm_amounts", { id }),
  remove: (id: string) => call<Receipt>("policy_delete", { id }),
  totals: (ids: string[]) => call<Totals>("policy_totals", { ids }),
};

const names: Record<string, string> = { pending: "Pending", scheduled: "Scheduled", active: "Active", cancelled: "Cancelled", ended: "Ended" };
export const stateName = (state: string) => names[state] ?? state;
type Tone = "plain" | "good" | "warn" | "bad" | "info";
export function stateTone(p: Pick<ListedPolicy, "state" | "in_force">): Tone {
  if (p.in_force === null) return "bad";
  return p.in_force === 1 ? "good" : p.state === "pending" ? "warn" : p.state === "scheduled" ? "info" : "plain";
}
/** The status in words, with what its dates say about coverage today. */
export function stateText(p: Pick<ListedPolicy, "state" | "in_force" | "end_date">): string {
  if (p.in_force === null) return `${stateName(p.state)}, needs a date`;
  if (p.in_force === 1) return p.state === "active" ? "In force" : `${stateName(p.state)}, covered to ${day(p.end_date)}`;
  return stateName(p.state);
}
export const monthName = (month: string) => {
  const [y, m] = month.split("-").map(Number);
  return new Date(y, m - 1, 1).toLocaleDateString(undefined, { month: "long", year: "numeric" });
};
export const unverified = (review: string) => (JSON.parse(review) as string[]).some((m) => m === "commission_unverified" || m === "residual_unverified");
