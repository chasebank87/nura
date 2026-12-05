// The typing rules behind CodeBoxes.svelte, the six boxes for a pairing confirmation code.
import { expect, test } from "bun:test";
import { enter, erase, reach, received } from "../src/lib/app/codeboxes";

test("typing a digit fills the box and moves to the next", () => {
  expect(enter("", 0, "4", 6)).toEqual({ code: "4", focus: 1 });
  expect(enter("4", 1, "2", 6)).toEqual({ code: "42", focus: 2 });
  expect(enter("12345", 5, "6", 6)).toEqual({ code: "123456", focus: 5 });
});

test("typing over a full box replaces its digit", () => {
  expect(enter("123456", 2, "9", 6)).toEqual({ code: "129456", focus: 3 });
  expect(received("3", "35")).toBe("5");
  expect(received("3", "53")).toBe("5");
  expect(received("", "7")).toBe("7");
});

test("letters and spaces are ignored", () => {
  expect(received("", "a")).toBe("");
  expect(enter("12", 2, "", 6)).toEqual({ code: "12", focus: 2 });
  expect(received("", "123 456")).toBe("123456");
  expect(received("3", "3a")).toBe("");
  expect(received("3", "a3")).toBe("");
  expect(received("3", "3")).toBe("3");
});

test("a pasted or autofilled code fills every box, whichever box it lands in", () => {
  expect(enter("", 0, "123456", 6)).toEqual({ code: "123456", focus: 5 });
  expect(enter("98", 2, received("", "123 456"), 6)).toEqual({ code: "123456", focus: 5 });
  expect(enter("1", 1, "23", 6)).toEqual({ code: "123", focus: 3 });
  expect(enter("", 0, "1234567", 6).code).toBe("123456");
});

test("backspace empties a full box, and an empty box goes back one", () => {
  expect(erase("123", 2)).toEqual({ code: "12", focus: 2 });
  expect(erase("123", 3)).toEqual({ code: "12", focus: 2 });
  expect(erase("", 0)).toEqual({ code: "", focus: 0 });
  expect(erase("123456", 0)).toEqual({ code: "23456", focus: 0 });
});

test("focus can't skip past the first empty box", () => {
  expect(reach("12", 5, 6)).toBe(2);
  expect(reach("12", 1, 6)).toBe(1);
  expect(reach("123456", 9, 6)).toBe(5);
  expect(reach("", -1, 6)).toBe(0);
});
