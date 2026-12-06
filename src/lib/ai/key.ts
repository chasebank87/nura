// This device's OpenRouter key, as Settings shows it. The key itself stays in the Keychain: the page sends
// the pasted text to Rust once and gets back only the key's limits.
import { here } from "../app/device";

/** The key's limits from OpenRouter. Amounts are US dollars. A null `limit_reset` means a total limit. */
export type Limits = { limit: number | null; limit_remaining: number | null; limit_reset: string | null; expires_at: string | null };
export type KeyStatus = {
  /** Seconds since 1970. Null when there is no key. */
  saved_at: number | null;
  /** A year has passed since the key was saved. */
  remind: boolean;
  limits: Limits | null;
  /** `no_key`, or why OpenRouter didn't answer. */
  failure: string | null;
};
export type Refusal = "unreadable" | "not_started" | "bad_code" | "bad_key" | "management_key" | "unreachable" | "keychain";
export type Saving = { outcome: "saved"; key: KeyStatus } | { outcome: "refused"; reason: Refusal; failure: string | null };

/** What a request says when this device has no key. */
export const NO_KEY = `There's no OpenRouter key on ${here}. Add one in Settings.`;
export const TOTAL = "Total limit for this key";
export const REMIND = "You saved this key a year ago. Make a new key on openrouter.ai, connect it here, then delete the old one there.";
export const OFF = "Nura won't contact OpenRouter. Your insight cards and conversations stay.";

const refusals: Record<Refusal, string> = {
  unreadable: "That isn't an OpenRouter key or code.",
  not_started: "That code isn't from a sign-in started here. Choose Get a code, then paste the new code.",
  bad_code: "OpenRouter didn't accept that code. A code works once and expires after 10 minutes. Get a new one and try again.",
  bad_key: "OpenRouter didn't accept that key.",
  management_key: "That's a management key, which can make and delete keys. Paste a regular API key instead.",
  unreachable: "Nura couldn't reach OpenRouter.",
  keychain: `Nura couldn't save the key in the Keychain on ${here}.`,
};

/** Why a key wasn't saved, and that nothing changed. */
export const refusalText = (reason: Refusal) => `${refusals[reason] ?? "The key wasn't checked."} Nothing was saved.`;

/** How the key's limit resets. OpenRouter sends null for a limit that never resets. */
export function resetText(reset: string | null): string {
  if (reset === null) return TOTAL;
  return `Resets ${reset}`;
}

const dollars = (n: number) => n.toLocaleString("en-US", { style: "currency", currency: "USD" });

/** The key's spend limit and what's left, in one line. */
export function limitText(limits: Limits): string {
  if (limits.limit === null) return "No spend limit on this key";
  const left = limits.limit_remaining === null ? "" : `, ${dollars(limits.limit_remaining)} left`;
  return `${dollars(limits.limit)} limit${left}. ${resetText(limits.limit_reset)}`;
}

/** When the key stops working. */
export function expiryText(expires: string | null): string {
  if (expires === null) return "Doesn't expire";
  const at = new Date(expires);
  if (Number.isNaN(at.getTime())) return "Doesn't expire";
  return `Expires ${at.toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric" })}`;
}

/** What the status line says when OpenRouter couldn't tell Nura about the key. */
export function statusFailureText(failure: string): string {
  if (failure === "no_key") return NO_KEY;
  if (failure === "bad_key") return "This key no longer works. Add a new one in Settings.";
  return "Nura couldn't reach OpenRouter to check this key.";
}
