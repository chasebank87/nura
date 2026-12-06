import { call } from "$lib/app/call";

/** What a finding lets the user do. Rust lists the ones each detector allows, the first being its button. */
export type Action = "open_set" | "compare_plans" | "open_source" | "open_calendar" | "create_tasks" | "none";
export type Kind = "customer" | "policy" | "task" | "event";
export type Bar = { label: string; value: number };
export type Chart = { title: string; bars: Bar[] };

/** One finding of the weekly digest. `text` and `button` come from local templates and never hold a customer's name. */
export type Finding = {
  id: string;
  detector: string;
  score: number;
  text: string;
  figures: Record<string, number>;
  chart: Chart | null;
  set: { kind: Kind; ids: string[] } | null;
  actions: Action[];
  button: string;
  link: string | null;
};

export type Week = { week: string; findings: Finding[] };
export type Saved = { id: string; title: string; body: string; refs: string; charts: string; created_at: number };
export type Insights = { on: boolean; current: Week | null; earlier: Week[]; saved: Saved[] };
export type Member = { id: string; label: string };

export const insights = {
  /** Builds this week's digest first if it is missing. */
  get: () => call<Insights>("insights_get"),
  set: (on: boolean) => call<void>("insights_set", { on }),
  members: (week: string, finding: string) => call<{ kind: Kind; members: Member[] }>("insights_members", { week, finding }),
};
