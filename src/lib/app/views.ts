export type SavedView = { label: string; state: unknown };

/** Text that doesn't read as views gives none, so a list always opens. */
export function parseViews(body: string | null): SavedView[] {
  try {
    const found: unknown = JSON.parse(body ?? "[]");
    return Array.isArray(found) ? found.filter((v) => typeof v?.label === "string" && typeof v?.state === "object" && v.state !== null) : [];
  } catch {
    return [];
  }
}

export const sameView = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

export function addView(views: SavedView[], label: string, state: unknown): SavedView[] {
  const name = label.trim();
  return [...views.filter((v) => v.label.toLowerCase() !== name.toLowerCase()), { label: name, state }];
}
