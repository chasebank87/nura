// Records the agent opened lately or pinned, kept as two small lists. Pure, so it can be tested without a window.

export const recordKinds = ["customer", "policy", "plan", "event", "task", "document"] as const;
export type RecordKind = (typeof recordKinds)[number];
export type RecordRef = { kind: RecordKind; id: string };
export type Visit = RecordRef & { name: string; at: number };

/** Both lists keep at most this many records. */
export const cap = 20;

export const paths: Record<RecordKind, string> = {
  customer: "/customers/", policy: "/policies/", plan: "/plans/", event: "/events/", task: "/tasks/", document: "/documents/",
};

export const kindNames: Record<RecordKind, string> = {
  customer: "Customer", policy: "Policy", plan: "Plan", event: "Event", task: "Task", document: "Document",
};

const sameRecord = (a: RecordRef, b: RecordRef) => a.kind === b.kind && a.id === b.id;
const isKind = (kind: unknown): kind is RecordKind => recordKinds.includes(kind as RecordKind);

/** The record a page shows, from its address. Only the record's own page counts, not its edit page. */
export function recordAt(path: string): RecordRef | null {
  const [, section, id, more] = path.split("/");
  const kind = recordKinds.find((k) => paths[k] === `/${section}/`);
  if (!kind || !id || more !== undefined || ["new", "import", "merge", "scan", "compare", "copy", "cms", "group"].includes(id)) return null;
  return { kind, id: decodeURIComponent(id) };
}

export const hrefOf = (r: RecordRef) => paths[r.kind] + encodeURIComponent(r.id);

/** A search result as a record, so it can be pinned. Null for a kind that isn't one. */
export const hitRecord = (hit: { kind: string; id: string; title: string }, at: number): Visit | null =>
  isKind(hit.kind) ? { kind: hit.kind, id: hit.id, name: hit.title, at } : null;

/** The valid visits in what storage gave back. Anything that isn't a list gives an empty one, so the palette always opens. */
export function toVisits(found: unknown): Visit[] {
  if (!Array.isArray(found)) return [];
  const valid = found.filter((v): v is Visit => isKind(v?.kind) && typeof v.id === "string" && v.id !== "" && typeof v.name === "string" && typeof v.at === "number");
  return valid.filter((v, i) => valid.findIndex((w) => sameRecord(v, w)) === i).slice(0, cap);
}

/**
 * Puts a visit first. Returns the same list when nothing worth saving changed, so a page that
 * reloads its data while open doesn't write again: the record is already first, with the same name, within a minute.
 */
export function addVisit(list: Visit[], visit: Visit): Visit[] {
  const [first] = list;
  if (first && sameRecord(first, visit) && first.name === visit.name && visit.at - first.at < 60_000) return list;
  return [visit, ...list.filter((v) => !sameRecord(v, visit))].slice(0, cap);
}

/** Changes the name a record is listed with, such as after it was renamed. Same list when nothing changed. */
export function rename(list: Visit[], record: RecordRef, name: string): Visit[] {
  return list.some((v) => sameRecord(v, record) && v.name !== name) ? list.map((v) => (sameRecord(v, record) ? { ...v, name } : v)) : list;
}

export const isPinned = (pins: Visit[], record: RecordRef) => pins.some((p) => sameRecord(p, record));

/** Pins a record at the end of the list, so pins stay in the order they were made. A full list keeps its pins. */
export function pin(pins: Visit[], visit: Visit): Visit[] {
  if (isPinned(pins, visit) || pins.length >= cap) return pins;
  return [...pins, visit];
}

export const removeRecord = (list: Visit[], record: RecordRef): Visit[] => (list.some((v) => sameRecord(v, record)) ? list.filter((v) => !sameRecord(v, record)) : list);

const sameVisit = (a: Visit, b: Visit) => sameRecord(a, b) && a.name === b.name && a.at === b.at;

/**
 * Brings the list on screen up to date with what storage gave back. `before` is what this window last knew was stored.
 * Changes made on screen since then and not saved yet stay: records added, moved or renamed keep their place, and
 * records taken out stay out. Everything else follows storage, so records brought back elsewhere, such as by Undo
 * or Restore, show again and records gone or in Trash leave. `seen` is the stored records this window now accounts for:
 * the ones it shows and the ones it took out. Same `shown` list when nothing changed.
 */
export function catchUp(list: Visit[], before: Visit[], stored: Visit[]): { shown: Visit[]; seen: Visit[] } {
  const removed = before.filter((v) => !isPinned(list, v));
  const edited = (v: Visit) => {
    const prior = before.find((w) => sameRecord(w, v));
    return !prior || !sameVisit(prior, v);
  };
  const next = stored.filter((v) => !isPinned(removed, v) && !list.some((w) => sameRecord(w, v) && edited(w)));
  list.forEach((v, i) => {
    if (edited(v)) next.splice(Math.min(i, next.length), 0, v);
  });
  const capped = next.slice(0, cap);
  const shown = capped.length === list.length && capped.every((v, i) => sameVisit(v, list[i])) ? list : capped;
  return { shown, seen: stored.filter((v) => isPinned(shown, v) || isPinned(removed, v)) };
}

/** How long ago, in words, such as "10 min ago". */
export function ago(at: number, now: number): string {
  const minutes = Math.floor(Math.max(0, now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} hr ago`;
  const days = Math.floor(hours / 24);
  if (days === 1) return "yesterday";
  if (days < 7) return `${days} days ago`;
  const weeks = Math.floor(days / 7);
  if (weeks < 5) return weeks === 1 ? "1 week ago" : `${weeks} weeks ago`;
  return new Date(at).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

/** What a page tells the palette about its record, beyond its kind and id. */
export type Here = RecordRef & { name?: string; customer?: string };

/**
 * Commands for the record on screen, as [title, address]. Each address opens a page that reads its query:
 * activities, tasks and policies take ?customer= and ?event=, plan comparison takes ?customer=,
 * and new documents take ?kind=, ?id= and ?title=.
 */
export function actionsFor(here: Here): [string, string][] {
  const id = encodeURIComponent(here.id);
  const docs = `/documents/new?kind=${here.kind}&id=${id}&title=${encodeURIComponent(here.name ?? kindNames[here.kind])}`;
  switch (here.kind) {
    case "customer":
      return [["Log activity", `/activities/new?customer=${id}`], ["New task", `/tasks/new?customer=${id}`], ["New policy", `/policies/new?customer=${id}`],
        ["Compare plans", `/plans/compare?customer=${id}`], ["Add documents", docs], ["Edit", `/customers/${id}/edit`]];
    case "policy":
      // Activities can't be linked to a policy from the address, so this one starts with the policy's customer.
      return [["Edit", `/policies/${id}/edit`], ...(here.customer ? [["Log activity", `/activities/new?customer=${encodeURIComponent(here.customer)}`] as [string, string]] : []), ["Add documents", docs]];
    case "event":
      return [["Edit", `/events/${id}/edit`], ["Log activity", `/activities/new?event=${id}`], ["New task", `/tasks/new?event=${id}`], ["New policy", `/policies/new?event=${id}`], ["Add documents", docs]];
    case "plan":
      return [["Edit", `/plans/${id}/edit`], ["Add documents", docs]];
    case "task":
      return [["Edit", `/tasks/${id}/edit`], ["Add documents", docs]];
    case "document":
      return [["Edit", `/documents/${id}/edit`]];
  }
}
