// The plan comparison card (spec §7.6). Rust ranks the plans on this device and writes every line of the card: the
// header, the reasons, the strip and the notes. The page shows them and holds the three buttons. Nothing here goes to
// the model, which only knows that a card was shown. No Svelte, so the tests can check every line.
import type { LogFor } from "../app/shortcuts";
import type { DraftRequest } from "./draft";

export type CardFigure = { key: string; label: string; text: string; source: string; year: number };
export type CardReason = { text: string; sources: string[]; year: number };
export type CardPlan = {
  id: string;
  name: string;
  carrier: string;
  plan_type: string;
  snp: boolean;
  low_performing: boolean;
  figures: CardFigure[];
  reasons: CardReason[];
  change: string[];
};
export type Strip = { preparation: string; soa_on_file: boolean; soa: string; checklist: string[]; checklist_note: string; not_advice: string };
export type LogPrefill = { customer: string; type_id: string; type_name: string; date: string; notes: string };
export type FollowUp = { ids: string[]; channel: DraftRequest["channel"]; purpose: DraftRequest["purpose"]; template: string; comparison: string };
export type CardState = "ranked" | "pick_county" | "no_plans" | "no_data" | "unavailable";
export type County = { fips: string; name: string };
export type Card = {
  id: string;
  conversation: string;
  state: CardState;
  customer: string;
  person: string;
  year: number;
  county: string | null;
  counties: County[];
  header: string;
  criteria: string[];
  include_snp: boolean;
  hidden_snp: number;
  plans: CardPlan[];
  current: string | null;
  health: string;
  health_link: string;
  strip: Strip;
  message: string | null;
  log: LogPrefill | null;
  follow_up: FollowUp | null;
};

export const ASK_NEW = "Ask about plans in a new conversation";
export const DRAFT = "Draft a follow-up";
export const SNP_SWITCH = "Include special needs plans";
export const PICK = "Rank plans";
export const LOW_PERFORMING = "Low-performing";
export const NOT_SENT = "Ranked on this device. Nura didn't send these plans, the county or the client.";
/** The needs-assessment topics that must be checked before the assessment counts as complete (42 CFR 422.2274(c)(12)). */
export const REQUIRED = ["Eligibility", "Providers", "Drugs", "Pharmacy"];

/** "Save to John's record". */
export const saveLabel = (person: string) => (person ? `Save to ${person}'s record` : "Save to the record");

/** "1 special needs plan left out." */
export const hiddenLine = (n: number) => (n <= 0 ? "" : `${n} special needs ${n === 1 ? "plan" : "plans"} left out.`);

/** "Low MOOP, Dental". */
export const criteriaLine = (c: Card) => c.criteria.join(", ");

/** Whether the needs assessment is complete: eligibility, providers, drugs and pharmacy are checked. */
export const assessed = (checked: ReadonlySet<string>) => REQUIRED.every((t) => checked.has(t));

/** The draft "Draft a follow-up" opens: the comparison's own request, as `ai_draft_render` takes it. */
export function followUp(card: Card): DraftRequest | null {
  const f = card.follow_up;
  if (card.state !== "ranked" || !f) return null;
  return { ids: f.ids, channel: f.channel, purpose: f.purpose, template: f.template, comparison: f.comparison };
}

/** Quick Log as "Save to John's record" opens it: the Plan comparison type, today, and Rust's template notes. */
export function quickLog(card: Card): { to: LogFor; given: { type_id: string; type_name: string; date: string; follow_date: string; notes: string; nura: boolean } } | null {
  const l = card.log;
  if (card.state !== "ranked" || !l) return null;
  return {
    to: { customer: l.customer, policy: "", event: "" },
    given: { type_id: l.type_id, type_name: l.type_name, date: l.date, follow_date: "", notes: l.notes, nura: true },
  };
}

/** The figures of a plan, with the year each comes from: "Premium: $0.00 a month". */
export const figureLine = (f: CardFigure) => `${f.label}: ${f.text}`;
