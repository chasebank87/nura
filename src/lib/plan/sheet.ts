// What the review sheet and the "Nura's plan for this week" card say. No Svelte, so the tests can check every line.
// Names, titles and due days come from the vault on this device; Nura never sees them.
import { day } from "../app/format";
import type { Applied, Channel, Horizon, Playbook, Row, Spec } from "./api";
import { PLAYBOOKS } from "./playbooks";

export const TITLE = "Nura's plan for this week";
export const CHECK_FIRST = "Check before contacting";
export const CHECK_FIRST_NOTE = "Open their record and check before you contact them. Nothing is added for them.";
export const STILL_OPEN = "Still open from before";
export const LEFT_OUT = "Left out";
export const ASKED = "They asked me to contact them";
export const NOT_SENT = "Shown from your vault on this device. Nura didn't send these names.";
export const EMPTY = "Nothing to add this week.";

export const DEFAULT_SPEC: Spec = { horizon: "this_week", focus: [], daily_cap: null };

const HORIZONS: Horizon[] = ["this_week", "next_7_days", "next_14_days"];

/** The spec a "Review N tasks" button put in Today's address, or null when there is none. */
export function specFromQuery(query: URLSearchParams): Spec | null {
  const horizon = query.get("plan");
  if (!horizon) return null;
  const focus = (query.get("focus") ?? "")
    .split(",")
    .filter((p): p is Playbook => (PLAYBOOKS as readonly string[]).includes(p));
  const cap = Number(query.get("cap"));
  return {
    horizon: HORIZONS.includes(horizon as Horizon) ? (horizon as Horizon) : "this_week",
    focus,
    daily_cap: Number.isInteger(cap) && cap >= 1 && cap <= 30 ? cap : null,
  };
}

/** "14 follow-ups ready to review". */
export const cardLine = (n: number) => `${n} ${n === 1 ? "follow-up" : "follow-ups"} ready to review`;

/** "Add 14 tasks". */
export const addLabel = (n: number) => (n === 0 ? "Add tasks" : n === 1 ? "Add 1 task" : `Add ${n} tasks`);

const CHANNELS: Record<Channel, string> = { call: "Call", text: "Text", email: "Email", mail: "Mail" };

/** How a task reaches the person. Tasks for the carrier or the record itself have none. */
export const channelLabel = (c: Channel | null) => (c ? CHANNELS[c] : "No contact");

/** The sheet's rows by due day, soonest first. */
export function byDay(rows: Row[]): { due: string; label: string; rows: Row[] }[] {
  const days = new Map<string, Row[]>();
  for (const r of rows) days.set(r.due, [...(days.get(r.due) ?? []), r]);
  return [...days.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([due, list]) => ({ due, label: day(due, "long"), rows: list }));
}

const WHY: Record<string, string> = {
  do_not_contact: "do not contact",
  denied: "permission denied or refused",
  channel: "no permission for this channel",
  unknown: "permission unknown",
  unverified: "permission unverified",
  former_member: "former member",
  oep: "open enrollment period",
  no_free_day: "no free day in this plan",
  duplicate: "already added",
  no_call_permission: "no call permission recorded",
  new_enrollee: "check before contacting",
  end_unknown: "check before contacting",
  conflicting_dates: "check before contacting",
  gone: "no longer in this plan",
};

/** "Added 10 tasks. 1 left out: no permission for this channel." */
export function resultLine(a: Applied): string {
  const added = a.created === 0 ? "No tasks were added." : `Added ${a.created === 1 ? "1 task" : `${a.created} tasks`}.`;
  if (!a.left_out.length) return added;
  const reasons = [...new Set(a.left_out.map(([, why]) => WHY[why] ?? why.replace(/_/g, " ")))];
  return `${added} ${a.left_out.length} left out: ${reasons.join(", ")}.`;
}
