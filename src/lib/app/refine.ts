// More filters for a list: each field narrows the rows by one value. Pure, so bun can test it.

export type Kind = "select" | "text-prefix" | "number-range" | "date-range" | "yes-no";
/** A select may give several values for one row, such as the plan types a customer is interested in. */
export type Value = string | number | boolean | null | undefined | string[];
export type Field<T> = {
  key: string; label: string; kind: Kind; value: (row: T) => Value;
  /** A select option in words. */
  name?: (value: string) => string;
  /** The option for rows without a value, such as "No county". Without it they can't be picked. */
  none?: string;
};
/** What the user chose, by field key. A range keeps its ends at `key.from` and `key.to`. Empty means any. */
export type Chosen = Record<string, string>;
export type Option = { value: string; text: string; count: number };

/** The select value for rows with no value. */
export const NONE = "(none)";

const ends = (key: string) => [`${key}.from`, `${key}.to`] as const;

/** The parts of `chosen` that a field reads. */
export function keysOf<T>(field: Field<T>): string[] {
  return field.kind === "number-range" || field.kind === "date-range" ? [...ends(field.key)] : [field.key];
}

/** Only the set values of known fields, in field order, so the same choice always reads the same. */
export function tidy<T>(fields: Field<T>[], chosen: Chosen): Chosen {
  const out: Chosen = {};
  for (const key of fields.flatMap(keysOf)) {
    const value = chosen[key]?.trim();
    if (value) out[key] = value;
  }
  return out;
}

export const isSet = <T>(field: Field<T>, chosen: Chosen) => keysOf(field).some((k) => !!chosen[k]?.trim());
export const active = <T>(fields: Field<T>[], chosen: Chosen) => fields.filter((f) => isSet(f, chosen)).length;

/** A number the user typed, or null when it's empty or not a number. */
export function number(text: string | undefined): number | null {
  const clean = text?.trim();
  if (!clean) return null;
  const n = Number(clean);
  return Number.isFinite(n) ? n : null;
}

const empty = (v: Value) => v === null || v === undefined || v === "" || (Array.isArray(v) && v.length === 0);

export function matches<T>(field: Field<T>, chosen: Chosen, row: T): boolean {
  if (!isSet(field, chosen)) return true;
  const v = field.value(row);
  switch (field.kind) {
    case "select": {
      const want = chosen[field.key].trim();
      if (want === NONE) return empty(v);
      return Array.isArray(v) ? v.includes(want) : !empty(v) && String(v) === want;
    }
    case "text-prefix":
      return !empty(v) && String(v).trim().toLowerCase().startsWith(chosen[field.key].trim().toLowerCase());
    case "yes-no":
      return chosen[field.key] === "yes" ? !empty(v) && v !== false && v !== 0 : empty(v) || v === false || v === 0;
    case "number-range": {
      const [from, to] = ends(field.key).map((k) => number(chosen[k]));
      // A bound that isn't a number doesn't limit the list.
      if (from === null && to === null) return true;
      const n = typeof v === "number" ? v : number(typeof v === "string" ? v : undefined);
      return n !== null && (from === null || n >= from) && (to === null || n <= to);
    }
    case "date-range": {
      const [from, to] = ends(field.key).map((k) => chosen[k]?.trim() ?? "");
      if (typeof v !== "string" || !v) return false;
      const d = v.slice(0, 10);
      return (!from || d >= from) && (!to || d <= to);
    }
  }
}

/** The rows that every field lets through. */
export function refine<T>(rows: T[], fields: Field<T>[], chosen: Chosen): T[] {
  const on = fields.filter((f) => isSet(f, chosen));
  return on.length ? rows.filter((r) => on.every((f) => matches(f, chosen, r))) : rows;
}

/**
 * The choices of a select, from the values in the rows that the other fields let through, with counts.
 * Sorted by name, with the no-value choice last. What is chosen stays a choice even when no row has it.
 */
export function options<T>(field: Field<T>, fields: Field<T>[], chosen: Chosen, rows: T[]): Option[] {
  const others = refine(rows, fields.filter((f) => f.key !== field.key), chosen);
  const counts = new Map<string, number>();
  let none = 0;
  for (const row of others) {
    const v = field.value(row);
    if (empty(v)) none++;
    for (const one of new Set(Array.isArray(v) ? v : empty(v) ? [] : [String(v)])) counts.set(one, (counts.get(one) ?? 0) + 1);
  }
  const want = chosen[field.key]?.trim();
  if (want && want !== NONE && !counts.has(want)) counts.set(want, 0);
  const name = field.name ?? ((v: string) => v);
  const list = [...counts].map(([value, count]) => ({ value, text: name(value), count }))
    .sort((a, b) => a.text.localeCompare(b.text, undefined, { numeric: true }));
  if (field.none && (none > 0 || want === NONE)) list.push({ value: NONE, text: field.none, count: none });
  return list;
}
