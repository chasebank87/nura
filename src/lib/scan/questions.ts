import type { Detail, LineView, Near, Read } from "./api";

/** One thing about a person that needs an answer. */
export type Question =
  | { kind: "value"; id: string; line: LineView | null; read: Read; open: boolean }
  | { kind: "line"; id: string; line: LineView }
  | { kind: "existing" | "repeat"; id: string; line: LineView }
  | { kind: "offer" | "apart"; id: string; near: Near }
  | { kind: "familiar"; id: string };

export const isOpen = (r: Read) => r.marks.length > 0 && !r.settled;
/** Marks that a new value answers, and "it's right" does not. */
export const firm = (r: Read) => r.marks.some((m) => ["missing", "order", "conflict", "word", "required"].includes(m));
export const valueId = (line: LineView | null, field: string) => `${line?.id ?? ""}:${field}`;

/** Everything that is open, in the order that a person reads a line. */
export function questions(d: Detail): Question[] {
  const out: Question[] = [];
  for (const line of d.lines) if ((line.doubts.length || line.seen) && !line.checked) out.push({ kind: "line", id: `${line.id}:line`, line });
  for (const near of d.apart) out.push({ kind: "apart", id: `apart:${near.id}`, near });
  for (const near of d.offers) out.push({ kind: "offer", id: `offer:${near.id}`, near });
  for (const read of d.reads) if (isOpen(read)) out.push({ kind: "value", id: valueId(null, read.field), line: null, read, open: true });
  for (const line of d.lines) {
    if (!line.wants) continue;
    if (line.repeat && !line.choice.action) out.push({ kind: "repeat", id: `${line.id}:repeat`, line });
    else if (line.existing && !line.choice.action) out.push({ kind: "existing", id: `${line.id}:existing`, line });
    if (line.choice.action === "update") continue;
    for (const read of line.reads) if (isOpen(read)) out.push({ kind: "value", id: valueId(line, read.field), line, read, open: true });
  }
  if (d.likely.length && !d.action) out.push({ kind: "familiar", id: "familiar" });
  return out;
}

/** The next question after one that was just answered, going around once. */
export function following(before: Question[], now: Question[], id: string): Question | undefined {
  const at = before.findIndex((q) => q.id === id);
  const order = [...before.slice(at + 1), ...before.slice(0, Math.max(0, at))].map((q) => q.id);
  return order.map((next) => now.find((q) => q.id === next)).find(Boolean) ?? now[0];
}
