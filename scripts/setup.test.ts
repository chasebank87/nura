// The setup list on Today: ticks come from state, and the card knows when to leave.
import { expect, test } from "bun:test";
import { finished, progress, showSetup, steps, type Facts, type Reminders } from "../src/lib/today/setup";

const on: Reminders = { state: "allowed", prefs: { tasks: true, events: false, daily: false } };
const fresh: Facts = { backup: { folder: null, last_verified: null }, customers: 0, reminders: { ...on, state: "ask" }, planYears: [], year: 2027 };
const ready: Facts = { backup: { folder: "/Volumes/Backup", last_verified: 1_700_000_000 }, customers: 12, reminders: on, planYears: [2026, 2027], year: 2027 };
const done = (f: Facts) => Object.fromEntries(steps(f).map((s) => [s.key, s.done]));

test("a new vault has four open steps, each with an action", () => {
  const list = steps(fresh);
  expect(list.map((s) => s.key)).toEqual(["backup", "customers", "reminders", "plans"]);
  expect(progress(list)).toEqual({ done: 0, n: 4 });
  expect(list.every((s) => !s.done && s.actions.length > 0)).toBe(true);
  expect(list.find((s) => s.key === "customers")?.actions.map((a) => a.href)).toEqual(["/customers/import", "/customers/scan", "/customers/new"]);
  expect(showSetup(true, false, list)).toBe(true);
});

test("backups need a folder and a verified backup", () => {
  expect(done({ ...fresh, backup: { folder: "/x", last_verified: null } }).backup).toBe(false);
  expect(done({ ...fresh, backup: { folder: null, last_verified: 1 } }).backup).toBe(false);
  expect(done({ ...fresh, backup: { folder: "/x", last_verified: 1 } }).backup).toBe(true);
});

test("reminders count only when allowed and something is switched on", () => {
  expect(done({ ...fresh, reminders: on }).reminders).toBe(true);
  expect(done({ ...fresh, reminders: { ...on, state: "denied" } }).reminders).toBe(false);
  expect(done({ ...fresh, reminders: { state: "allowed", prefs: { tasks: false, events: false, daily: false } } }).reminders).toBe(false);
  expect(steps({ ...fresh, reminders: { ...on, state: "unavailable" } }).map((s) => s.key)).not.toContain("reminders");
});

test("plan data must be for the year being sold", () => {
  expect(done({ ...fresh, planYears: [2026] }).plans).toBe(false);
  expect(done({ ...fresh, planYears: [2026, 2027] }).plans).toBe(true);
  expect(steps(fresh).find((s) => s.key === "plans")?.title).toBe("Import 2027 plan data");
});

test("a status that couldn't be read leaves its step out", () => {
  const list = steps({ year: 2027, customers: 3 });
  expect(list.map((s) => s.key)).toEqual(["customers"]);
  expect(progress(list)).toEqual({ done: 1, n: 1 });
  expect(finished(steps({ year: 2027 }))).toBe(false);
});

test("the card hides when dismissed, when all is done, or until loaded", () => {
  const list = steps(ready);
  expect(progress(list)).toEqual({ done: 4, n: 4 });
  expect(finished(list)).toBe(true);
  expect(showSetup(true, false, list)).toBe(false);
  expect(showSetup(true, true, steps(fresh))).toBe(false);
  expect(showSetup(false, false, steps(fresh))).toBe(false);
  expect(showSetup(true, false, [])).toBe(false);
});

test("copy is plain: no em dashes", () => {
  for (const s of [...steps(fresh), ...steps(ready)]) expect(`${s.title} ${s.detail} ${s.actions.map((a) => a.label).join(" ")}`).not.toContain("—");
});
