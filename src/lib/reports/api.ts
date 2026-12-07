import { call, explain, type AppError } from "$lib/app/call";
import { day, money, plural } from "$lib/app/format";
import { explain as explainVault } from "$lib/vault/api";

export type Name = "overview" | "trends" | "mix" | "funnel" | "retention" | "events" | "aep" | "oep";
export type Request = { report: Name; from: string; to: string; group: string | null; status: string | null };
export type LeftOut = { reason: string; label: string; ids: string[] };
export type Change = { from: string; to: string; value: number; difference: number; percent: number | null; left_out: number };
export type Figure = {
  key: string; section: string; group: string; group_label: string; measure: string; label: string; formula: string; formula_name: string; how: string; from: string | null; to: string | null;
  unit: "count" | "cents" | "days"; value: number | null; kind: "customer" | "policy" | "event"; ids: string[]; amounts: number[];
  base: string[] | null; percent: number | null; left_out: LeftOut[]; estimated: string[]; change: Change | null; slot: number | null;
};
export type Report = { from: string; to: string; today: string; calculated_at: number; figures: Figure[] };
export type ListName = "customers" | "policies" | "plans" | "activities" | "tasks" | "events" | "documents";
export type Wanted = { list: ListName; ids: string[]; columns: string[]; protected: ("ssn" | "medicare_id")[] };

export const reports = {
  run: (request: Request) => call<Report>("report_run", { request }),
  pdf: (request: Request) => call<boolean>("report_pdf", { request }),
  retirement: (plan: string, fields: string[]) => call<boolean>("retirement_pdf", { plan, fields }),
  columns: (list: ListName) => call<{ key: string; label: string }[]>("export_columns", { list }),
  exportList: (wanted: Wanted, passphrase: string | null) => call<boolean>("export_list", { wanted, passphrase }),
};

export const names: [Name, string][] = [["overview", "Overview"], ["trends", "Trends"], ["mix", "Plan mix"], ["funnel", "Status funnel"], ["retention", "Retention"], ["events", "Events"], ["aep", "AEP"], ["oep", "OEP"]];
export const groups: [string, string][] = [["plan_type", "Plan type"], ["carrier", "Carrier"], ["plan", "Plan"]];
export const standings: [string, string][] = [["in_force", "In force"], ["pending", "Pending"], ["scheduled", "Scheduled"], ["cancelled", "Cancelled"], ["ended", "Ended"]];
const kinds = { customer: ["customer", "customers"], policy: ["policy", "policies"], event: ["event", "events"] } as const;
export const records = (kind: Figure["kind"], n: number) => plural(n, kinds[kind][0], kinds[kind][1]);
const lists: string[] = ["customers", "policies", "plans", "activities", "tasks", "events", "documents"] satisfies ListName[];
export const exportable = (name: string): name is ListName => lists.includes(name);

/** Tenths as text, without a needless ".0". */
export const tenths = (n: number) => (n / 10).toLocaleString(undefined, { maximumFractionDigits: 1 });
export const percent = (n: number | null) => (n === null ? "Not available" : `${tenths(n)}%`);

export function amount(unit: Figure["unit"], value: number | null): string {
  if (value === null) return "Not available";
  return unit === "cents" ? money(value) : unit === "days" ? `${tenths(value)} days` : value.toLocaleString();
}
export const show = (f: Figure) => amount(f.unit, f.value);
export const period = (f: Pick<Figure, "from" | "to">) =>
  f.from && f.to ? (f.from === f.to ? day(f.to) : `${day(f.from)} to ${day(f.to)}`) : f.to ? `Up to ${day(f.to)}` : "Now";

export function changeText(f: Figure): string {
  const c = f.change;
  if (!c) return "";
  const when = c.from === c.to ? day(c.from) : `${day(c.from)} to ${day(c.to)}`;
  if (c.difference === 0) return `Same as ${when}`;
  const part = c.percent === null ? "" : `, ${tenths(Math.abs(c.percent))}%`;
  return `${c.difference > 0 ? "Up" : "Down"} ${amount(f.unit, Math.abs(c.difference))}${part} from ${when}`;
}

/** The list that holds exactly one part of a figure. `part` is "counted", "base" or a left-out reason. */
export function href(request: Request, figure: Figure, part = "counted"): string {
  const query = new URLSearchParams({ report: request.report, from: request.from, to: request.to, figure: figure.key, part });
  if (request.group) query.set("group", request.group);
  if (request.status) query.set("status", request.status);
  return `/reports/records?${query}`;
}

export function partIds(figure: Figure, part: string): string[] | undefined {
  return part === "counted" ? figure.ids : part === "base" ? (figure.base ?? undefined) : figure.left_out.find((l) => l.reason === part)?.ids;
}

/** Why an export failed, in words. */
export function exportProblem(error: AppError): string {
  switch (error.code) {
    case "wrong_passphrase": return error.wait_seconds ? `That passphrase didn't match. Wait ${error.wait_seconds} seconds.` : "That passphrase didn't match.";
    case "wait": return `Too many tries. Wait ${error.wait_seconds} seconds.`;
    case "not_found": return "A record in this list no longer exists. Close this and try again.";
    case "conflict": return "That name belongs to a folder or a link. Choose another name.";
    case "invalid": return "Choose at least one column.";
    case "touch_unavailable": case "touch_cancelled": case "touch_invalidated": case "touch_failed": case "locked": return explainVault(error as Parameters<typeof explainVault>[0]);
    case "partial_left": case "busy": return explain(error);
    default: return "The file wasn't saved, and no unfinished copy was left. Try another place.";
  }
}
