// Emailing a report (Nura assistant spec §7.7). Rust renders the PDF and opens the mail app's compose window; the user
// picks the recipient and presses Send. The dialog's words come from Rust. No Svelte here, so the tests can check it.
import type { Request } from "./api";

export type EmailKind = Request["report"] | "plan_retirement" | "digest";
/** What `report_email` takes. `from` and `to` are the report's days, never a recipient. */
export type Email = {
  report: EmailKind;
  from: string | null;
  to: string | null;
  group: string | null;
  status: string | null;
  plan: string | null;
  clients: boolean;
  fields: string[];
  to_self: boolean;
};
/** What `report_email_dialog` says. */
export type EmailDialog = { file: string; line: string; copies: string; fallback: string; retirement: boolean; columns: string[]; policy_note: string | null };
export type Outcome = "done" | "cancelled" | "unavailable";

export const INCLUDE = "Include client list";
export const HEALTH = "may include health details";

/** The customer fields the retirement report may add: key, label and hint. Notes and activities always start off. */
export const CLIENT_FIELDS: [string, string, string][] = [
  ["phone", "Phone", ""], ["email", "Email", ""], ["address", "Address", ""], ["birth_date", "Birth date", ""],
  ["notes", "Notes", HEALTH], ["activities", "Activities", HEALTH],
];
const PRESELECTABLE = ["phone", "email", "address", "birth_date"];

const blank = { from: null, to: null, group: null, status: null, plan: null, clients: false, fields: [], to_self: false };

/** One of the six reports as the Reports page shows it. */
export const fromReport = (r: Request): Email => ({ ...blank, report: r.report, from: r.from, to: r.to, group: r.group, status: r.status });

/** The plan retirement report. It starts as a summary with no client list. */
export const forRetirement = (plan: string): Email => ({ ...blank, report: "plan_retirement", plan });

/** What a confirmed `email_report` hands the dialog. Anything unexpected is dropped. */
export function fromFile(file: Record<string, unknown> | null): Email | null {
  const text = (v: unknown) => (typeof v === "string" ? v : null);
  const report = text(file?.report) as EmailKind | null;
  if (!file || !report) return null;
  return {
    report, from: text(file.from), to: text(file.to), group: text(file.group), status: text(file.status), plan: text(file.plan),
    clients: false, fields: preselected(file.fields), to_self: file.to_self === true,
  };
}

/** The fields the picker starts with: what Nura preselected, but never notes or activities. */
export const preselected = (fields: unknown): string[] =>
  (Array.isArray(fields) ? fields : []).filter((f): f is string => typeof f === "string" && PRESELECTABLE.includes(f));

/** The request as the user left the dialog. Only the retirement report has a client list, and its fields count only
 * while "Include client list" is on. */
export function chosen(base: Email, clients: boolean, fields: string[]): Email {
  if (base.report !== "plan_retirement" || !clients) return { ...base, clients: false, fields: [] };
  return { ...base, clients: true, fields: CLIENT_FIELDS.map(([key]) => key).filter((key) => fields.includes(key)) };
}
