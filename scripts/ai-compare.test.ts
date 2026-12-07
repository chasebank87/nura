// The plan comparison card: its copy, the three buttons, the county picker and the switch. Every plan and name is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ASK_NEW, DRAFT, PICK, SNP_SWITCH, assessed, followUp, hiddenLine, quickLog, saveLabel, type Card } from "../src/lib/ai/comparison";
import { draftRequest } from "../src/lib/ai/draft";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");

const NOTES = "Plan comparison on December 5, 2026\nPreparation only, not discussed with the client. Drugs, doctors and pharmacies not checked.";

const card = (over: Partial<Card> = {}): Card => ({
  id: "cmp-1", conversation: "talk", state: "ranked", customer: "john", person: "John", year: 2027, county: "Hamilton County, OH",
  counties: [], header: "Ranked on CMS figures for Hamilton County, OH, without drugs, doctors or pharmacies.", criteria: ["Low MOOP", "Dental"],
  include_snp: false, hidden_snp: 1, plans: [], current: null, health: "", health_link: "https://www.medicare.gov/plan-compare",
  strip: { preparation: "", soa_on_file: false, soa: "", checklist: [], checklist_note: "", not_advice: "" }, message: null,
  log: { customer: "john", type_id: "at-plan-comparison", type_name: "Plan comparison", date: "2026-12-05", notes: NOTES },
  follow_up: { ids: ["john"], channel: "email", purpose: "plan_information", template: "Hi {first_name},\n\n{compared_plans}", comparison: "cmp-1" },
  ...over,
});

test("the three buttons and the switch say what the spec says", () => {
  expect(ASK_NEW).toBe("Ask about plans in a new conversation");
  expect(saveLabel("John")).toBe("Save to John's record");
  expect(DRAFT).toBe("Draft a follow-up");
  expect(SNP_SWITCH).toBe("Include special needs plans");
  expect(PICK).toBe("Rank plans");
  expect(hiddenLine(1)).toBe("1 special needs plan left out.");
  expect(hiddenLine(0)).toBe("");
});

test("Save opens Quick Log with the Plan comparison type and Rust's notes, and Draft asks for the comparison's table", () => {
  const log = quickLog(card())!;
  expect(log.to).toEqual({ customer: "john", policy: "", event: "" });
  expect(log.given.type_id).toBe("at-plan-comparison");
  expect(log.given.nura).toBe(true);
  expect(log.given.notes.endsWith("Preparation only, not discussed with the client. Drugs, doctors and pharmacies not checked.")).toBe(true);
  const draft = followUp(card())!;
  expect(draft.purpose).toBe("plan_information");
  expect(draft.comparison).toBe("cmp-1");
  expect(draftRequest({ ...draft })?.comparison).toBe("cmp-1");
  // A card still waiting for a county, or for a client in Trash, has neither.
  expect(quickLog(card({ state: "pick_county" }))).toBeNull();
  expect(followUp(card({ state: "unavailable" }))).toBeNull();
});

test("the needs assessment is complete only with eligibility, providers, drugs and pharmacy", () => {
  expect(assessed(new Set(["Eligibility", "Providers", "Drugs"]))).toBe(false);
  expect(assessed(new Set(["Eligibility", "Providers", "Drugs", "Pharmacy"]))).toBe(true);
});

test("the card renders from tokens and show(), and its buttons send nothing to Nura", () => {
  const view = read("src/lib/ai/Comparison.svelte");
  expect(view).not.toContain("ai_send");
  expect(view).toContain('call<string>("ai_comparison_public")');
  expect(view).toContain("panel.pick(");
  expect(view).toContain("<QuickLog to={log.to} given={log.given}");
  expect(view).toContain("<Drafts request={draft} />");
  expect(view).toContain('call<Card>("ai_comparison_county", { id, countyFips: county })');
  expect(view).toContain("<Switch checked={c.include_snp}");
  expect(view).toContain("<SourceChip conversation={c.conversation} handle={f.source} year={f.year} />");
  expect(read("src/lib/ai/Token.svelte")).toContain('shown.kind === "comparison"');
  expect(read("src/lib/ai/ShowBox.svelte")).toContain('view.kind === "comparisons"');
  // In a public_only conversation the @ picker is off.
  expect(read("src/lib/ai/Composer.svelte")).toContain("if (!m || publicOnly) return void (hits = []);");
  expect(read("src/lib/activities/QuickLog.svelte")).toContain("activities.save(null, filled(v), null, follow, first?.nura ?? false)");
});
