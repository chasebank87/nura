// What Settings says about the OpenRouter key, checked against the codes Rust can give. Every value is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expiryText, limitText, NO_KEY, OFF, refusalText, REMIND, resetText, statusFailureText, TOTAL, type Refusal } from "../src/lib/ai/key";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const rust = read("src-tauri/src/ai/key.rs");

test("a limit with no reset is the key's total limit", () => {
  expect(TOTAL).toBe("Total limit for this key");
  expect(resetText(null)).toBe("Total limit for this key");
  expect(resetText("monthly")).toBe("Resets monthly");
  expect(limitText({ limit: 5, limit_remaining: 4.25, limit_reset: null, expires_at: null })).toBe("$5.00 limit, $4.25 left. Total limit for this key");
  expect(limitText({ limit: 10, limit_remaining: null, limit_reset: "weekly", expires_at: null })).toBe("$10.00 limit. Resets weekly");
  expect(limitText({ limit: null, limit_remaining: null, limit_reset: null, expires_at: null })).toBe("No spend limit on this key");
});

test("expiry reads as a date, or says the key doesn't expire", () => {
  expect(expiryText(null)).toBe("Doesn't expire");
  expect(expiryText("not a date")).toBe("Doesn't expire");
  expect(expiryText("2027-12-01T12:00:00Z")).toBe("Expires December 1, 2027");
});

test("every refusal Rust can give has its own words, and each says nothing was saved", () => {
  const block = rust.slice(rust.indexOf("pub enum Refusal"), rust.indexOf("pub struct Limits"));
  const codes = [...block.matchAll(/^\s+([A-Z]\w+),$/gm)].map((m) => m[1].replace(/[A-Z]/g, (c, at) => `${at ? "_" : ""}${c.toLowerCase()}`));
  expect(codes).toEqual(["unreadable", "not_started", "bad_code", "bad_key", "management_key", "unreachable", "keychain"]);
  const texts = new Set(codes.map((c) => refusalText(c as Refusal)));
  expect(texts.size).toBe(codes.length);
  for (const text of texts) expect(text.endsWith(" Nothing was saved.")).toBe(true);
  expect(refusalText("management_key")).toContain("management key");
  expect(refusalText("bad_code")).toContain("expires after 10 minutes");
});

test("a request with no key gets the no-key words", () => {
  expect(statusFailureText("no_key")).toBe(NO_KEY);
  expect(NO_KEY).toBe("There's no OpenRouter key on this Mac. Add one in Settings.");
  expect(statusFailureText("bad_key")).toBe("This key no longer works. Add a new one in Settings.");
  expect(OFF).toBe("Nura won't contact OpenRouter. Your insight cards and conversations stay.");
  expect(REMIND).toContain("a year ago");
});

test("the key field forgets the text and never shows a key", () => {
  const source = read("src/lib/ai/KeyConnect.svelte");
  expect(source).toContain('type="password"');
  expect(source).toContain('autocomplete="off"');
  // The field is emptied before the call goes out.
  expect(source.indexOf('pasted = "";')).toBeLessThan(source.indexOf('call<Saving>("ai_key_save"'));
  // Copy names the device through `here`, never "Mac".
  expect(source).not.toMatch(/\bMac\b/);
  expect(read("src/lib/ai/key.ts")).not.toMatch(/\bMac\b/);
});

test("Remove key says so only when the Keychain item is gone", () => {
  const source = read("src/lib/ai/KeyConnect.svelte");
  const remove = source.slice(source.indexOf("async function remove"));
  expect(remove).toMatch(/if \(await call<boolean>\("ai_key_remove"\)\)/);
  expect(remove).toContain("couldn't remove the key");
});
