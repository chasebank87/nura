// Who turns 65 soon (they become eligible for Medicare) and whose birthday is coming. Pure, so it can be tested.

export type Born = { id: string; name: string; birth_date: string | null };
export type Upcoming = { id: string; name: string; on: string; age: number; days: number };

const parse = (iso: string): [number, number, number] | null => {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null;
};
const iso = (y: number, m: number, d: number) => `${y}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
const daysBetween = (from: string, to: string) => Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);

/** The next birthday on or after `today`. 29 February falls on 1 March in other years. */
export function nextBirthday(birth: string, today: string): { on: string; age: number } | null {
  const b = parse(birth);
  const t = parse(today);
  if (!b || !t) return null;
  for (const year of [t[0], t[0] + 1]) {
    const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
    const [m, d] = b[1] === 2 && b[2] === 29 && !leap ? [3, 1] : [b[1], b[2]];
    const on = iso(year, m, d);
    if (on >= today) return { on, age: year - b[0] };
  }
  return null;
}

/** Birthdays within `days` days, soonest first. */
export function birthdays(people: Born[], today: string, days: number): Upcoming[] {
  return people
    .flatMap((p) => {
      const next = p.birth_date ? nextBirthday(p.birth_date, today) : null;
      if (!next) return [];
      const left = daysBetween(today, next.on);
      return left <= days ? [{ id: p.id, name: p.name, on: next.on, age: next.age, days: left }] : [];
    })
    .sort((a, b) => a.days - b.days || a.name.localeCompare(b.name));
}

/** People whose 65th birthday is within `days` days. */
export const turning65 = (people: Born[], today: string, days: number) => birthdays(people, today, days).filter((p) => p.age === 65);
