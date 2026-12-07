// The review sheet for `draft_message` (spec §7.4, §11.2) and Settings › Draft details. Rust fills each draft in on
// this device and lints it; the page shows it, lets the agent edit it and copy it. Nura never sends a draft, and
// nothing here goes to the model. No Svelte, so the tests can check every line.

export type DraftChannel = "email" | "letter" | "call_prep";
export type DraftPurpose = "educational" | "event_invite_educational" | "event_invite_marketing" | "plan_information" | "service" | "follow_up";

/** A lint finding: the rule, the words that caused it and what to do. */
export type Finding = { rule: string; quote: string | null; note: string; citation: string };
export type Draft = {
  customer: string;
  name: string;
  body: string;
  opt_out: string | null;
  disclaimer: string | null;
  marketing: string | null;
  reminders: string[];
  blocks: Finding[];
  flags: Finding[];
};
export type Drafts = { setup: string[]; drafts: Draft[]; contract_year: number };
/** What `ai_draft_render` takes, as the dialog's `file` gives it. `comparison` fills `{compared_plans}`. */
export type DraftRequest = { ids: string[]; channel: DraftChannel; purpose: DraftPurpose; template: string; comparison?: string | null };

export type CountRow = { county_fips: string; county: string; organizations: number; plans: number; represents_all: boolean };
export type Details = { name: string; phone: string; email: string; website: string; counts: CountRow[] };

export const NEVER_SENT = "Nura doesn't send drafts. Copy each one when it's ready.";

const CHANNEL: Record<DraftChannel, [string, string]> = { email: ["An", "email"], letter: ["A", "letter"], call_prep: ["A", "call checklist"] };

/** The dialog's one-line effect for a draft. */
export function draftEffect(channel: DraftChannel, n: number): string {
  const [a, what] = CHANNEL[channel] ?? ["A", "draft"];
  if (!n) return `No one in this list can get this ${what}.`;
  return `${a} ${what} for ${n === 1 ? "1 person" : `${n} people`}, filled in on this device. ${NEVER_SENT}`;
}

/** "Blocked: …" or a flag's line, with the words it is about. */
export function findingLine(f: Finding): string {
  return f.quote ? `“${f.quote}”: ${f.note}` : f.note;
}

/** The flags the agent hasn't dismissed. */
export const openFlags = (d: Draft, dismissed: ReadonlySet<string>) => d.flags.filter((f) => !dismissed.has(flagKey(d, f)));
export const flagKey = (d: Draft, f: Finding) => `${d.customer}:${f.rule}:${f.quote ?? ""}`;

/**
 * Whether a draft can be copied: no block left, and no edit still waiting for the lint. An edit keeps the old
 * findings until Rust checks the new text, so a draft in `checking` can't be copied. Flags never stop it.
 */
export const canCopy = (d: Draft, checking: ReadonlySet<string> = new Set()) => d.blocks.length === 0 && !checking.has(d.customer);

/** The text the agent copies: the draft, the opt-out line and the disclaimer, or call prep's checklist. */
export function draftText(d: Draft): string {
  if (d.reminders.length) {
    return [...d.reminders, ...d.body.split("\n")].filter((l) => l.trim()).map((l) => `- ${l.trim()}`).join("\n");
  }
  return [d.body.trim(), d.opt_out?.trim(), d.disclaimer?.trim()].filter(Boolean).join("\n\n");
}

/** The request the review sheet sends for the dialog's `file`, or null when it isn't one. */
export function draftRequest(file: Record<string, unknown> | null): DraftRequest | null {
  if (!file || !Array.isArray(file.ids) || typeof file.template !== "string") return null;
  const comparison = typeof file.comparison === "string" ? file.comparison : null;
  return { ids: file.ids as string[], channel: file.channel as DraftChannel, purpose: file.purpose as DraftPurpose, template: file.template, comparison };
}

/** Whether Settings' TPMO row is complete enough to save. */
export function countOk(fips: string, organizations: string, plans: string): boolean {
  const whole = (v: string, min: number) => /^\d+$/.test(v.trim()) && Number(v) >= min;
  return /^\d{5}$/.test(fips) && whole(organizations, 1) && whole(plans, 0);
}

/** A county row in Settings: "3 organizations, 12 plans". */
export function countLine(c: CountRow): string {
  const orgs = c.organizations === 1 ? "1 organization" : `${c.organizations} organizations`;
  const plans = c.plans === 1 ? "1 plan" : `${c.plans} plans`;
  return `${orgs}, ${plans}${c.represents_all ? ", every organization" : ""}`;
}
