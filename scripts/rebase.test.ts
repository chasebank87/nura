// A form whose save lost a race to a change made elsewhere (ticket 12).
import { expect, test } from "bun:test";
import { rebase, shown } from "../src/lib/app/rebase";

const original = { phone: "555 0100", email: "", notes: "Met at the fair", pinned: false };

test("a change elsewhere to another field is taken without a question", () => {
  const typed = { ...original, phone: "555 0200" };
  const latest = { ...original, email: "ann@example.org" };
  const out = rebase(original, typed, latest);
  expect(out.clashes).toEqual([]);
  expect(out.values).toEqual({ ...original, phone: "555 0200", email: "ann@example.org" });
  // The next save sends only the phone: the rest matches what is saved now.
  expect(Object.keys(out.values).filter((k) => out.values[k as keyof typeof out.values] !== out.original[k])).toEqual(["phone"]);
});

test("both sides changing the same field shows both values and keeps the typing", () => {
  const typed = { ...original, phone: "555 0200", notes: "Call after 5" };
  const latest = { ...original, phone: "555 0300" };
  const out = rebase(original, typed, latest);
  expect(out.clashes).toEqual([{ field: "phone", mine: "555 0200", theirs: "555 0300" }]);
  expect(out.values.phone).toBe("555 0200");
  expect(out.values.notes).toBe("Call after 5");
  expect(out.original.phone).toBe("555 0300");
});

test("both sides making the same change is no clash", () => {
  const typed = { ...original, phone: "555 0200" };
  const out = rebase(original, typed, { ...original, phone: "555 0200" });
  expect(out.clashes).toEqual([]);
  expect(out.values.phone).toBe(out.original.phone);
});

test("fields the reload doesn't carry stay as typed", () => {
  const typed = { ...original, pinned: true };
  const out = rebase(original, typed, { phone: "555 0900" });
  expect(out.values).toEqual({ ...original, phone: "555 0900", pinned: true });
});

test("values show short and plain", () => {
  expect(shown("")).toBe("blank");
  expect(shown(true)).toBe("on");
  expect(shown("lead", [["lead", "Lead"]])).toBe("Lead");
  expect(shown("x".repeat(80)).length).toBe(60);
});
