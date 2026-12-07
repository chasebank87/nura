// The draft review sheet and Settings › Draft details (spec §7.4, §10.6, §11.2). Every name and number is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { canConfirm, confirmLabel, effect, title, type Pending } from "../src/lib/ai/action";
import { canCopy, countLine, countOk, draftEffect, draftRequest, draftText, findingLine, flagKey, openFlags, type Draft } from "../src/lib/ai/draft";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const spec = read(".scratch/nura-ai/spec.md");

const draft = (over: Partial<Draft> = {}): Draft => ({
  customer: "c1",
  name: "Ann Example",
  body: "Hi Ann, see you at the library.",
  opt_out: "Reply to let me know if you'd rather not get these emails.",
  disclaimer: "We do not offer every plan available in your area.",
  marketing: null,
  reminders: [],
  blocks: [],
  flags: [],
  ...over,
});

const pending = (included: string[]): Pending => ({
  call: "call-1",
  tool: "draft_message",
  args: { target: "s_abcdef", channel: "email", purpose: "educational", template: "Hi {first_name}" },
  groups: [{ group: "included", kind: "customer", ids: included }, { group: "unknown", kind: "customer", ids: ["u0"] }],
  prefill: null,
  file: { ids: included, channel: "email", purpose: "educational", template: "Hi {first_name}" },
  epoch: 2,
});

test("the dialog says what a draft does and that Nura never sends it", () => {
  const p = pending(["c1", "c2"]);
  expect(title("draft_message")).toBe("Review drafts");
  expect(confirmLabel("draft_message")).toBe("Done");
  expect(effect(p)).toBe("An email for 2 people, filled in on this device. Nura doesn't send drafts. Copy each one when it's ready.");
  expect(draftEffect("letter", 1)).toBe("A letter for 1 person, filled in on this device. Nura doesn't send drafts. Copy each one when it's ready.");
  expect(draftEffect("call_prep", 0)).toBe("No one in this list can get this call checklist.");
  expect(canConfirm(p)).toBe(true);
  expect(canConfirm(pending([]))).toBe(false);
  expect(draftRequest(p.file)).toEqual({ ids: ["c1", "c2"], channel: "email", purpose: "educational", template: "Hi {first_name}", comparison: null });
  expect(draftRequest(null)).toBeNull();
});

test("a blocked draft can't be copied, and flags can be dismissed", () => {
  const block = { rule: "phone", quote: "1-800-555-0100", note: "Only your phone, 1-800-MEDICARE and its TTY number can be in a draft.", citation: "42 CFR 422.2264(a)" };
  expect(canCopy(draft({ blocks: [block] }))).toBe(false);
  expect(findingLine(block)).toBe("“1-800-555-0100”: Only your phone, 1-800-MEDICARE and its TTY number can be in a draft.");
  const flag = { rule: "superlative", quote: "best", note: "Words like best, lowest or #1 need a source.", citation: "x" };
  const d = draft({ flags: [flag] });
  expect(canCopy(d)).toBe(true);
  // An edit the lint hasn't checked yet keeps Copy off, even when the old text had no block.
  expect(canCopy(d, new Set(["c1"]))).toBe(false);
  expect(canCopy(d, new Set(["c2"]))).toBe(true);
  expect(openFlags(d, new Set())).toHaveLength(1);
  expect(openFlags(d, new Set([flagKey(d, flag)]))).toHaveLength(0);
});

test("the copied text holds the opt-out line and the disclaimer, and call prep is a checklist", () => {
  expect(draftText(draft())).toBe(
    "Hi Ann, see you at the library.\n\nReply to let me know if you'd rather not get these emails.\n\nWe do not offer every plan available in your area.",
  );
  expect(spec).toContain('"Reply to let me know if you\'d rather not get these emails."');
  const prep = draft({ opt_out: null, disclaimer: null, reminders: ["Read the TPMO disclaimer before discussing any benefits."], body: "Ask about the card\nConfirm the pharmacy" });
  expect(draftText(prep)).toBe("- Read the TPMO disclaimer before discussing any benefits.\n- Ask about the card\n- Confirm the pharmacy");
  expect(spec).toContain('"Read the TPMO disclaimer before discussing any benefits."');
});

test("Settings' TPMO rows", () => {
  expect(countOk("39061", "3", "12")).toBe(true);
  expect(countOk("39061", "0", "12")).toBe(false);
  expect(countOk("", "3", "12")).toBe(false);
  expect(countOk("39061", "3", "")).toBe(false);
  expect(countLine({ county_fips: "39061", county: "Hamilton County, OH", organizations: 1, plans: 1, represents_all: true })).toBe("1 organization, 1 plan, every organization");
  expect(countLine({ county_fips: "39061", county: "Hamilton County, OH", organizations: 3, plans: 12, represents_all: false })).toBe("3 organizations, 12 plans");
});
