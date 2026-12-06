// How Settings and each answer word what Nura sent and spent. Every value is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { capText, costText, dayText, sentLine, type SentStatus } from "../src/lib/ai/sent";

const rust = readFileSync(join(import.meta.dir, "..", "src-tauri/src/ai/sent.rs"), "utf8");

test("on December 20, 2026 the cap copy names January 1, 2027", () => {
  // Rust computes the reset day; `ai::budget::tests` checks that 2026-12-20 gives 2027-01-01.
  expect(capText(5, "2027-01-01")).toBe(
    "You've reached this month's Nura budget on this Mac ($5.00). It resets on January 1, 2027, or you can raise it in Settings.",
  );
  expect(capText(12.5, "2027-03-01")).toContain("($12.50). It resets on March 1, 2027,");
  expect(dayText("2027-02-01")).toBe("February 1, 2027");
});

test("an answer's cost and size read plainly", () => {
  expect(costText(0.002)).toBe("$0.002");
  expect(costText(0.25)).toBe("$0.25");
  expect(costText(0)).toBe("$0.00");
  expect(sentLine(3174)).toBe("Sent to OpenRouter · 3.1 KB");
});

test("the statuses match Rust's", () => {
  const block = rust.slice(rust.indexOf("pub fn as_str"), rust.indexOf("pub fn parse"));
  const codes = [...block.matchAll(/=> "(\w+)"/g)].map((m) => m[1]);
  const all: SentStatus[] = ["prepared", "blocked", "sent", "response_received", "response_discarded", "delivery_unknown", "failed_before_send"];
  expect(codes).toEqual(all);
  expect(rust).toContain(`pub const NOTHING_SENT: &str = "Nothing was sent.";`);
  expect(rust).toContain(`pub const CANT_TELL: &str = "Nura can't tell whether OpenRouter got this request.";`);
});
