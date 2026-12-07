// The confirmation dialog for an action Nura proposes (spec §7.4). Rust works out who is included and who is left out,
// and the page names them from the vault on this device. Nothing here goes to the model, which only learns whether the
// user confirmed. No Svelte, so the tests can check every line.
import { day } from "../app/format";
import { CLIENT_FIELDS, chosen, fromFile } from "../reports/email";
import { draftEffect, type DraftChannel } from "./draft";

export type Tool =
  | "create_tasks"
  | "save_insight"
  | "log_activity"
  | "complete_tasks"
  | "reschedule_tasks"
  | "export_list"
  | "export_mailing"
  | "export_report_pdf"
  | "export_retirement_pdf"
  | "email_report"
  | "draft_message"
  | "web_research";

/** A group of records by id: who gets the task, or who is left out for one reason. */
export type Group = { group: string; kind: string; ids: string[] };
export type Prefill = { customer: string; event: string; type_id: string; date: string; follow_date: string };
/** What `ai_pending` gives for the action that waits. */
export type Pending = {
  call: string;
  tool: Tool;
  args: Record<string, unknown>;
  groups: Group[];
  prefill: Prefill | null;
  file: Record<string, unknown> | null;
  epoch: number;
};

/** "Check before contacting": people Nura isn't sure about. They get nothing until the user checks. */
export const CHECK_FIRST = "Check before contacting";
export const NOT_SENT = "Shown from your vault on this device. Nura didn't send these names.";

const REASONS: Record<string, string> = {
  do_not_contact: "do not contact",
  channel: "no permission",
  unknown: "no permission",
  unverified: "no permission",
  denied: "no permission",
  duplicate: "already have this task",
  oep: "may have changed plans in the annual enrollment period",
  former_member: "former member",
};

/** A reason in the left-out line. */
export const reasonLabel = (reason: string) => REASONS[reason] ?? reason.replace(/_/g, " ");

const people = (n: number) => (n === 1 ? "1 person" : `${n} people`);

/** The group of a pending action, or none. */
export const group = (p: Pending, name: string) => p.groups.find((g) => g.group === name)?.ids ?? [];

/** The groups that leave people out, with anyone in them. "Check before contacting" has its own list. */
export function leftOut(p: Pending): Group[] {
  return p.groups.filter((g) => g.group !== "included" && g.group !== "check_first" && g.ids.length > 0);
}

/** "3 people left out: no permission or do not contact." Each reason once, in a fixed order. */
export function leftOutLine(p: Pending): string | null {
  const groups = leftOut(p);
  const total = groups.reduce((n, g) => n + g.ids.length, 0);
  if (!total) return null;
  const reasons = [...new Set(groups.map((g) => reasonLabel(g.group)))].sort((a, b) => order(a) - order(b));
  return `${people(total)} left out: ${reasons.join(" or ")}.`;
}

const ORDER = ["no permission", "do not contact"];
const order = (label: string) => (ORDER.includes(label) ? ORDER.indexOf(label) : ORDER.length);

const quoted = (text: unknown) => `“${String(text ?? "")}”`;

/** The dialog's title. */
export function title(tool: Tool): string {
  return {
    create_tasks: "Add tasks",
    save_insight: "Save insight",
    log_activity: "Log activity",
    complete_tasks: "Complete tasks",
    reschedule_tasks: "Move tasks",
    export_list: "Save a list",
    export_mailing: "Save a mailing list",
    export_report_pdf: "Save a report",
    export_retirement_pdf: "Save the retirement report",
    email_report: "Email a report",
    draft_message: "Review drafts",
    web_research: "Search the web",
  }[tool];
}

/** The button that does it. */
export function confirmLabel(tool: Tool): string {
  return {
    create_tasks: "Add tasks",
    save_insight: "Save insight",
    log_activity: "Save activity",
    complete_tasks: "Complete tasks",
    reschedule_tasks: "Move tasks",
    export_list: "Save file",
    export_mailing: "Save file",
    export_report_pdf: "Save file",
    export_retirement_pdf: "Save file",
    email_report: "Open Mail",
    draft_message: "Done",
    web_research: "Search",
  }[tool];
}

const REPORT: Record<string, string> = {
  overview: "Overview",
  trends: "Monthly trends",
  mix: "Plan mix",
  funnel: "Status funnel",
  retention: "Retention",
  events: "Event results",
};

/** What happens on Confirm, in one sentence, with the numbers read on this device. */
export function effect(p: Pending): string {
  const n = group(p, "included").length;
  const a = p.args;
  switch (p.tool) {
    case "create_tasks":
      return n
        ? `Adds the task ${quoted(a.title)} for ${people(n)}, due ${day(String(a.due), "long")}.`
        : "No one in this list can get this task.";
    case "save_insight":
      return `Saves ${quoted(a.title)} to Insights and the Today card.`;
    case "log_activity":
      return "Opens the activity form. Type your notes and press Save.";
    case "complete_tasks":
      return n ? `Completes ${n === 1 ? "1 open task" : `${n} open tasks`}.` : "There are no open tasks in this list.";
    case "reschedule_tasks":
      return n ? `Moves ${n === 1 ? "1 open task" : `${n} open tasks`} to ${day(String(a.day), "long")}.` : "There are no open tasks in this list.";
    case "export_list":
      return `Saves ${n === 1 ? "1 record" : `${n} records`} as a CSV file. You choose where.`;
    case "export_mailing":
      return n
        ? `Saves a mailing list of ${people(n)} as a CSV file. People with no address are left out of the file.`
        : "No one in this list allows mail.";
    case "draft_message":
      return draftEffect(a.channel as DraftChannel, n);
    case "export_report_pdf": {
      const f = p.file ?? {};
      return `Saves the ${REPORT[String(f.report)] ?? "report"} report for ${day(String(f.from), "long")} to ${day(String(f.to), "long")} as a PDF. You choose where.`;
    }
    case "export_retirement_pdf":
      return "Saves the plan retirement report as a PDF with the fields you pick. You choose where.";
    case "email_report":
      // The dialog shows Rust's line, which knows whether the agent's address is set.
      return "";
    case "web_research":
      // Research.svelte asks its own question, from the pickers.
      return "";
  }
}

/** Whether Confirm can do anything. An empty task or file list has nothing to confirm. */
export function canConfirm(p: Pending): boolean {
  if (["create_tasks", "complete_tasks", "reschedule_tasks", "export_list", "export_mailing", "draft_message"].includes(p.tool)) return group(p, "included").length > 0;
  return true;
}

/** What the user picked in the dialog: the retirement report's client list and its fields. */
export type Choice = { clients: boolean; fields: string[] };

/** The command and arguments that save a file or open Mail after Confirm. Null for an action Rust does itself. */
export function saveCall(p: Pending, choice: Choice = { clients: false, fields: [] }): { command: string; args: Record<string, unknown> } | null {
  const f = p.file;
  if (!f) return null;
  switch (p.tool) {
    case "export_retirement_pdf":
      // The fields are the user's pick in the dialog, in the report's order. The model can't pass any.
      return { command: "retirement_pdf", args: { plan: f.plan, fields: CLIENT_FIELDS.map(([key]) => key).filter((key) => choice.fields.includes(key)) } };
    case "email_report": {
      const base = fromFile(f);
      return base ? { command: "report_email", args: { request: chosen(base, choice.clients, choice.fields) } } : null;
    }
    case "export_list":
      return { command: "export_list", args: { wanted: { list: f.list, ids: f.ids, columns: f.columns }, passphrase: null } };
    case "export_mailing":
      return { command: "mailing_export", args: { ids: f.ids } };
    case "export_report_pdf":
      return { command: "report_pdf", args: { request: { report: f.report, from: f.from, to: f.to, group: f.group, status: f.status } } };
    default:
      return null;
  }
}

/** Where Quick Log opens, and what it starts with. */
export function quickLog(p: Pending): { to: { customer: string; policy: string; event: string }; given: { type_id: string; date: string; follow_date: string } } | null {
  const f = p.prefill;
  if (p.tool !== "log_activity" || !f) return null;
  return { to: { customer: f.customer, policy: "", event: f.event }, given: { type_id: f.type_id, date: f.date, follow_date: f.follow_date } };
}

/** Whether the last message waits for the user. */
export const waits = (notice: { code: string } | null | undefined) => notice?.code === "waiting";
