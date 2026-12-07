// What the assistant sent and spent on this device, as Settings and each answer show it. Rust keeps the
// rows and the spend; this file only words them.
import { here } from "../app/device";

/** One request in "What Nura sent". Amounts are US dollars, times are Unix seconds. */
export type SentRow = {
  id: number;
  at: number;
  destination: string;
  path: string;
  bytes: number;
  requested_model: string | null;
  served_model: string | null;
  provider: string | null;
  generation: string | null;
  status: SentStatus;
  /** A fixed code: why it was blocked or how it failed. */
  code: string | null;
  /** A JSON array of tool names. */
  tools: string;
  suppressed: number;
  /** A JSON object of counts by kind. */
  redactions: string;
  cost: number | null;
  reserve: number;
  retry: boolean;
  conversation: string | null;
  turn: string | null;
  /** Written by another device, such as rows a restored backup brought. */
  other_device: boolean;
  /** "Nothing was sent." or "Nura can't tell whether OpenRouter got this request." */
  delivery: string;
};
export type SentStatus =
  | "prepared"
  | "blocked"
  | "sent"
  | "response_received"
  | "response_discarded"
  | "delivery_unknown"
  | "failed_before_send";
export type Answer = { cost: number; bytes: number; requests: SentRow[] };
export type BudgetStatus = {
  month: string;
  spent: number;
  /** Reserves of calls whose cost isn't known. They count toward the cap. */
  held: number;
  requests: number;
  cap: number;
  reached: boolean;
  /** `YYYY-MM-DD`, the first day of next month. */
  resets_on: string;
};

/** The heading for rows a restored backup brought from another device. */
export const OTHER_DEVICE = "From another device";

const dollars = (n: number) => n.toLocaleString("en-US", { style: "currency", currency: "USD" });

/** A date from Rust's `YYYY-MM-DD`, read in local time so it can't move a day. */
export function dayText(day: string): string {
  const [y, m, d] = day.split("-").map(Number);
  return new Date(y, m - 1, d).toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric" });
}

/** What the composer says at the cap. */
export function capText(cap: number, resetsOn: string): string {
  return `You've reached this month's Nura budget on ${here} (${dollars(cap)}). It resets on ${dayText(resetsOn)}, or you can raise it in Settings.`;
}

/** One answer's cost, such as "$0.002". */
export function costText(cost: number): string {
  if (cost > 0 && cost < 0.01) return `$${cost.toFixed(3)}`;
  return dollars(cost);
}

/** The line under an answer, such as "Sent to OpenRouter · 3.1 KB". The page adds View. */
export function sentLine(bytes: number): string {
  return `Sent to OpenRouter · ${(bytes / 1024).toFixed(1)} KB`;
}
