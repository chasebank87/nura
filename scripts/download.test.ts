// What the plan file download says, checked against the codes Rust can give.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { failureText, launchText, lossText, type Outcome, outcomeText } from "../src/lib/plans/download";

const rust = readFileSync(join(import.meta.dir, "../src-tauri/src/records/cms/download.rs"), "utf8");

const outcome = (part: Partial<Outcome>, status: Partial<Outcome["status"]> = {}): Outcome => ({
  ran: true, busy: false, imported: [], unchanged: [], unpublished: [],
  status: { on: true, checked_at: 1, succeeded_at: 1, failure: null, reviews: [], ...status }, ...part,
});

test("every failure Rust stores has its own words", () => {
  const block = rust.slice(rust.indexOf("impl Failure"), rust.indexOf("pub struct Reply"));
  const codes = [...block.matchAll(/=> "(\w+)"/g)].map((m) => m[1]);
  expect(codes.length).toBeGreaterThan(6);
  for (const code of codes) expect(`${code}: ${failureText(code)}`).not.toBe(`${code}: The check didn't finish.`);
});

test("a release that loses data says what it loses", () => {
  expect(lossText({ plans: 0, counties: 0, figures: 0, pbp: false })).toBe("It leaves nothing out.");
  expect(lossText({ plans: 1, counties: 0, figures: 0, pbp: false })).toBe("It leaves out 1 plan that your current data has.");
  expect(lossText({ plans: 2, counties: 0, figures: 30, pbp: true })).toBe(
    "It leaves out 2 plans, 30 known figures and all PBP benefit figures that your current data has.",
  );
});

test("the launch check speaks only when something changed", () => {
  expect(launchText(outcome({ ran: false }))).toBe("");
  expect(launchText(outcome({ unchanged: [2027] }))).toBe("");
  expect(launchText(outcome({}, { failure: "offline" }))).toBe("");
  expect(launchText(outcome({ imported: [{ year: 2027, release: "202611", plans: 3 }] }))).toBe(
    "Now using the 2027 plan data from cms.gov, release 202611.",
  );
  expect(outcomeText(outcome({ unchanged: [2027] }))).toBe("Your plan data is up to date.");
  expect(outcomeText(outcome({}, { failure: "offline" }))).toBe(failureText("offline"));
  expect(outcomeText(outcome({ ran: false, busy: true }))).toBe("A check is already running.");
  const review = { release: "202611", files: [], losses: { plans: 1, counties: 0, figures: 0, pbp: false }, dismissed: false } as const;
  const two = [2026, 2027].map((year) => ({ ...review, year, preview: {} as never }));
  expect(outcomeText(outcome({}, { reviews: two }))).toBe("A new 2026 release needs your review. A new 2027 release needs your review.");
});
