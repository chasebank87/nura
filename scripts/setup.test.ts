// The setup list on Today: ticks come from state, and the card knows when to leave.
import { expect, test } from "bun:test";
import { finished, progress, settled, showSetup, steps, type Facts, type Reminders } from "../src/lib/today/setup";

const on: Reminders = { state: "allowed", prefs: { tasks: true, events: false, daily: false } };
const unset = { schedule: "off", folder: null, folder_available: false, last_verified: null } as const;
const backedUp = { schedule: "daily", folder: "/Volumes/Backup", folder_available: true, last_verified: 1_700_000_000 } as const;
const fresh: Facts = { backup: unset, customers: 0, reminders: { ...on, state: "ask" }, planYears: [], year: 2027 };
const ready: Facts = { backup: backedUp, customers: 12, reminders: on, planYears: [2026, 2027], year: 2027 };
const done = (f: Facts) => Object.fromEntries(steps(f).map((s) => [s.key, s.done]));

test("a new vault has four open steps, each with an action", () => {
  const list = steps(fresh);
  expect(list.map((s) => s.key)).toEqual(["backup", "customers", "reminders", "plans"]);
  expect(progress(list)).toEqual({ done: 0, n: 4 });
  expect(list.every((s) => !s.done && s.actions.length > 0)).toBe(true);
  expect(list.find((s) => s.key === "customers")?.actions.map((a) => a.href)).toEqual(["/customers/import", "/customers/scan", "/customers/new"]);
  expect(showSetup(true, false, list)).toBe(true);
});

test("backups need a folder, a verified backup, a schedule, and a folder Nura can reach", () => {
  expect(done({ ...fresh, backup: { ...backedUp, last_verified: null } }).backup).toBe(false);
  expect(done({ ...fresh, backup: { ...backedUp, folder: null } }).backup).toBe(false);
  expect(done({ ...fresh, backup: { ...backedUp, schedule: "off" } }).backup).toBe(false);
  expect(done({ ...fresh, backup: { ...backedUp, folder_available: false } }).backup).toBe(false);
  expect(done({ ...fresh, backup: backedUp }).backup).toBe(true);
  expect(done({ ...fresh, backup: { ...backedUp, schedule: "weekly" } }).backup).toBe(true);
});

test("the backup text says what is true", () => {
  const detail = (backup: Facts["backup"]) => steps({ ...fresh, backup }).find((s) => s.key === "backup")?.detail;
  expect(detail(backedUp)).toBe("Nura backs up your vault every day, and a backup opened correctly when tested.");
  expect(detail({ ...backedUp, schedule: "weekly" })).toContain("every week");
  expect(detail({ ...backedUp, schedule: "off" })).toBe("Scheduled backups are off. Choose daily or weekly backups.");
  expect(detail({ ...backedUp, folder_available: false })).toBe("Nura can't reach your backup folder. Connect it or choose another folder.");
  expect(detail(unset)).toBe("Choose a backup folder and make a backup. Nura tests that it opens.");
});

test("the reminders text names only what is switched on", () => {
  const detail = (prefs: Reminders["prefs"]) => steps({ ...fresh, reminders: { state: "allowed", prefs } }).find((s) => s.key === "reminders")?.detail;
  expect(detail({ tasks: true, events: false, daily: false })).toBe("Reminders are on for timed tasks.");
  expect(detail({ tasks: false, events: true, daily: true })).toBe("Reminders are on for events and the daily reminder.");
  expect(detail({ tasks: true, events: true, daily: true })).toBe("Reminders are on for timed tasks, events, and the daily reminder.");
});

test("the list hides for good only when every status was read and every step is done", () => {
  expect(settled(ready)).toBe(true);
  expect(settled(fresh)).toBe(false);
  // One status failed to load: the rest are done, but that one might not be.
  for (const key of ["backup", "customers", "reminders", "planYears"] as const) {
    const partial = { ...ready, [key]: undefined };
    expect(finished(steps(partial))).toBe(true);
    expect(settled(partial)).toBe(false);
  }
  // A Mac that can't show reminders was still read.
  expect(settled({ ...ready, reminders: { ...on, state: "unavailable" } })).toBe(true);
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
