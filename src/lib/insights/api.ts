import { call } from "$lib/app/call";
import type { Inline } from "$lib/ai/copy";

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

/**
 * One finding as the narrator device worded it. Rust checked the finding id and the action, and labels any number the
 * model wrote bare. `button` comes from a local template and is null for `none`.
 */
export type Narrated = { finding_id: string; rank: number; headline: Inline[]; why: Inline[]; action: Action; button: string | null; link: string | null };

/** A week's digest. `narration` is null until the narrator device sends it and it syncs here. */
export type Week = { week: string; findings: Finding[]; narration: Narrated[] | null };
export type Saved = { id: string; title: string; body: string; refs: string; charts: string; created_at: number };
export type Insights = { on: boolean; current: Week | null; earlier: Week[]; saved: Saved[] };
export type Member = { id: string; label: string };

export const insights = {
  /** Builds this week's digest first if it is missing. */
  get: () => call<Insights>("insights_get"),
  set: (on: boolean) => call<void>("insights_set", { on }),
  members: (week: string, finding: string) => call<{ kind: Kind; members: Member[] }>("insights_members", { week, finding }),
  /** Sends this week's narration if this device is the narrator and the assistant is on. True when one was stored. */
  narrate: () => call<boolean>("insights_narrate"),
};
