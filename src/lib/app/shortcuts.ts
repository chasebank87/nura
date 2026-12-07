import { recordAt, type Here } from "./recents";

/** "lock" comes only from the iPad keyboard bridge (src-tauri/swift/ios/KeyCommands.swift). "ask" opens and closes Ask Nura. */
export type Command = "palette" | "new" | "save" | "find" | "settings" | "undo" | "close" | "log" | "lock" | "ask";
type Keys = { key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean };

const keys: Record<string, Command> = { k: "palette", n: "new", s: "save", f: "find", ",": "settings", z: "undo", l: "log", j: "ask" };

/** The command for a key press, if it is one. While text is edited, Command-Z belongs to the text. */
export function shortcut(event: Keys, editing: boolean): Command | null {
  if (!event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return null;
  const command = keys[event.key.toLowerCase()] ?? null;
  return command === "undo" && editing ? null : command;
}

const sections = ["customers", "policies", "plans", "activities", "tasks", "events", "documents"];

/** The page that Command-N opens, or null where there is nothing to make. */
export function newPage(path: string): string | null {
  const section = path.split("/")[1];
  return sections.includes(section) ? `/${section}/new` : null;
}

/** True for an address inside the app that can be opened again. */
export function isPlace(path: unknown): path is string {
  return typeof path === "string" && path.length <= 2000 && /^\/(?![/\\])[^\\\s]*$/.test(path);
}

/** Whether the page keeps its scroll position. A new tab or filter of one page is not a new page. */
export function keepsPlace(type: string, from: string | undefined, to: string | undefined): boolean {
  return type === "popstate" || type === "enter" || from === to;
}

/** The same press can arrive as a key and as a menu command. This lets one through. */
export class Once {
  #at = new Map<string, number>();
  allow(name: string, now = Date.now()): boolean {
    if (now - (this.#at.get(name) ?? -Infinity) < 150) return false;
    this.#at.set(name, now);
    return true;
  }
}

/** What the quick log sheet starts with: the customer, policy and event of the page it opens over. */
export type LogFor = { customer: string; policy: string; event: string };

/** The links a quick log takes from the page. A policy page names its customer once it has loaded. */
export function logFor(path: string, here: Here | null): LogFor {
  const at = recordAt(path);
  const none = { customer: "", policy: "", event: "" };
  if (at?.kind === "customer") return { ...none, customer: at.id };
  if (at?.kind === "event") return { ...none, event: at.id };
  if (at?.kind === "policy") return { ...none, policy: at.id, customer: here?.kind === "policy" && here.id === at.id ? (here.customer ?? "") : "" };
  return none;
}

/** The quick log keeps its own draft, apart from the full form's "activity:new:" drafts. */
export const quickDraft = (to: LogFor) => `activity:quick:${to.customer}:${to.policy}:${to.event}`;

/** The full form's draft key, as ActivityForm names it from its address. */
export const fullDraft = (to: Pick<LogFor, "customer" | "event">) => `activity:new:${to.customer}${to.event}`;

/** The full activity form for the same links. The form reads ?customer= and ?event=. */
export function fullForm(to: LogFor): string {
  const query = new URLSearchParams();
  if (to.customer) query.set("customer", to.customer);
  if (to.event) query.set("event", to.event);
  const text = query.toString();
  return text ? `/activities/new?${text}` : "/activities/new";
}

/** The time now as the time field writes it. */
export function nowTime(now = new Date()): string {
  return `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
}

/** The task a quick follow-up date adds. */
export const followTitle = (type: string | undefined) => (type ? `Follow up on ${type.toLowerCase()}` : "Follow up");

/** Which open form asks first before the window closes: the newest one with changes, so a sheet answers before the page under it. */
export function firstToAsk<T>(open: readonly T[], asks: (form: T) => boolean): T | undefined {
  return open.findLast(asks);
}

/** A number that changes with each hand-off to the full form, so a full form that is already open reads the new draft. */
export const handoffOf = (state: unknown): number | undefined => {
  const n = (state as { handoff?: unknown } | null)?.handoff;
  return typeof n === "number" ? n : undefined;
};

/** The page state that marks a new hand-off. */
export const handoff = (now = Date.now()) => ({ handoff: now }) as App.PageState;

/** Where the quick log leaves what it hands to the full form, apart from both forms' drafts. */
export const handoffDraft = (to: Pick<LogFor, "customer" | "event">) => `activity:handoff:${to.customer}:${to.event}`;

type Values = Record<string, string | boolean>;

/** A hand-off: the full form's values, the hand-off it belongs to, the quick log draft to clear once the full form takes them, and that draft as it was handed over. */
export type Handoff = { at: number; from: string; draft: string; values: Values };

/**
 * Moves the quick log to the full form. The quick log's own draft must save first, so the hand-off is never the only copy
 * of what was typed. "stay" keeps the sheet open and writes no hand-off. "moved" and "kept" both open the full form;
 * "kept" means the hand-off didn't save, so the text waits in the quick log's draft.
 */
export async function handOver(keep: () => Promise<boolean>, write: () => Promise<boolean>): Promise<"stay" | "moved" | "kept"> {
  if (!(await keep())) return "stay";
  return (await write()) ? "moved" : "kept";
}

/** The quick log's values as the full form names them. A follow-up date turns on the full form's follow-up; without one, it suggests `later`. */
export function fullValues(quick: Values, type: string | undefined, later: string): Values {
  const { follow_date, ...rest } = quick;
  return { ...rest, follow: !!follow_date, follow_title: followTitle(type), follow_date: follow_date || later, follow_time: "" };
}

/** The hand-off the page was opened with, or null when `body` is older, unreadable or names a draft that isn't a quick log's. */
export function readHandoff(body: string, at: number | undefined): Handoff | null {
  if (at === undefined) return null;
  let given: unknown;
  try {
    given = JSON.parse(body);
  } catch {
    return null;
  }
  const h = given as Partial<Handoff> | null;
  if (h?.at !== at || typeof h.from !== "string" || !h.from.startsWith("activity:quick:") || typeof h.draft !== "string" || typeof h.values !== "object" || !h.values) return null;
  const values = Object.fromEntries(Object.entries(h.values).filter(([, v]) => typeof v === "string" || typeof v === "boolean"));
  return { at, from: h.from, draft: h.draft, values };
}
