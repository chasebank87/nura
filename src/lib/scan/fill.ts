// Words for "Fill in missing info". Pure, so scripts/fill.test.ts can check them.
import { day, plural } from "../app/format";
import type { Candidate, Diff, Entry, Fill, FillDetail, Plan } from "./api";

type Summary = Plan["summary"];

const names: Record<string, string> = {
  zip: "ZIP", county_fips: "County", address: "Address", phone: "Phone", email: "Email", birth_date: "Birth date", member_id: "Member ID",
  join_date: "Join date", current_coverage: "Current coverage", notes: "Notes", name: "Name",
};

/** A customer field as the user reads it. */
export const fieldName = (field: string) => names[field] ?? field;

/** "Nura can fill 42 customers." */
export function headline(s: Summary): string {
  if (s.customers) return `Nura can fill ${plural(s.customers, "customer")}.`;
  if (s.questions + s.checks + s.changed) return "Nothing is ready to fill yet.";
  return "Nothing to fill.";
}

/** "ZIP for 40, County for 31, Phone for 3." */
export function fieldLine(byField: [string, number][]): string {
  if (!byField.length) return "";
  return `${byField.map(([field, n]) => `${fieldName(field)} for ${n.toLocaleString()}`).join(", ")}.`;
}

export type Open = { key: "questions" | "checks" | "changed"; text: string };

/** What still needs the user, as chips that lead to their part of the page. */
export function openItems(s: Summary): Open[] {
  const out: Open[] = [];
  if (s.questions) out.push({ key: "questions", text: plural(s.questions, "question") });
  if (s.checks) out.push({ key: "checks", text: plural(s.checks, "value to check", "values to check") });
  if (s.changed) out.push({ key: "changed", text: `${s.changed.toLocaleString()} changed` });
  return out;
}

/** "12 rows skipped: 10 aren't in Nura, 2 have no name Nura could read." Empty when none were. */
export function skippedLine(s: Summary): string {
  const { not_in_nura: missing, no_name: nameless, by_you: you } = s.skipped;
  const total = missing + nameless + you;
  if (!total) return "";
  const parts = [
    missing ? `${missing.toLocaleString()} ${missing === 1 ? "isn't" : "aren't"} in Nura` : "",
    nameless ? `${nameless.toLocaleString()} ${nameless === 1 ? "has" : "have"} no name Nura could read` : "",
    you ? `${you.toLocaleString()} skipped by you` : "",
  ].filter(Boolean);
  return `${plural(total, "row")} skipped: ${parts.join(", ")}.`;
}

/** "3 printed lines couldn't be read." */
export const unreadLine = (n: number) => (n ? `${plural(n, "printed line")} couldn't be read.` : "");

const details: Record<FillDetail, string> = { birth_date: "birth date", phone: "phone", street: "street", zip: "ZIP", medicare_id: "Medicare ID", member_id: "member ID" };

/** "Same ZIP and phone. Birth date differs." or "Only the name matches." */
export function candidateLine(c: Candidate): string {
  const list = (all: string[]) => (all.length < 2 ? all.join("") : `${all.slice(0, -1).join(", ")} and ${all.at(-1)}`);
  const agree = c.agree.map((d) => details[d]);
  const hints = c.hints.map((h) => (h === "email" ? "email" : "member ID"));
  const parts: string[] = [];
  if (agree.length) parts.push(`Same ${list(agree)}.`);
  if (hints.length) parts.push(`Same ${list(hints)}.`);
  if (c.fit === "near") parts.push("Suffix differs.");
  if (c.fit === "middle") parts.push("Middle name differs.");
  for (const d of c.differ) parts.push(`${details[d][0].toUpperCase()}${details[d].slice(1)} differs.`);
  if (!agree.length && !hints.length && c.fit === "same" && !c.differ.length) parts.push("Only the name matches.");
  return parts.join(" ");
}

/** What a screen reader says for one candidate of a question. */
export function questionLabel(entry: Entry, c: Candidate): string {
  const agree = c.agree.map((d) => `same ${details[d]}`).join(", ");
  return `Is this the same person? ${title(entry.paper_name)} on paper. ${c.name} in Nura${agree ? `, ${agree}` : ""}.`;
}

/** Names on printed lists are often in capitals. */
export function title(name: string): string {
  if (name !== name.toUpperCase()) return name;
  return name.toLowerCase().replace(/(^|[\s'-])(\p{L})/gu, (_, start: string, letter: string) => start + letter.toUpperCase());
}

/** A value as the user reads it: a birth date in words. */
const shown = (field: string, value: string) => (field.endsWith("_date") && /^\d{4}-\d{2}-\d{2}$/.test(value) ? day(value, "long") : value);

/** "ZIP 45040, from the address" or "Warren County, OH, from the ZIP". */
export function fillLine(f: Fill): string {
  const raw = f.value ?? f.printed;
  const from = f.from === "address" ? ", from the address" : f.from === "zip" ? ", from the ZIP" : "";
  // The county's name says County already.
  if (f.field === "county_fips" && f.shown) return `${f.shown}${from}`;
  return `${fieldName(f.field)} ${f.value ? shown(f.field, f.value) : raw}${from}`;
}

/** "Phone (555) 555-0199, replaces (555) 555-0107": a value the user chose to take from paper. */
export const replaceLine = (d: Diff) => `${fieldName(d.field)} ${shown(d.field, d.paper)}, replaces ${shown(d.field, d.now)}`;

/** What Nura has for a candidate, beside the paper: "Born April 12, 1958 · (555) 555-0107 · 9 Oak Ave". */
export function nuraLine(c: Candidate): string {
  return c.values.map(([field, value]) => (field === "birth_date" ? `Born ${shown(field, value)}` : field === "zip" ? `ZIP ${value}` : value)).join(" · ");
}

/** Values the ready list replaces because the user chose the paper's. */
export const replaced = (plan: Plan) => plan.entries.filter((e) => e.kind === "ready").reduce((n, e) => n + e.differences.filter((d) => d.used).length, 0);

/** What the confirm dialog says changes. */
export function applyDetail(replacing: number): string {
  const undo = "You can undo this until Nura locks.";
  if (!replacing) return `Only empty fields change. ${undo}`;
  return `Empty fields are filled, and ${plural(replacing, "value")} you chose from paper ${replacing === 1 ? "replaces" : "replace"} what Nura has. ${undo}`;
}

/** "Phone. In Nura: (555) 010-0100. On paper: (555) 555-0142" */
export const differLine = (d: Diff) => `${fieldName(d.field)}. In Nura: ${d.now}. On paper: ${d.paper}`;

/** The differences and choices between rows that a printed row takes from paper now. */
export function usedOf(plan: Plan, row: string): string[] {
  const out = new Set<string>();
  for (const e of plan.entries) {
    for (const d of e.differences) if (d.row === row && d.used) out.add(d.field);
    for (const c of e.conflicts) if (c.chosen === row) out.add(c.field);
  }
  return [...out];
}

/** The fields a toggle leaves: one more, or one less. */
export const toggled = (used: string[], field: string) => (used.includes(field) ? used.filter((f) => f !== field) : [...used, field]);

/** Entries that the review shows in each part, in the order of the page. */
export function parts(plan: Plan) {
  const of = (...kinds: Entry["kind"][]) => plan.entries.filter((e) => kinds.includes(e.kind));
  return {
    questions: of("question"),
    checks: plan.entries.filter((e) => (e.kind === "ready" || e.kind === "check") && e.fills.some((f) => !ready(f))),
    changed: of("changed", "gone"),
    ready: of("ready"),
    nothing: of("nothing"),
    skipped: of("skipped"),
  };
}

/** A value that fills without another look. */
export const ready = (f: Fill) => f.value !== null && (f.marks.length === 0 || f.settled);

/** The field the user answers for a value to check: a ZIP from the address is checked as the address. */
export const checkedAs = (f: Fill) => (f.from === "address" ? "address" : f.field);

/** One line for a customer in the list: "ZIP 45040 · Warren County". Paper values the user chose show too. */
export function rowLine(e: Entry): string {
  const fills = e.fills.filter(ready).map((f) => (f.field === "county_fips" && f.shown ? f.shown.replace(/, [A-Z]{2}$/, "") : `${fieldName(f.field)} ${f.value ? shown(f.field, f.value) : f.printed}`));
  const used = e.differences.filter((d) => d.used).map((d) => `${fieldName(d.field)} from paper`);
  return [...fills, ...used].join(" · ");
}

/** What a row in the list needs a look at, or "" when nothing: "Choose a ZIP · 1 value to check · 2 values differ". */
export function lookLine(e: Entry): string {
  const choose = e.conflicts.filter((c) => !c.chosen).map((c) => `Choose a ${fieldName(c.field)}`);
  const check = e.fills.filter((f) => !ready(f)).length;
  const differ = e.differences.filter((d) => !d.used).length;
  return [...choose, check ? plural(check, "value to check", "values to check") : "", differ ? plural(differ, "value differs", "values differ") : ""].filter(Boolean).join(" · ");
}

export type View = "cards" | "list";

/** The list reads better than cards when more than this many customers are ready. */
export const LIST_FROM = 8;

/** The view on screen: the one chosen on this device, or the list for a long review. */
export function viewOf(kept: string | null, ready: number): View {
  if (kept === "cards" || kept === "list") return kept;
  return ready > LIST_FROM ? "list" : "cards";
}

/** What the list's checkboxes add up to. `off` holds the ready entries the user unticked. `steps` skip them, every
 * row of each person, in one call. `customers` is what "Fill N customers" says, and `replacing` the paper values
 * those customers take over Nura's. */
export function picked(plan: Plan, off: ReadonlySet<string>) {
  const readyOnes = plan.entries.filter((e) => e.kind === "ready");
  const skipped = readyOnes.filter((e) => off.has(e.id));
  const kept = readyOnes.filter((e) => !off.has(e.id));
  const gone = new Set(skipped.map((e) => e.customer?.id).filter(Boolean));
  for (const e of kept) gone.delete(e.customer?.id);
  return {
    customers: Math.max(0, plan.summary.customers - gone.size),
    replacing: kept.reduce((n, e) => n + e.differences.filter((d) => d.used).length, 0),
    steps: skipped.flatMap((e) => [e.id, ...e.rows].map((id) => ({ id, target: null, state: "skipped" as const }))),
  };
}
