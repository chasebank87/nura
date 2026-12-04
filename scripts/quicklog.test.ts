// The quick log sheet's rules: what it takes from the page, where its draft lives, and the full form it hands off to.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { firstToAsk, followTitle, fullDraft, fullForm, fullValues, handOver, handoff, handoffDraft, handoffOf, logFor, nowTime, quickDraft, readHandoff, shortcut } from "../src/lib/app/shortcuts";

test("Command-L logs an activity, and Control-Command-L stays with Lock", () => {
  const press = (more = {}) => shortcut({ key: "l", metaKey: true, ctrlKey: false, altKey: false, shiftKey: false, ...more }, true);
  expect([press(), press({ key: "L" }), press({ ctrlKey: true }), press({ shiftKey: true })]).toEqual(["log", "log", null, null]);
});

test("the sheet takes its links from the page it opens over", () => {
  const none = { customer: "", policy: "", event: "" };
  expect(logFor("/customers/c1", null)).toEqual({ ...none, customer: "c1" });
  expect(logFor("/events/e1", null)).toEqual({ ...none, event: "e1" });
  expect(logFor("/policies/p1", { kind: "policy", id: "p1", customer: "c9" })).toEqual({ customer: "c9", policy: "p1", event: "" });
  // A policy page that hasn't loaded yet, or a stale record, names no customer.
  expect(logFor("/policies/p1", null)).toEqual({ ...none, policy: "p1" });
  expect(logFor("/policies/p1", { kind: "policy", id: "p2", customer: "c9" })).toEqual({ ...none, policy: "p1" });
  for (const path of ["/", "/customers", "/customers/new", "/customers/c1/edit", "/tasks/t1", "/settings/security"]) expect(logFor(path, null)).toEqual(none);
});

test("the sheet's draft never shares a key with the full form's", () => {
  const to = { customer: "c1", policy: "", event: "" };
  expect(quickDraft(to)).toBe("activity:quick:c1::");
  expect(fullDraft(to)).toBe("activity:new:c1");
  expect(quickDraft(to).startsWith("activity:new:")).toBe(false);
  // The hand-off has a key of its own, so neither form's autosave or Discard can touch it.
  expect(handoffDraft(to)).toBe("activity:handoff:c1:");
  expect([quickDraft(to), fullDraft(to)]).not.toContain(handoffDraft(to));
  expect(quickDraft({ ...to, policy: "p1" })).not.toBe(quickDraft(to));
});

test("the full form gets the same customer and event", () => {
  expect(fullForm({ customer: "c 1", policy: "p1", event: "" })).toBe("/activities/new?customer=c+1");
  expect(fullForm({ customer: "c1", policy: "", event: "e1" })).toBe("/activities/new?customer=c1&event=e1");
  expect(fullForm({ customer: "", policy: "", event: "" })).toBe("/activities/new");
});

test("the time starts now, and a follow-up is named after the type", () => {
  expect(nowTime(new Date(2026, 0, 2, 9, 5))).toBe("09:05");
  expect([followTitle("Phone call"), followTitle(undefined)]).toEqual(["Follow up on phone call", "Follow up"]);
});

test("before the window closes, the newest form with changes asks first", () => {
  const page = { name: "page", dirty: true };
  const sheet = { name: "sheet", dirty: true };
  const asks = (f: { dirty: boolean }) => f.dirty;
  expect(firstToAsk([page, sheet], asks)).toBe(sheet);
  // Once the sheet has its answer, the page under it asks next, and with no changes left the window closes.
  sheet.dirty = false;
  expect(firstToAsk([page, sheet], asks)).toBe(page);
  page.dirty = false;
  expect(firstToAsk([page, sheet], asks)).toBeUndefined();
  expect(firstToAsk([], asks)).toBeUndefined();
});

test("each hand-off to the full form is marked apart from the last", () => {
  expect(handoffOf(handoff(1))).toBe(1);
  expect(handoffOf(handoff(2))).not.toBe(handoffOf(handoff(1)));
  for (const state of [{}, null, undefined, { handoff: "1" }, { customers: ["c1"] }]) expect(handoffOf(state)).toBeUndefined();
});

test("the quick log's values become the full form's", () => {
  const quick = { type_id: "t1", date: "2026-01-02", time: "09:05", notes: "Called", customer_id: "c1", policy_id: "", event_id: "" };
  expect(fullValues({ ...quick, follow_date: "2026-01-05" }, "Phone call", "2026-01-09")).toEqual({
    ...quick, follow: true, follow_title: "Follow up on phone call", follow_date: "2026-01-05", follow_time: "",
  });
  expect(fullValues({ ...quick, follow_date: "" }, undefined, "2026-01-09")).toMatchObject({ follow: false, follow_title: "Follow up", follow_date: "2026-01-09" });
});

test("the full form takes only the hand-off it was opened with", () => {
  const body = (more = {}) => JSON.stringify({ at: 7, from: "activity:quick:c1::", draft: "{}", values: { notes: "Called", follow: true, bad: 3 }, ...more });
  expect(readHandoff(body(), 7)).toEqual({ at: 7, from: "activity:quick:c1::", draft: "{}", values: { notes: "Called", follow: true } });
  // An older hand-off, or a page opened without one, takes nothing.
  expect(readHandoff(body(), 8)).toBeNull();
  expect(readHandoff(body(), undefined)).toBeNull();
  // It clears only a quick log draft, and skips anything it can't read.
  expect(readHandoff(body({ from: "customer:new" }), 7)).toBeNull();
  for (const bad of ["", "{", "null", "5", body({ values: null }), body({ from: 1 }), body({ draft: undefined }), body({ draft: 1 })]) expect(readHandoff(bad, 7)).toBeNull();
});

test("the hand-off is written only once the quick log's own draft is saved", async () => {
  const run = async (kept: boolean, written: boolean) => {
    const wrote: string[] = [];
    const moved = await handOver(async () => kept, async () => (wrote.push("handoff"), written));
    return { moved, wrote };
  };
  expect(await run(true, true)).toEqual({ moved: "moved", wrote: ["handoff"] });
  // The hand-off failed, but the text is safe in the quick log's draft, so the full form still opens.
  expect(await run(true, false)).toEqual({ moved: "kept", wrote: ["handoff"] });
  // The quick log's draft failed, so the sheet stays open and no hand-off is written that the full form could delete.
  expect(await run(false, true)).toEqual({ moved: "stay", wrote: [] });
  expect(await run(false, false)).toEqual({ moved: "stay", wrote: [] });
});

test("the full form clears the quick log draft in one step, only as it was handed over", () => {
  const form = readFileSync(join(import.meta.dir, "../src/lib/activities/ActivityForm.svelte"), "utf8");
  expect(form).toContain('call<boolean>("draft_delete_if", { key: given.from, expected: given.draft })');
  // No read and compare before a separate clear, which could lose text typed into the quick log in between.
  expect(form).not.toContain('"draft_load", { key: given.from }');
  expect(form).not.toContain('"draft_save", { key: given.from');
});
