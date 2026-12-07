// Who turns 65 soon and whose birthday is coming, on the Today page.
import { mkdirSync, writeFileSync } from "node:fs";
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

// The assistant's Rust port (src-tauri/src/ai/age.rs) checks itself against this file.
test("writes the fixture the Rust port is checked against", () => {
  let seed = 65;
  const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
  const length = (y: number, m: number) => new Date(Date.UTC(y, m, 0)).getUTCDate();
  const births = ["1962-02-29", "1960-02-29", "1961-12-05", "1961-12-31", "1962-01-01", "1962-03-01"];
  while (births.length < 200) {
    const y = 1955 + Math.floor(next() * 15);
    const m = 1 + Math.floor(next() * 12);
    const d = 1 + Math.floor(next() * length(y, m));
    births.push(`${y}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`);
  }
  const people = births.map((birth_date, i) => ({ id: `b${String(i).padStart(3, "0")}`, name: `b${String(i).padStart(3, "0")}`, birth_date }));
  const days = ["2026-11-30", "2026-12-05", "2027-01-01", "2027-02-28", "2027-03-01", "2028-02-28"].map((today) => ({
    today,
    next: births.map((b) => nextBirthday(b, today)),
    turning65: [7, 30, 89, 91, 119, 182, 365].map((window) => ({ days: window, ids: turning65(people, today, window).map((p) => p.id) })),
  }));
  const fixture = { births, days };
  const path = new URL("../src-tauri/tests/ai-fixtures/birthdays.json", import.meta.url);
  mkdirSync(new URL(".", path), { recursive: true });
  writeFileSync(path, `${JSON.stringify(fixture, null, 1)}\n`);
  expect(fixture.days[1].next[0]).toEqual({ on: "2027-03-01", age: 65 });
  expect(fixture.days.flatMap((d) => d.turning65).some((w) => w.ids.length > 0)).toBe(true);
});
