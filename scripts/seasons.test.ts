// The AEP and OEP windows the reports page asks Rust for. Rust refuses any other days.
import { expect, test } from "bun:test";
import { chosenYear, isOpen, latest, seasonDays, seasonHref } from "../src/lib/reports/seasons";

test("each year has one window", () => {
  expect(seasonDays("aep", 2026)).toEqual({ from: "2026-10-15", to: "2026-12-07" });
  expect(seasonDays("oep", 2027)).toEqual({ from: "2027-01-01", to: "2027-03-31" });
});

test("the latest window is the last one that has opened", () => {
  expect(latest("aep", "2026-12-06")).toBe(2026);
  expect(latest("aep", "2026-10-15")).toBe(2026);
  expect(latest("aep", "2026-10-14")).toBe(2025);
  expect(latest("oep", "2027-01-01")).toBe(2027);
  expect(isOpen("aep", 2026, "2026-12-07")).toBe(true);
  expect(isOpen("aep", 2026, "2026-12-08")).toBe(false);
  expect(isOpen("oep", 2026, "2026-12-06")).toBe(false);
});

test("an address picks a year only by the first day of an opened window", () => {
  expect(chosenYear("aep", "2024-10-15", "2026-12-06")).toBe(2024);
  expect(chosenYear("aep", "2026-01-01", "2026-12-06")).toBe(2026);
  expect(chosenYear("aep", "2027-10-15", "2026-12-06")).toBe(2026);
  expect(chosenYear("oep", "2027-01-01", "2026-12-06")).toBe(2026);
  expect(chosenYear("oep", null, "2026-12-06")).toBe(2026);
  expect(chosenYear("oep", "soon", "2026-12-06")).toBe(2026);
  expect(seasonHref("aep", 2025)).toBe("/reports?report=aep&from=2025-10-15&to=2025-12-07");
});
