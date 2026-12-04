import { addDays } from "$lib/app/format";

export type Pick = { label: string; day: string };

const parts = (text: string) => text.split("-").map(Number);
const weekday = (text: string) => { const [y, m, d] = parts(text); return new Date(y, m - 1, d).getDay(); };

/** Quick days to move a task to, counted from the user's local today. Each day shows once. */
export function picks(today: string): Pick[] {
  // Monday is 1. From a Monday, the next one is a week away.
  const toMonday = (8 - weekday(today)) % 7 || 7;
  const all = [
    { label: "Tomorrow", day: addDays(today, 1) },
    { label: "In 2 days", day: addDays(today, 2) },
    { label: "Next Monday", day: addDays(today, toMonday) },
    { label: "Next week", day: addDays(today, 7) },
  ];
  // Two picks for the same day would both look pressed. The first name wins.
  return all.filter((p, i) => all.findIndex((q) => q.day === p.day) === i);
}

/** A day with its weekday, like "Thu, Dec 10". The year shows only when it isn't this year's. */
export function dayName(text: string, today: string, locale?: string): string {
  const [y, m, d] = parts(text);
  const options: Intl.DateTimeFormatOptions = { weekday: "short", month: "short", day: "numeric" };
  if (String(y) !== today.slice(0, 4)) options.year = "numeric";
  return new Date(y, m - 1, d).toLocaleDateString(locale, options);
}

/** A calendar day as YYYY-MM-DD that exists. */
export const isDay = (text: string) => /^\d{4}-\d{2}-\d{2}$/.test(text) && addDays(text, 0) === text;

/** The words on the button that applies a move. */
export const moveAction = (count: number, name: string) => (count === 1 ? `Move to ${name}` : `Move ${count.toLocaleString()} tasks to ${name}`);
