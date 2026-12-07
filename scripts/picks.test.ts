// How lists select rows: one box, a Shift-click range, select all and the keys.
import { expect, test } from "bun:test";
import { keyAction, pick, selects, set } from "../src/lib/app/picks";

const order = ["a", "b", "c", "d", "e"];

test("a click turns one row on, and again off", () => {
  expect(pick([], "b", order, null)).toEqual({ selected: ["b"], anchor: "b" });
  expect(pick(["b"], "b", order, "b")).toEqual({ selected: [], anchor: "b" });
});

test("Shift selects every row from the last click, either way down the list", () => {
  expect(pick(["b"], "d", order, "b", { shiftKey: true }).selected).toEqual(["b", "c", "d"]);
  expect(pick(["d"], "b", order, "d", { shiftKey: true }).selected).toEqual(["d", "b", "c"]);
});

test("Shift on a selected row clears the range and keeps rows outside it", () => {
  expect(pick(["a", "b", "c", "d"], "c", order, "a", { shiftKey: true }).selected).toEqual(["d"]);
});

test("Shift with no earlier click, or after the anchor left the list, selects one row", () => {
  expect(pick([], "c", order, null, { shiftKey: true }).selected).toEqual(["c"]);
  expect(pick([], "c", order, "gone", { shiftKey: true }).selected).toEqual(["c"]);
});

test("set adds each row once and keeps hidden rows", () => {
  expect(set(["x", "a"], ["a", "b", "b"], true)).toEqual(["x", "a", "b"]);
  expect(set(["x", "a", "b"], ["a", "b"], false)).toEqual(["x"]);
});

test("⌘, Ctrl and Shift clicks select instead of opening", () => {
  expect(selects({})).toBe(false);
  expect(selects({ metaKey: true })).toBe(true);
  expect(selects({ ctrlKey: true })).toBe(true);
  expect(selects({ shiftKey: true })).toBe(true);
});

test("Escape clears and ⌘A selects all, except while typing", () => {
  const key = (init: KeyboardEventInit, target: object | null = null) => {
    const event = { key: "", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...init, target } as unknown as KeyboardEvent;
    return keyAction(event);
  };
  const box = { closest: () => null };
  const field = { closest: () => ({}) };
  expect(key({ key: "Escape" }, box)).toBe("clear");
  expect(key({ key: "a", metaKey: true }, box)).toBe("all");
  expect(key({ key: "A", ctrlKey: true }, box)).toBe("all");
  expect(key({ key: "a", metaKey: true, shiftKey: true }, box)).toBeNull();
  expect(key({ key: "a", metaKey: true }, field)).toBeNull();
  expect(key({ key: "Escape" }, field)).toBeNull();
  expect(key({ key: "b" }, box)).toBeNull();
});
