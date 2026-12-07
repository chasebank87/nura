// Copy provenance, local paging and the display path's rules (tools.md §3.4, §5.7, §12.3). Every name and value is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { attrs, decide, decode, encode, fromAttrs, listText, MARKER, NOTES_BLOCK, pageOf, type Marked } from "../src/lib/ai/provenance";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const phone: Marked = { kind: "customer", record: "c-1", field: "phone", class: "identifier", text: "555-0142" };
const note: Marked = { kind: "customer", record: "c-1", field: "notes", class: "free_text", text: "prefers calls before noon on" };

test("the block message is word for word the spec's rule 2b", () => {
  expect(read(".scratch/nura-ai/spec.md")).toContain(`"${NOTES_BLOCK}"`);
  expect(MARKER).toBe("application/x-nura-provenance");
});

test("a copied phone pastes back as its client's chip, never as digits", () => {
  const pasteboard = encode([phone]);
  expect(decide(decode(pasteboard))).toEqual({ action: "chips", chips: [{ kind: "customer", record: "c-1" }] });
  const policy: Marked = { kind: "policy", record: "p-9", field: "policy_number", class: "identifier", text: "SYN-77" };
  expect(decide([policy, phone, phone])).toEqual({ action: "chips", chips: [{ kind: "policy", record: "p-9" }, { kind: "customer", record: "c-1" }] });
});

test("a five-word fragment of notes is blocked, and the marker alone decides, so it holds after a restart", () => {
  const fragment = { ...note, text: "prefers calls before noon on" };
  expect(fragment.text.split(" ")).toHaveLength(5);
  const pasteboard = encode([fragment]);
  // A restart keeps the pasteboard; decoding it again gives the same answer.
  expect(decide(decode(pasteboard))).toEqual({ action: "block", copy: NOTES_BLOCK });
  expect(decide(decode(JSON.parse(JSON.stringify(pasteboard))))).toEqual({ action: "block", copy: NOTES_BLOCK });
  expect(decide([phone, fragment])).toEqual({ action: "block", copy: NOTES_BLOCK });
});

test("text with no marker, or a marker that doesn't parse, pastes as typed", () => {
  for (const board of [null, "", "not json", '{"v":2,"spans":[]}', '{"v":1,"spans":[{"kind":"customer"}]}']) {
    expect(decide(decode(board))).toEqual({ action: "plain" });
  }
  expect(decide([{ ...phone, field: "status", class: "other" }])).toEqual({ action: "plain" });
});

test("a span's data attributes carry its provenance and read back", () => {
  const a = attrs(phone);
  expect(a["data-nura-class"]).toBe("identifier");
  expect(fromAttrs((n) => a[n] ?? null, "555-0142")).toEqual(phone);
  expect(attrs(null)).toEqual({});
  expect(fromAttrs(() => null, "x")).toBeNull();
});

test("45 rows at a page size of 20 make 3 pages, paged locally", () => {
  const rows = Array.from({ length: 45 }, (_, i) => i);
  const first = pageOf(rows, 0, 20);
  expect([first.pages, first.rows.length, first.previous, first.next]).toEqual([3, 20, false, true]);
  const last = pageOf(rows, 2, 20);
  expect([last.rows.length, last.previous, last.next]).toEqual([5, true, false]);
  expect(pageOf(rows, 9, 20).at).toBe(2);
  expect(pageOf([], 0, 20).pages).toBe(1);
});

test("a list token's values join with commas", () => {
  expect(listText([{ text: "Invented Ann" }, { text: "Synthetic Bo" }])).toBe("Invented Ann, Synthetic Bo");
});

test("the paging and paste paths never call the model", () => {
  const show = read("src/lib/ai/ShowBox.svelte");
  expect(show).toContain('call<View>("ai_show"');
  expect(show).not.toContain("ai_send");
  const composer = read("src/lib/ai/Composer.svelte");
  expect(composer).toContain("onpaste={pasted}");
  expect(read("src/lib/ai/Panel.svelte")).toContain("oncopy={copied}");
});

test("a Nura button opens its page without a visit in Recents", () => {
  expect(read("src/lib/ai/leave.ts")).toContain("memory.skipVisit(href)");
  expect(read("src/lib/app/recents.svelte.ts")).toContain("skipVisit(href: string)");
});
