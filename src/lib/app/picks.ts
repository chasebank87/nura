// How every list selects rows: a click on a box turns one row on or off, Shift with it does the same to every
// row between it and the last one clicked, and ⌘ or Ctrl on a row selects it instead of opening it.

export type Mods = { shiftKey?: boolean; metaKey?: boolean; ctrlKey?: boolean };
export type Picked = { selected: string[]; anchor: string | null };

/**
 * The selection after a click on row `id`. `order` is every row as the list shows it, and `anchor` is the
 * row clicked before. With Shift, every row from the anchor to `id` takes the state that `id` gets.
 */
export function pick(selected: readonly string[], id: string, order: readonly string[], anchor: string | null, mods: Mods = {}): Picked {
  const on = !selected.includes(id);
  const from = anchor === null ? -1 : order.indexOf(anchor);
  const to = order.indexOf(id);
  if (mods.shiftKey && from !== -1 && to !== -1) {
    const range = order.slice(Math.min(from, to), Math.max(from, to) + 1);
    return { selected: set(selected, range, on), anchor: id };
  }
  return { selected: set(selected, [id], on), anchor: id };
}

/** Turns `ids` on or off and keeps the rest as they were. */
export function set(selected: readonly string[], ids: readonly string[], on: boolean): string[] {
  if (!on) {
    const off = new Set(ids);
    return selected.filter((s) => !off.has(s));
  }
  const have = new Set(selected);
  return [...selected, ...ids.filter((id) => !have.has(id) && have.add(id))];
}

/** True when a click on a row should select it rather than open it. */
export const selects = (mods: Mods) => !!(mods.shiftKey || mods.metaKey || mods.ctrlKey);

/**
 * True when a click anywhere on a row should select the row. A click on the row's own box, or on another
 * control in it, is left to that control, or a Shift-click on the box would count twice.
 */
export function rowSelects(event: MouseEvent): boolean {
  const target = event.target as Element | null;
  return selects(event) && !target?.closest?.("input, button, select, textarea, label");
}

/** What a key does to a selection, when focus isn't in a text field: Escape clears it and ⌘A or Ctrl-A selects all. */
export function keyAction(event: KeyboardEvent): "clear" | "all" | null {
  // An open menu that took Escape for itself has already used it.
  if (event.defaultPrevented) return null;
  const target = event.target as HTMLElement | null;
  const typing = !!target?.closest?.("input:not([type=checkbox]), textarea, select, [contenteditable=true]");
  if (typing) return null;
  if (event.key === "Escape") return "clear";
  if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "a") return "all";
  return null;
}
