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
