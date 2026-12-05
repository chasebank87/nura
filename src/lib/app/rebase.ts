export type Values = Record<string, string | boolean>;

/** A field that the user and a later save elsewhere both changed, to different values. */
export type Clash = { field: string; mine: string | boolean; theirs: string | boolean };

/**
 * After a save lost a race, starts the form again from the latest saved values. A field the user changed
 * keeps their typing. A field they didn't change takes the newer value. A field both sides changed to
 * different values is a clash for the user to settle. The patch from the result sends only the user's fields.
 */
export function rebase(original: Values, values: Values, latest: Values): { original: Values; values: Values; clashes: Clash[] } {
  const next = { ...values };
  const clashes: Clash[] = [];
  for (const field of Object.keys(values)) {
    if (!(field in latest)) continue;
    const mine = values[field] !== original[field];
    const theirs = latest[field] !== original[field];
    if (!mine) next[field] = latest[field];
    else if (theirs && latest[field] !== values[field]) clashes.push({ field, mine: values[field], theirs: latest[field] });
  }
  return { original: { ...original, ...latest }, values: next, clashes };
}

/** A value as the clash notice shows it: short, and "blank" for nothing. */
export function shown(value: string | boolean, options?: readonly (readonly [string, string])[]): string {
  if (typeof value === "boolean") return value ? "on" : "off";
  const text = options?.find(([v]) => v === value)?.[1] ?? value;
  if (text.trim() === "") return "blank";
  return text.length > 60 ? `${text.slice(0, 57).trimEnd()}...` : text;
}
