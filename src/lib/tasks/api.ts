import { call, type Receipt, type Row } from "$lib/app/call";
import { addDays, clock, day, todayText } from "$lib/app/format";

export type Due = "overdue" | "today" | "week" | "later" | "completed" | "cancelled";
export type Purpose = "service" | "outreach" | "follow_up" | "other";
export type Task = {
  id: string; title: string; notes: string | null; due_date: string; due_time: string | null; priority: "low" | "medium" | "high";
  purpose: Purpose; state: "open" | "completed" | "cancelled"; completed_at: number | null; is_follow_up: number;
  customer_id: string | null; event_id: string | null; policy_id: string | null; source_kind: string | null; source_ref: string | null;
  version: number; customer: string | null; event: string | null; policy: string | null; due: Due; source_live?: boolean;
};
export type Person = { id: string; name: string; email: string | null; phone: string | null; do_not_contact: number; permission: string; permission_refused: number; permission_channels: string };
export type Links = { customers: Person[]; events: { id: string; name: string; date: string }[]; policies: { id: string; customer_id: string; name: string; carrier: string }[] };
export type Group = { customers: string[]; task: Row; channel: string | null; source_kind: string | null; source_ref: string | null };
export type Choice = { id: string; name: string; included: boolean; reason: string | null };

export const tasks = {
  list: (customer: string | null = null) => call<Task[]>("task_list", { customer }),
  get: (id: string) => call<Task>("task_get", { id }),
  save: (id: string | null, patch: Row, expected: number | null) => call<Receipt>("task_save", { id, patch, expected }),
  setState: (ids: string[], state: Task["state"]) => call<Receipt>("task_set_state", { ids, state }),
  reschedule: (ids: string[], to: string) => call<Receipt>("task_reschedule", { ids, day: to }),
  remove: (ids: string[]) => call<Receipt>("task_delete", { ids }),
  links: () => call<Links>("task_links"),
  preview: (group: Group) => call<Choice[]>("task_group_preview", { group }),
  addGroup: (group: Group) => call<Receipt & { created: number; left_out: number }>("task_group_add", { group }),
};

export const purposes = [["service", "Service"], ["outreach", "Outreach"], ["follow_up", "Follow-up"], ["other", "Other"]] as const;
export const priorities = [["low", "Low"], ["medium", "Medium"], ["high", "High"]] as const;
export const channels = [["call", "Call"], ["text", "Text"], ["email", "Email"], ["mail", "Mail"]] as const;
export const states = [["open", "Open"], ["completed", "Completed"], ["cancelled", "Cancelled"]] as const;
export const named = (list: readonly (readonly [string, string])[], key: string) => list.find(([k]) => k === key)?.[1] ?? key;

export const dues: readonly (readonly [Due, string])[] = [
  ["overdue", "Overdue"], ["today", "Today"], ["week", "Next 7 days"], ["later", "Later"], ["completed", "Completed"], ["cancelled", "Cancelled"],
];
export const dueTone = (due: Due) => (({ overdue: "bad", today: "warn", completed: "good" }) as const)[due as "overdue"] ?? "plain";

/** The due day in a few words, with its time. */
export function when(task: Pick<Task, "due_date" | "due_time">): string {
  const today = todayText();
  const near: Record<string, string> = { [addDays(today, -1)]: "Yesterday", [today]: "Today", [addDays(today, 1)]: "Tomorrow" };
  const date = near[task.due_date] ?? day(task.due_date);
  return task.due_time ? `${date} at ${clock(task.due_time)}` : date;
}

/** Values for a new record. Unlike a patch, it includes fields that were filled in for the user. */
export function filled(values: Record<string, string | boolean>): Row {
  const out: Row = {};
  for (const [key, value] of Object.entries(values)) {
    if (value !== "" && value !== false) out[key] = typeof value === "boolean" ? Number(value) : value;
  }
  return out;
}

/** Reloads when the user returns or acts after a while, so due states stay right.
 *  It never runs on a timer, because that would keep the vault from locking when idle. */
export function keepFresh(reload: () => unknown) {
  let last = Date.now();
  const check = () => {
    if (Date.now() - last < 60_000) return;
    last = Date.now();
    void reload();
  };
  const back = () => document.visibilityState === "visible" && check();
  document.addEventListener("pointermove", check);
  document.addEventListener("keydown", check);
  document.addEventListener("visibilitychange", back);
  return () => {
    document.removeEventListener("pointermove", check);
    document.removeEventListener("keydown", check);
    document.removeEventListener("visibilitychange", back);
  };
}
