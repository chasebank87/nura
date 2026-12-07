// What the "Nura's week" card on Today shows. It has no Svelte, so the tests can check every state.
import type { Inline } from "$lib/ai/copy";
import type { Finding, Insights, Narrated, Week } from "./api";

/** The most findings the card shows. The rest are on the Insights page. */
export const MOST = 3;
export const EMPTY = "Nothing stood out this week.";

/** A card line: the narration's headline and why when there is one, else the finding's template text. */
export type CardItem = { id: string; text: string; headline: Inline[] | null; why: Inline[] | null; button: string | null; href: string | null };
export type Card = { state: "hidden" } | { state: "empty" } | { state: "findings"; items: CardItem[]; more: number };

/** Where a finding's one action goes. Comparing plans opens the compare page. Anything else opens the finding's list on Insights. */
export function href(week: string, finding: Finding): string {
  if (finding.actions[0] === "compare_plans" && finding.link) return finding.link;
  return `/insights?${new URLSearchParams({ week, finding: finding.id })}#finding-${finding.id}`;
}

/** A finding in digest order, with its narration when the narrator sent one. */
export type Ranked = { finding: Finding; narrated: Narrated | null };

/** The week's findings: narrated ones in the narrator's rank order, then the rest in their fixed order. */
export function ranked(week: Week): Ranked[] {
  const narrated = [...(week.narration ?? [])].sort((a, b) => a.rank - b.rank);
  const out: Ranked[] = [];
  for (const n of narrated) {
    const finding = week.findings.find((f) => f.id === n.finding_id);
    if (finding && !out.some((r) => r.finding.id === finding.id)) out.push({ finding, narrated: n });
  }
  for (const finding of week.findings) if (!out.some((r) => r.finding.id === finding.id)) out.push({ finding, narrated: null });
  return out;
}

/** Where a narrated finding's action goes. Comparing plans opens the compare page; a list action opens the finding's list. No action writes anything. */
export function narratedHref(week: string, r: Ranked): string | null {
  const n = r.narrated;
  if (!n || !n.button) return null;
  if (n.action === "compare_plans") return n.link;
  if ((n.action === "open_set" || n.action === "create_tasks") && r.finding.set) return `/insights?${new URLSearchParams({ week, finding: r.finding.id })}#finding-${r.finding.id}`;
  return null;
}

/** The card's state. It is hidden only when insights are off. Each item carries template text or the checked narration, never a record's name. */
export function card(data: Insights | undefined): Card {
  if (!data?.on) return { state: "hidden" };
  const week = data.current;
  if (!week || week.findings.length === 0) return { state: "empty" };
  const items = ranked(week).slice(0, MOST).map((r): CardItem => {
    const n = r.narrated;
    if (!n) return { id: r.finding.id, text: r.finding.text, headline: null, why: null, button: r.finding.button, href: href(week.week, r.finding) };
    const h = narratedHref(week.week, r);
    return { id: r.finding.id, text: r.finding.text, headline: n.headline, why: n.why, button: h ? n.button : null, href: h };
  });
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
