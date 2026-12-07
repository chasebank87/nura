import { call, type Receipt, type Row } from "$lib/app/call";
import { clock, parseMoney, todayText } from "$lib/app/format";

export type Status = "planned" | "in_progress" | "completed" | "cancelled";
export type Named = { id: string; name: string };
export type Listed = {
  id: string; name: string; kind: string; status: Status; date: string; start_time: string | null; end_time: string | null; location: string | null;
  capacity: number | null; registration: number; version: number; total_cost: number; past_due: number; registered: number; attended: number; policies: number;
  overlaps: Named[];
};
export type Record_ = Row & {
  id: string; name: string; kind: string; status: Status; date: string; start_time: string | null; end_time: string | null; location: string | null; capacity: number | null;
  registration: number; cost_marketing: number; cost_booth: number; cost_giveaway: number; cost_other: number; version: number;
};
export type Attendee = Row & {
  id: string; event_id: string; customer_id: string | null; customer_name: string | null; customer_status: string | null; name: string; email: string | null; phone: string | null;
  role: string; registered: number; registered_on: string | null; attended: number | null; source: string | null; notes: string | null; version: number;
};
export type PolicyLink = Row & {
  id: string; policy_id: string; kind: string; is_primary: number; source: string | null; notes: string | null; plan_name: string; carrier: string; policy_status: string;
  customer_id: string; customer_name: string; primary_event_id: string | null; primary_event: string | null; version: number;
};
export type PolicyChoice = { id: string; plan_name: string; carrier: string; status: string; sale_date: string | null; customer_name: string; here: number; primary_event: string | null;
  do_not_contact: number; permission: string; permission_refused: number; permission_channels: string };
export type Outcome = Row & {
  id: string; attended: number | null; prospects: number | null; leads: number | null; clients: number | null; override_reason: string | null; rating: number | null; notes: string | null;
  follow_up: number; follow_up_notes: string | null; version: number;
};
export type Counts = { registered: number; attended: number; prospects: number; leads: number; clients: number };
export type Money = {
  primary: number; commission: number; started: number; commission_missing: number; commission_undated: number; commission_estimated: number; residual: number; in_force: number; residual_missing: number; residual_undated: number; residual_estimated: number;
};
export type Results = {
  counts: Counts; outcome: Outcome | null; follow_up: (Row & { id: string; due_date: string; state: string }) | null; total_cost: number; money: Money;
  cost_per_person: number | null; cost_per_policy: number | null; commission_per_dollar: number | null;
};
export type Event_ = { record: Record_; attendees: Attendee[]; policies: PolicyLink[]; results: Results; overlaps: Named[]; past_due: boolean };
export type DayEvent = Named & { status: Status; date: string; start_time: string | null; end_time: string | null; overlaps: boolean };
export type Match = { id: string; name: string; email: string | null; phone: string | null; why: ("email" | "name" | "phone")[]; attendee_id: string | null };
export type Preview = { attendees: number; policies: number; outcomes: number; follow_up: number; tasks: number; activities: number; documents: number };

export const events = {
  list: () => call<Listed[]>("event_list"),
  get: (id: string) => call<Event_>("event_get", { id }),
  day: (date: string, start: string | null, end: string | null, except: string | null) => call<DayEvent[]>("event_day", { date, start, end, except }),
  save: (id: string | null, patch: Row, expected: number | null) => call<Receipt>("event_save", { id, patch, expected }),
  preview: (id: string) => call<Preview>("event_delete_preview", { id }),
  remove: (id: string) => call<Receipt>("event_delete", { id }),
  saveAttendee: (event: string, id: string | null, patch: Row, expected: number | null, over = false) =>
    call<Receipt>("attendee_save", { event, id, patch, expected, over }),
  checkIn: (id: string, attended: boolean | null) => call<Receipt>("attendee_check_in", { id, attended }),
  checkInMany: (ids: string[], attended: boolean | null) => call<Receipt>("attendee_check_in_many", { ids, attended }),
  removeAttendee: (id: string) => call<Receipt>("attendee_delete", { id }),
  matches: (id: string) => call<Match[]>("attendee_matches", { id }),
  makeCustomer: (id: string, expected: number, different: boolean) => call<Receipt>("attendee_make_customer", { id, expected, different }),
  policyChoices: (event: string) => call<PolicyChoice[]>("event_policy_choices", { event }),
  savePolicy: (event: string, id: string | null, patch: Row, expected: number | null, take: boolean) =>
    call<Receipt>("event_policy_save", { event, id, patch, expected, take }),
  createPolicy: (event: string, patch: Row, kind: string) => call<Receipt>("event_policy_create", { event, patch, kind }),
  removePolicy: (id: string) => call<Receipt>("event_policy_delete", { id }),
  saveOutcome: (event: string, id: string | null, patch: Row, expected: number | null, due: string | null) =>
    call<Receipt>("event_outcome_save", { event, id, patch, expected, due }),
};

type Options = readonly (readonly [string, string])[];
export const statuses = [["planned", "Planned"], ["in_progress", "In progress"], ["completed", "Completed"], ["cancelled", "Cancelled"]] as const;
export const kinds = [["seminar", "Seminar"], ["workshop", "Workshop"], ["exhibition", "Exhibition"], ["meeting", "Meeting"], ["other", "Other"]] as const;
export const roles = [["prospect", "Prospect"], ["lead", "Lead"], ["client", "Client"], ["referral", "Referral"], ["attendee", "Attendee"], ["other", "Other"]] as const;
export const linkKinds = [["direct", "Sold at the event"], ["follow_up", "Sold in a follow-up"], ["referral", "Referral"]] as const;
export const ratings = [["", "Not rated"], ["1", "1, poor"], ["2", "2, fair"], ["3", "3, good"], ["4", "4, very good"], ["5", "5, excellent"]] as const;
export const costs = [["cost_marketing", "Marketing"], ["cost_booth", "Booth or room"], ["cost_giveaway", "Giveaways"], ["cost_other", "Other"]] as const;
export const named = (options: Options, key: unknown) => options.find(([k]) => k === String(key))?.[1] ?? String(key);
export const statusTone = (s: string) => (({ planned: "info", in_progress: "accent", completed: "good" }) as const)[s as "planned"] ?? "plain";

export function weekday(text: string): string {
  const [y, m, d] = text.split("-").map(Number);
  return new Date(y, m - 1, d).toLocaleDateString(undefined, { weekday: "long" });
}

export function hours(e: { start_time: string | null; end_time: string | null }): string {
  if (!e.start_time) return "";
  return e.end_time ? `${clock(e.start_time)} to ${clock(e.end_time)}` : clock(e.start_time);
}

export function seats(e: { capacity: number | null }, registered: number): string {
  return e.capacity === null ? `${registered} registered, no limit` : `${registered} of ${e.capacity} seats`;
}

/** Days from today, with past days after all future ones. Sorts the soonest event first. */
export function nearness(date: string): number {
  const at = (text: string) => { const [y, m, d] = text.split("-").map(Number); return Date.UTC(y, m - 1, d) / 86_400_000; };
  const days = at(date) - at(todayText());
  return days >= 0 ? days : 1_000_000 - days;
}

/** Turns typed whole numbers and amounts into numbers. Anything else stays text, so Rust names the field. */
export function numbers(patch: Row, whole: readonly string[], amounts: readonly string[] = []): Row {
  const out = { ...patch };
  for (const key of whole) {
    const value = out[key];
    if (typeof value === "string" && /^\d{1,9}$/.test(value.trim())) out[key] = Number(value);
  }
  for (const key of amounts) {
    const value = out[key];
    if (typeof value !== "string") continue;
    const cents = parseMoney(value);
    if (!Number.isNaN(cents)) out[key] = cents;
  }
  return out;
}
