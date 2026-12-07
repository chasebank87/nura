// What the "Nura's week" card on Today shows. It has no Svelte, so the tests can check every state.
import type { Finding, Insights } from "./api";

/** The most findings the card shows. The rest are on the Insights page. */
export const MOST = 3;
export const EMPTY = "Nothing stood out this week.";

export type CardItem = { id: string; text: string; button: string; href: string };
export type Card = { state: "hidden" } | { state: "empty" } | { state: "findings"; items: CardItem[]; more: number };

/** Where a finding's one action goes. Comparing plans opens the compare page. Anything else opens the finding's list on Insights. */
export function href(week: string, finding: Finding): string {
  if (finding.actions[0] === "compare_plans" && finding.link) return finding.link;
  return `/insights?${new URLSearchParams({ week, finding: finding.id })}#finding-${finding.id}`;
}

/** The card's state. It is hidden only when insights are off. Each item carries only template text, never a record's name. */
export function card(data: Insights | undefined): Card {
  if (!data?.on) return { state: "hidden" };
  const week = data.current;
  if (!week || week.findings.length === 0) return { state: "empty" };
  const items = week.findings.slice(0, MOST).map((f) => ({ id: f.id, text: f.text, button: f.button, href: href(week.week, f) }));
  return { state: "findings", items, more: week.findings.length - items.length };
}

/** "2026-W49" as "Week 49, 2026". */
export function weekName(week: string): string {
  const [year, number] = week.split("-W");
  return number ? `Week ${Number(number)}, ${year}` : week;
}

/** A saved insight pinned to the Today card: its plain-text title and where it is on the Insights page. */
export type Pinned = { id: string; title: string; href: string };

/** The newest saved insights, at most `MOST`. They show whether or not weekly insights are on. */
export function pinned(data: Insights | undefined): Pinned[] {
  return (data?.saved ?? []).slice(0, MOST).map((s) => ({ id: s.id, title: s.title, href: `/insights#saved-${s.id}` }));
}

const KINDS: Record<string, string> = {
  ch: "a chart",
  s: "a list",
  pl: "a plan",
  pt: "a plan type",
  at: "an activity type",
  ca: "a carrier",
  e: "an event",
  vn: "a venue",
  src: "a source",
};

/** A saved insight's refs as chips. Outside the chat a handle shows only as its kind (`tools.md` §3.4 rule 5). */
export function refLabels(refs: string): string[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(refs);
  } catch {
    return [];
  }
  if (!Array.isArray(parsed)) return [];
  return parsed.map((r) => KINDS[String((r as { kind?: unknown })?.kind)] ?? "a record");
}
