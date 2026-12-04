// Moving tasks to another day: quick picks and the words that name the day.
import { expect, test } from "bun:test";
import { dayName, isDay, moveAction, picks } from "../src/lib/tasks/moves";

const days = (today: string) => Object.fromEntries(picks(today).map((p) => [p.label, p.day]));

test("quick picks count from today", () => {
  // Friday, Dec 4 2026.
  expect(days("2026-12-04")).toEqual({ Tomorrow: "2026-12-05", "In 2 days": "2026-12-06", "Next Monday": "2026-12-07", "Next week": "2026-12-11" });
});

test("a day shows once, under its first name", () => {
  // Sunday: next Monday is tomorrow.
  expect(days("2026-12-06")).toEqual({ Tomorrow: "2026-12-07", "In 2 days": "2026-12-08", "Next week": "2026-12-13" });
  // Saturday: next Monday is in 2 days.
  expect(days("2026-12-05")).toEqual({ Tomorrow: "2026-12-06", "In 2 days": "2026-12-07", "Next week": "2026-12-12" });
  // Monday: next week is next Monday.
  expect(days("2026-12-07")).toEqual({ Tomorrow: "2026-12-08", "In 2 days": "2026-12-09", "Next Monday": "2026-12-14" });
  for (const today of ["2026-12-05", "2026-12-06", "2026-12-07", "2026-12-08"]) {
    const list = picks(today).map((p) => p.day);
    expect(new Set(list).size).toBe(list.length);
  }
});

test("quick picks cross months, years and leap days", () => {
  expect(days("2026-12-30")).toEqual({ Tomorrow: "2026-12-31", "In 2 days": "2027-01-01", "Next Monday": "2027-01-04", "Next week": "2027-01-06" });
  expect(days("2028-02-28").Tomorrow).toBe("2028-02-29");
  // Clocks change on Mar 8 2026 in the US. Days stay whole.
  expect(days("2026-03-07")["Next week"]).toBe("2026-03-14");
});

test("a day is named with its weekday, and the year only when it differs", () => {
  expect(dayName("2026-12-10", "2026-12-04", "en-US")).toBe("Thu, Dec 10");
  expect(dayName("2027-01-04", "2026-12-30", "en-US")).toBe("Mon, Jan 4, 2027");
});

test("only real calendar days count", () => {
  expect(isDay("2026-12-10")).toBe(true);
  expect(isDay("")).toBe(false);
  expect(isDay("2026-02-30")).toBe(false);
  expect(isDay("2026-1-5")).toBe(false);
});

test("the button says how many tasks move and where", () => {
  expect(moveAction(1, "Thu, Dec 10")).toBe("Move to Thu, Dec 10");
  expect(moveAction(3, "Thu, Dec 10")).toBe("Move 3 tasks to Thu, Dec 10");
});
