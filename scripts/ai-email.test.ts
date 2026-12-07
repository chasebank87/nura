// Emailing a report (Nura assistant spec §7.7): what the dialog starts with, what goes to Rust and what each page
// shows. Every id is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { confirmLabel, saveCall, title, type Pending } from "../src/lib/ai/action";
import { CLIENT_FIELDS, HEALTH, INCLUDE, chosen, forRetirement, fromFile, fromReport, preselected } from "../src/lib/reports/email";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const spec = read(".scratch/nura-ai/spec.md");

test("notes and activities are labelled and never preselected", () => {
  expect(CLIENT_FIELDS.map(([key]) => key)).toEqual(["phone", "email", "address", "birth_date", "notes", "activities"]);
  for (const [key, , hint] of CLIENT_FIELDS) expect(hint).toBe(["notes", "activities"].includes(key) ? HEALTH : "");
  expect(spec).toContain(`"${HEALTH}"`);
  expect(spec).toContain(`"${INCLUDE}"`);
  expect(preselected(["phone", "notes", "activities", "birth_date", 4])).toEqual(["phone", "birth_date"]);
});

test("Nura's fields only preselect: the client list starts off and its fields count only once it's on", () => {
  const base = fromFile({ report: "plan_retirement", plan: "plan-9", fields: ["phone", "email"], clients: true, to_self: false })!;
  expect(base.clients).toBe(false);
  expect(chosen(base, false, base.fields)).toMatchObject({ clients: false, fields: [] });
  expect(chosen(base, true, ["email", "notes"])).toMatchObject({ clients: true, fields: ["email", "notes"] });
  // Unchecking a preselected field takes it out.
  expect(chosen(base, true, ["email"]).fields).toEqual(["email"]);
  expect(chosen(forRetirement("plan-9"), false, [])).toMatchObject({ report: "plan_retirement", plan: "plan-9", clients: false });
});

test("the six reports carry their days and never a client list", () => {
  const request = { report: "mix" as const, from: "2026-11-01", to: "2026-11-30", group: "carrier", status: "in_force" };
  const email = fromReport(request);
  expect(email).toMatchObject({ ...request, plan: null, to_self: false });
  expect(chosen(email, true, ["phone"])).toMatchObject({ clients: false, fields: [] });
});

test("Confirm opens Mail with the user's choice, and the retirement export takes only picked fields", () => {
  const p: Pending = {
    call: "call-1", tool: "email_report", args: {}, groups: [], prefill: null, epoch: 2,
    file: { report: "plan_retirement", from: null, to: null, group: null, status: null, plan: "plan-9", clients: false, fields: ["phone"], to_self: true },
  };
  expect(saveCall(p, { clients: false, fields: ["phone"] })).toEqual({
    command: "report_email",
    args: { request: { report: "plan_retirement", from: null, to: null, group: null, status: null, plan: "plan-9", clients: false, fields: [], to_self: true } },
  });
  expect(saveCall(p, { clients: true, fields: ["birth_date", "phone"] })?.args.request).toMatchObject({ clients: true, fields: ["phone", "birth_date"] });
  const exported: Pending = { ...p, tool: "export_retirement_pdf", file: { plan: "plan-9" } };
  expect(saveCall(exported, { clients: true, fields: ["notes", "phone"] })).toEqual({ command: "retirement_pdf", args: { plan: "plan-9", fields: ["phone", "notes"] } });
  expect(saveCall(exported)).toEqual({ command: "retirement_pdf", args: { plan: "plan-9", fields: [] } });
  expect([title("email_report"), confirmLabel("email_report")]).toEqual(["Email a report", "Open Mail"]);
});

test("the Reports page and the retirement report each have an Email button, with no assistant check", () => {
  const reports = read("src/routes/reports/+page.svelte");
  expect(reports).toContain("<EmailReport base={fromReport(request)} /><ExportPdf");
  expect(read("src/routes/reports/retirement/[id]/+page.svelte")).toContain("<EmailReport base={forRetirement(id)} />");
  const button = read("src/lib/reports/EmailReport.svelte");
  expect(button).toContain('call<Outcome>("report_email"');
  expect(button).toContain('"report_email_fallback"');
  expect(button).not.toMatch(/ai_|enabled/);
  const body = read("src/lib/reports/EmailBody.svelte");
  expect(body).toContain('"report_email_dialog"');
  expect(body).toContain("shown.policy_note");
});

test("Open Mail waits for words that match the choice, so the consent rule is never missing", () => {
  const body = read("src/lib/reports/EmailBody.svelte");
  // A failed refresh drops the old words, which disables Open Mail, and an older answer never overwrites a newer one.
  const failed = body.slice(body.indexOf("} catch (error) {"));
  expect(failed).toMatch(/if \(mine !== asked\) return;[\s\S]*shown = null;/);
  // The switch stays while the words reload, so the user can turn the client list off again.
  expect(body).toContain('{#if base.report === "plan_retirement"}');
  const button = read("src/lib/reports/EmailReport.svelte");
  const start = button.slice(button.indexOf("function start()"), button.indexOf("async function send()"));
  expect(start).toContain("shown = null;");
});
