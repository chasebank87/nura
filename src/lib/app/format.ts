/** Dates are plain calendar days. They never pass through UTC. */
export function day(text: string | null | undefined, style: "short" | "long" = "short"): string {
  if (!text) return "Not set";
  const [y, m, d] = text.split("-").map(Number);
  return new Date(y, m - 1, d).toLocaleDateString(undefined, {
    year: "numeric",
    month: style === "long" ? "long" : "short",
    day: "numeric",
  });
}

export function todayText(): string {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
}

export function addDays(text: string, days: number): string {
  const [y, m, d] = text.split("-").map(Number);
  const date = new Date(y, m - 1, d + days);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

export function clock(text: string | null | undefined): string {
  if (!text) return "";
  const [h, m] = text.split(":").map(Number);
  return new Date(2000, 0, 1, h, m).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

export function instant(seconds: number | null | undefined): string {
  return seconds ? new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "Unknown";
}

/** Null is unknown, which is different from $0.00. */
export function money(cents: number | null | undefined): string {
  if (cents === null || cents === undefined) return "Unknown";
  return (cents / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });
}

/** Cents as text for a form field. */
export const moneyInput = (cents: number | null | undefined) =>
  cents === null || cents === undefined ? "" : (cents / 100).toFixed(2);

/** Parses form text to cents without floating point. Null when empty, NaN when it isn't an amount. */
export function parseMoney(text: string): number | null {
  const clean = text.replace(/[$,\s]/g, "");
  if (!clean) return null;
  const match = /^(\d{1,9})(?:\.(\d{1,2}))?$/.exec(clean);
  return match ? Number(match[1]) * 100 + Number((match[2] ?? "").padEnd(2, "0")) : NaN;
}

/** Whole years from a birth date to `today`, both YYYY-MM-DD. */
export function age(birth: string | null | undefined, today = todayText()): number | null {
  if (!birth || !/^\d{4}-\d{2}-\d{2}/.test(birth)) return null;
  const years = Number(today.slice(0, 4)) - Number(birth.slice(0, 4));
  return today.slice(5) < birth.slice(5) ? years - 1 : years;
}

export const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

/** Sizes use decimal units, as Finder does. */
export function bytes(n: number): string {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; }
  return `${n.toLocaleString(undefined, { maximumFractionDigits: i > 1 ? 1 : 0 })} ${units[i]}`;
}
