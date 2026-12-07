// Copy provenance (tools.md §3.4 rule 6, §12.3). A value the renderer filled in carries where it came from. Copying it puts a
// private pasteboard type beside the plain text; pasting it back into the composer swaps an identifier for its chip and
// blocks text from a note. The marker lives on the pasteboard itself, so it holds across conversations and restarts.

/** The private pasteboard type. WebKit keeps a custom type on the system pasteboard for the app's own origin, on Mac and iOS. */
export const MARKER = "application/x-nura-provenance";

/** The rule 2b message, word for word (spec §4.6). */
export const NOTES_BLOCK = "This looks like text from your notes. Nura doesn't send notes.";

export type Class = "identifier" | "free_text" | "other";
export type Provenance = { kind: string; record: string; field: string; class: Class };
export type Marked = Provenance & { text: string };

/** What a rendered value looks like as data attributes on its span. */
export function attrs(source: Provenance | null | undefined): Record<string, string> {
  if (!source) return {};
  return { "data-nura-kind": source.kind, "data-nura-record": source.record, "data-nura-field": source.field, "data-nura-class": source.class };
}

/** Reads a span's marker back from its data attributes. */
export function fromAttrs(get: (name: string) => string | null, text: string): Marked | null {
  const kind = get("data-nura-kind");
  const record = get("data-nura-record");
  const field = get("data-nura-field");
  const cls = get("data-nura-class");
  if (!kind || !record || !field || (cls !== "identifier" && cls !== "free_text" && cls !== "other")) return null;
  return { kind, record, field, class: cls, text };
}

/** The pasteboard text for the marked spans a copy holds. */
export function encode(spans: readonly Marked[]): string {
  return JSON.stringify({ v: 1, spans });
}

/** The marked spans on the pasteboard. Anything that doesn't parse is no marker. */
export function decode(text: string | null | undefined): Marked[] {
  if (!text) return [];
  try {
    const got = JSON.parse(text) as { v?: number; spans?: unknown };
    if (got.v !== 1 || !Array.isArray(got.spans)) return [];
    return got.spans.flatMap((s) => {
      const m = s as Partial<Marked>;
      const marked = fromAttrs((name) => {
        const key = name.replace("data-nura-", "") as "kind" | "record" | "field" | "class";
        const value = m[key];
        return typeof value === "string" ? value : null;
      }, typeof m.text === "string" ? m.text : "");
      return marked ? [marked] : [];
    });
  } catch {
    return [];
  }
}

/** What a paste into the composer becomes. */
export type Paste =
  | { action: "plain" }
  | { action: "block"; copy: string }
  | { action: "chips"; chips: { kind: "customer" | "policy"; record: string }[] };

/** Text from a free-text field blocks; an identifier of a client or a policy becomes its chip; anything else pastes as text. */
export function decide(spans: readonly Marked[]): Paste {
  if (!spans.length) return { action: "plain" };
  if (spans.some((s) => s.class === "free_text")) return { action: "block", copy: NOTES_BLOCK };
  const chips: { kind: "customer" | "policy"; record: string }[] = [];
  for (const s of spans) {
    if (s.class !== "identifier") continue;
    const kind = s.kind === "customer" ? "customer" : s.kind === "policy" ? "policy" : null;
    if (kind && !chips.some((c) => c.kind === kind && c.record === s.record)) chips.push({ kind, record: s.record });
  }
  return chips.length ? { action: "chips", chips } : { action: "plain" };
}

/** One page of a table's rows, and whether there are pages before and after. Paging is local: nothing is asked of the model. */
export function pageOf<T>(rows: readonly T[], page: number, size: number) {
  const pages = Math.max(1, Math.ceil(rows.length / Math.max(1, size)));
  const at = Math.min(Math.max(0, page), pages - 1);
  return { rows: rows.slice(at * size, at * size + size), at, pages, previous: at > 0, next: at < pages - 1 };
}

/** A list token's text: the values, comma separated. */
export const listText = (items: readonly { text: string }[]) => items.map((i) => i.text).join(", ");
