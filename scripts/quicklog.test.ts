// The quick log sheet's rules: what it takes from the page, where its draft lives, and the full form it hands off to.
import { expect, test } from "bun:test";
import { firstToAsk, followTitle, fullDraft, fullForm, handoff, handoffOf, logFor, nowTime, quickDraft, shortcut } from "../src/lib/app/shortcuts";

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
