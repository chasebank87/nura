import { call } from "$lib/app/call";

import type { PLAYBOOKS } from "./playbooks";

export { PLAYBOOKS } from "./playbooks";
export type Playbook = (typeof PLAYBOOKS)[number];
export type Horizon = "this_week" | "next_7_days" | "next_14_days";
export type Channel = "call" | "text" | "email" | "mail";

/** What the review sheet shows. A `pr_` button carries the model's; the Today card uses the defaults. */
export type Spec = { horizon: Horizon; focus: Playbook[]; daily_cap: number | null };
/** One task the plan proposes, named on this device. */
export type Row = { key: string; playbook: Playbook; customer: string | null; title: string; due: string; channel: Channel | null; reason: string };
/** Someone the playbooks matched who gets no task, and why. */
export type Held = { key: string; playbook: Playbook; customer: string | null; name: string; reason: string; can_ask: boolean };
export type Open = { id: string; title: string };
export type Sheet = {
  week: string;
  state: "proposed" | "applied" | "dismissed";
  spec: Spec;
  rows: Row[];
  check_first: Held[];
  left_out: Held[];
  still_open: Open[];
  reminder: string | null;
  first_day: string;
};
export type Card = { show: boolean; count: number };
/** What approval did. Each row left out comes with its key and why. */
export type Applied = { batch: string | null; created: number; left_out: [string, string][] };

const ask = (spec: Spec, asked: string[]) => ({ ask: { spec, asked } });

export const plan = {
  card: () => call<Card>("ai_plan_card"),
  sheet: (spec: Spec, asked: string[] = []) => call<Sheet>("ai_plan_sheet", ask(spec, asked)),
  apply: (spec: Spec, asked: string[], checked: string[]) => call<Applied>("ai_plan_apply", { ...ask(spec, asked), checked }),
  dismiss: () => call<void>("ai_plan_dismiss"),
};
