import { call, type Receipt, type Row } from "$lib/app/call";

export type Type = { id: string; name: string; description: string | null; icon: string; color: string; active: number; version: number; used: number };
export type Activity = {
  id: string; type_id: string; date: string; time: string | null; notes: string; customer_id: string | null; event_id: string | null; policy_id: string | null;
  version: number; type_name: string; icon: string; color: string; customer: string | null; event: string | null; policy: string | null;
};
export type Sort = "date" | "type" | "customer" | "event" | "notes";
export type Search = { text: string; type_id: string | null; customer_id: string | null; oldest_first: boolean; sort: Sort; limit: number };
export type Found = { rows: Activity[]; total: number; types: { id: string; name: string; count: number }[]; all: number };

export const activities = {
  list: (search: Search) => call<Found>("activity_list", { search }),
  get: (id: string) => call<Activity>("activity_get", { id }),
  /** `nura` marks an activity Nura prefilled, such as a plan comparison: one "Nura" step, which makes its type if needed. */
  save: (id: string | null, patch: Row, expected: number | null, followUp: Row | null = null, nura = false) =>
    call<Receipt>("activity_save", { id, patch, expected, followUp, nura }),
  remove: (id: string) => call<Receipt>("activity_delete", { id }),
  followUps: (id: string) => call<{ id: string; title: string; due_date: string; due_time: string | null; state: string }[]>("activity_follow_ups", { id }),
};

export const types = {
  list: () => call<Type[]>("activity_type_list"),
  save: (id: string | null, patch: Row, expected: number | null) => call<Receipt>("activity_type_save", { id, patch, expected }),
  setActive: (id: string, active: boolean) => call<Receipt>("activity_type_active", { id, active }),
  remove: (id: string) => call<Receipt>("activity_type_delete", { id }),
};

export const icons = [["phone", "Phone"], ["mail", "Mail"], ["users", "People"], ["calendar", "Calendar"], ["repeat", "Repeat"], ["message", "Message"], ["video", "Video"], ["home", "Home"], ["file", "Page"], ["star", "Star"]] as const;
export const colors = [["blue", "Blue"], ["teal", "Teal"], ["mauve", "Mauve"], ["yellow", "Yellow"], ["pink", "Pink"], ["green", "Green"], ["peach", "Peach"], ["red", "Red"]] as const;
