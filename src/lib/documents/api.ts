import { asError, call, explain, type Receipt, type Row } from "$lib/app/call";
import { bytes } from "$lib/app/format";

export type Kind = "customer" | "plan" | "policy" | "event" | "task" | "activity";
export type Target = { kind: Kind; id: string; title: string; detail: string };
export type Linked = { id: string; kind: Kind; record_id: string; title: string };
export type Listed = {
  id: string; name: string; category: string; description: string | null; folder_id: string | null; current_version_id: string;
  version: number; created_at: number; size: number; mime: string; added_at: number; versions: number; links: Linked[];
  /** "cloud" when another device added the file and this one hasn't downloaded it. */
  local: "here" | "cloud";
};
export type Version = { id: string; size: number; mime: string; added_at: number; local: "here" | "cloud" };
/** Where a file another device added stands on this one. */
export type Download = { state: "here" | "cloud" | "downloading" | "waiting" | "missing"; done: number; total: number };
export type Document = { record: Listed; versions: Version[] };
export type Folder = { id: string; name: string; parent_id: string | null; version: number; documents: number };
export type Picked = { token: string; name: string };
export type Prepared = { state: "ready" | "too_large" | "unreadable" | "failed"; size: number | null; same: { id: string | null; name: string } | null };
export type ExportPlan = { token: string; folder: string; files: number; clashes: string[] };
export type Exported = { done: number; failed: [string, { code: string }][] };

export const documents = {
  list: () => call<Listed[]>("document_list"),
  get: (id: string) => call<Document>("document_get", { id }),
  save: (id: string, patch: Row, expected: number) => call<Receipt>("document_save", { id, patch, expected }),
  bulk: (ids: string[], patch: Row) => call<Receipt>("document_bulk", { ids, patch }),
  remove: (ids: string[]) => call<Receipt>("document_delete", { ids }),
  link: (ids: string[], to: { kind: Kind; id: string }) => call<Receipt>("document_link", { ids, to }),
  unlink: (link: string) => call<Receipt>("document_unlink", { link }),
  targets: (text: string) => call<Target[]>("document_targets", { text }),
  useVersion: (id: string, version: string, expected: number) => call<Receipt>("document_use_version", { id, version, expected }),
  pick: (many: boolean) => call<Picked[]>("document_pick", { many }),
  dropped: () => call<Picked[]>("document_dropped"),
  /** iPhone and iPad: scans paper with the document camera into one PDF. Empty when cancelled. */
  camera: () => call<Picked[]>("document_camera"),
  prepare: (token: string) => call<Prepared>("document_prepare", { token }),
  discard: (tokens: string[]) => call<void>("document_discard", { tokens }),
  add: (files: { token: string; patch: Row; keep: boolean }[], links: { kind: Kind; id: string }[]) => call<Receipt>("document_add", { files, links }),
  replace: (id: string, token: string, expected: number) => call<Receipt>("document_replace", { id, token, expected }),
  read: (version: string) => call<ArrayBuffer>("document_read", { version }),
  download: (version: string) => call<Download>("document_download", { version }),
  downloadState: (version: string) => call<Download>("document_download_state", { version }),
  chooseExport: (ids: string[], version: string | null) => call<ExportPlan | null>("document_export_choose", { ids, version }),
  runExport: (token: string, clash: "refuse" | "rename" | "replace") => call<Exported>("document_export_run", { token, clash }),
};

export const folders = {
  list: () => call<Folder[]>("folder_list"),
  save: (id: string | null, patch: Row, expected: number | null) => call<Receipt>("folder_save", { id, patch, expected }),
  preview: (id: string) => call<{ inside: number; folders: number; documents: number }>("folder_delete_preview", { id }),
  remove: (id: string, contents: "up" | "trash") => call<Receipt>("folder_delete", { id, contents }),
};

export const kinds: Record<Kind, { one: string; many: string; path: string }> = {
  customer: { one: "Customer", many: "Customers", path: "/customers/" },
  plan: { one: "Plan", many: "Plans", path: "/plans/" },
  policy: { one: "Policy", many: "Policies", path: "/policies/" },
  event: { one: "Event", many: "Events", path: "/events/" },
  task: { one: "Task", many: "Tasks", path: "/tasks/" },
  activity: { one: "Activity", many: "Activities", path: "/activities/" },
};

const suggested = ["general", "application", "contract", "identification", "medical", "financial", "correspondence", "marketing", "policy", "claim", "receipt"];

/** Suggestions first, then the user's own. A category is whatever the user types. */
export function categories(list: Listed[]): string[] {
  const seen = new Map(suggested.map((c) => [c.toLowerCase(), c]));
  for (const d of list) seen.set(d.category.toLowerCase(), d.category);
  return [...seen.values()].sort((a, b) => a.localeCompare(b));
}
export const categoryName = (c: string) => c.replace(/^./, (l) => l.toUpperCase());

export type Group = "PDF" | "Image" | "Text" | "Other";
export function group(mime: string): Group {
  if (mime === "application/pdf") return "PDF";
  if (mime.startsWith("image/")) return "Image";
  return mime.startsWith("text/") || mime === "application/json" ? "Text" : "Other";
}

export const size = (n: number | null) => (n === null ? "Unknown size" : n === 1 ? "1 byte" : bytes(n));

/** The page that adds files and links them to one record. */
export const addHref = (kind: Kind, id: string, title: string) => `/documents/new?kind=${kind}&id=${id}&title=${encodeURIComponent(title)}`;

/** The local calendar day of an instant. */
export function localDay(seconds: number): string {
  const d = new Date(seconds * 1000);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** "Client forms / 2026". */
export function folderPath(id: string | null, all: Folder[]): string {
  const names: string[] = [];
  for (let at = all.find((f) => f.id === id); at; at = all.find((f) => f.id === at!.parent_id)) names.unshift(at.name);
  return names.join(" / ");
}

/** A folder and everything below it. */
export function within(id: string, all: Folder[]): Set<string> {
  const found = new Set([id]);
  for (let before = 0; before !== found.size; ) {
    before = found.size;
    for (const f of all) if (f.parent_id && found.has(f.parent_id)) found.add(f.id);
  }
  return found;
}

export const folderChoices = (all: Folder[], none = "No folder"): [string, string][] => [
  ["", none],
  ...all.map((f): [string, string] => [f.id, folderPath(f.id, all)]).sort((a, b) => a[1].localeCompare(b[1])),
];

export function why(error: unknown): string {
  const known = asError(error);
  if (known.code === "damaged") return "This file is damaged or missing, so none of it can be shown.";
  if (known.code === "not_downloaded") return "This file is in iCloud and isn't downloaded to this device yet.";
  if (known.code === "conflict") return "Something with the same content or name is already there. Nothing was changed.";
  if (known.code === "storage") return "The file couldn't be written. Check that there is enough space.";
  return explain(known);
}

export const refusals: Record<Exclude<Prepared["state"], "ready">, string> = {
  too_large: "Over the 250 MB limit",
  unreadable: "Couldn't be read",
  failed: "Couldn't be stored. Check that there is enough space",
};

/** Runs `on` for drags over the window. Rust keeps the paths. */
export function watchDrag(on: (state: "over" | "leave" | "drop") => void) {
  const listen = (event: Event) => on((event as CustomEvent).detail);
  window.addEventListener("files-drag", listen);
  return () => window.removeEventListener("files-drag", listen);
}
