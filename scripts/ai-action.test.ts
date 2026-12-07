// The confirmation dialog for Nura's actions (spec §7.4): what it says, who it lists and what each button does. Every
// name and id is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { CHECK_FIRST, canConfirm, confirmLabel, effect, leftOut, leftOutLine, quickLog, reasonLabel, saveCall, title, waits, type Pending, type Tool } from "../src/lib/ai/action";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const spec = read(".scratch/nura-ai/spec.md");
const ids = (prefix: string, n: number) => Array.from({ length: n }, (_, i) => `${prefix}${i}`);

const tasks = (groups: Record<string, string[]>): Pending => ({
  call: "call-1",
  tool: "create_tasks",
  args: { target: "s_abcdef", title: "Check in", due: "2027-05-10", purpose: "follow_up", channel: "call" },
  groups: Object.entries(groups).map(([group, list]) => ({ group, kind: "customer", ids: list })),
  prefill: null,
  file: null,
  epoch: 4,
});

test("the left-out line reads as spec §7.4 words it", () => {
  const p = tasks({ included: ids("c", 14), do_not_contact: ids("d", 2), unknown: ["u0"], channel: [], check_first: ["n0"] });
  expect(leftOutLine(p)).toBe("3 people left out: no permission or do not contact.");
  expect(spec).toContain('"3 people left out: no permission or do not contact."');
  expect(leftOutLine(tasks({ included: ["c0"], denied: ["x"] }))).toBe("1 person left out: no permission.");
  expect(leftOutLine(tasks({ included: ids("c", 3), do_not_contact: [] }))).toBeNull();
  // "Check before contacting" has its own list, never in the left-out count.
  expect(leftOut(p).map((g) => g.group)).toEqual(["do_not_contact", "unknown"]);
  expect(CHECK_FIRST).toBe("Check before contacting");
  expect(spec).toContain(`"${CHECK_FIRST}"`);
  expect(leftOutLine(tasks({ included: [], oep: ["o0"], duplicate: ["d0"] }))).toBe(
    "2 people left out: may have changed plans in the annual enrollment period or already have this task.",
  );
});

test("the effect counts what is included, with the real title and day", () => {
  const p = tasks({ included: ids("c", 14) });
  expect(effect(p)).toMatch(/^Adds the task “Check in” for 14 people, due .*2027\.?$/);
  expect(effect(tasks({ included: ["c0"] }))).toContain("for 1 person");
  expect(effect(tasks({ included: [] }))).toBe("No one in this list can get this task.");
  expect(canConfirm(tasks({ included: [] }))).toBe(false);
  expect(canConfirm(p)).toBe(true);
});

test("every action has a title and a button in plain words", () => {
  const all: Tool[] = ["create_tasks", "save_insight", "log_activity", "complete_tasks", "reschedule_tasks", "export_list", "export_mailing", "export_report_pdf"];
  for (const tool of all) {
    for (const text of [title(tool), confirmLabel(tool)]) {
      expect(text.length).toBeGreaterThan(0);
      expect(text).not.toMatch(/[!_]/);
    }
  }
  for (const reason of ["do_not_contact", "channel", "unknown", "unverified", "denied", "duplicate", "oep", "former_member"]) {
    expect(reasonLabel(reason)).not.toContain("_");
  }
});

test("an export saves through the command the page already has, with what Rust worked out", () => {
  const mailing: Pending = { ...tasks({ included: ["m0", "m1"] }), tool: "export_mailing", args: { target: "s_abcdef" }, file: { ids: ["m0", "m1"] } };
  expect(saveCall(mailing)).toEqual({ command: "mailing_export", args: { ids: ["m0", "m1"] } });
  const list: Pending = { ...mailing, tool: "export_list", file: { list: "customers", ids: ["c0"], columns: ["name"] } };
  expect(saveCall(list)).toEqual({ command: "export_list", args: { wanted: { list: "customers", ids: ["c0"], columns: ["name"] }, passphrase: null } });
  const report: Pending = { ...mailing, tool: "export_report_pdf", groups: [], file: { report: "overview", from: "2026-11-01", to: "2026-11-30", group: "plan_type", status: null } };
  expect(saveCall(report)?.command).toBe("report_pdf");
  expect(effect(report)).toContain("Overview report");
  expect(saveCall(tasks({ included: ["c0"] }))).toBeNull();
});

test("log_activity opens Quick Log filled in, and the user types the notes", () => {
  const p: Pending = {
    ...tasks({}),
    tool: "log_activity",
    groups: [],
    prefill: { customer: "c0", event: "", type_id: "at-call", date: "2026-12-04", follow_date: "2026-12-12" },
  };
  expect(quickLog(p)).toEqual({ to: { customer: "c0", policy: "", event: "" }, given: { type_id: "at-call", date: "2026-12-04", follow_date: "2026-12-12" } });
  expect(quickLog(tasks({}))).toBeNull();
  const sheet = read("src/lib/activities/QuickLog.svelte");
  // log_activity gives no notes, so the form starts empty; only a comparison card fills them in.
  expect(sheet).toContain('notes: first?.notes ?? ""');
  expect(sheet).toContain("onsaved?.()");
});

test("the panel opens the dialog only while an action waits, and Confirm carries the lock epoch", () => {
  expect(waits({ code: "waiting" })).toBe(true);
  expect(waits({ code: "broke" })).toBe(false);
  expect(waits(null)).toBe(false);
  const dialog = read("src/lib/ai/Action.svelte");
  expect(dialog).toContain('call<string | null>("ai_confirm", { conversation, confirmed, epoch: pending.epoch })');
  expect(dialog).toContain('call<Pending | null>("ai_pending"');
  expect(dialog).toContain('"ai_labels"');
  const panel = read("src/lib/ai/Panel.svelte");
  expect(panel).toContain("<Action {conversation}");
});
