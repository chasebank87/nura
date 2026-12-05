// Who turns 65 soon and whose birthday is coming, on the Today page.
import { expect, test } from "bun:test";
import { birthdays, nextBirthday, turning65 } from "../src/lib/today/birthdays";

test("the next birthday is this year or next, and 29 February falls on 1 March", () => {
  expect(nextBirthday("1961-12-10", "2026-12-04")).toEqual({ on: "2026-12-10", age: 65 });
  expect(nextBirthday("1961-12-04", "2026-12-04")).toEqual({ on: "2026-12-04", age: 65 });
  expect(nextBirthday("1950-01-02", "2026-12-04")).toEqual({ on: "2027-01-02", age: 77 });
  expect(nextBirthday("1960-02-29", "2026-12-04")).toEqual({ on: "2027-03-01", age: 67 });
  expect(nextBirthday("1960-02-29", "2027-12-04")).toEqual({ on: "2028-02-29", age: 68 });
  expect(nextBirthday("not a date", "2026-12-04")).toBeNull();
});

test("lists are soonest first and only within the window", () => {
  const people = [
    { id: "a", name: "Ada Lark", birth_date: "1962-03-01" },
    { id: "b", name: "Bea Quill", birth_date: "1950-12-06" },
    { id: "c", name: "Cy Moss", birth_date: "1950-12-30" },
    { id: "d", name: "Dee Fern", birth_date: null },
    { id: "e", name: "Eli Wren", birth_date: "1961-12-05" },
  ];
  expect(birthdays(people, "2026-12-04", 14).map((p) => [p.id, p.days])).toEqual([["e", 1], ["b", 2]]);
  expect(turning65(people, "2026-12-04", 182).map((p) => p.id)).toEqual(["e", "a"]);
  expect(turning65(people, "2026-12-04", 30).map((p) => p.id)).toEqual(["e"]);
  expect(turning65(people, "2026-11-01", 182).map((p) => p.id)).toEqual(["e", "a"]);
  expect(turning65(people, "2027-01-01", 182).map((p) => p.id)).toEqual(["a"]);
});
