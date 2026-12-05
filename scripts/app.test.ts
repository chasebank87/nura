// Rules of the interface that need no window: drafts, undo, shortcuts, saved views and places.
import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { keep, recall } from "../src/lib/app/kept";
import { Pace } from "../src/lib/app/pace";
import { sectionOf } from "../src/lib/app/places";
import { isPlace, keepsPlace, newPage, Once, shortcut } from "../src/lib/app/shortcuts";
import { Undos } from "../src/lib/app/undos";
import { taken } from "../src/lib/app/taken";
import { addView, parseViews, sameView } from "../src/lib/app/views";
import { suggest } from "../src/lib/customers/county";
import { firm, following, questions } from "../src/lib/scan/questions";
import { centuries, deviceProblem, doubtText, markText, nextOpen, refused, whyLeft } from "../src/lib/scan/words";
import { startingAmount } from "../src/lib/plans/starting";

const root = join(import.meta.dir, "..");
const read = (file: string) => readFileSync(join(root, file), "utf8");
const sources = (readdirSync(join(root, "src"), { recursive: true }) as string[]).filter((f) => /\.(svelte|ts)$/.test(f) && !f.includes("components/ui")).map((f) => join("src", f));
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

test("a draft is saved at least once a second while typing never pauses", async () => {
  const start = Date.now();
  const at: number[] = [];
  const pace = new Pace(() => at.push(Date.now() - start));
  while (Date.now() - start < 2500) { pace.poke(); await wait(40); }
  expect(at.length).toBeGreaterThanOrEqual(2);
  at.reduce((before, now) => { expect(now - before).toBeLessThanOrEqual(1000); return now; }, 0);
  const saved = at.length;
  // The last change is saved too, and a stopped pace saves nothing.
  pace.poke();
  await wait(950);
  expect(at.length).toBe(saved + 1);
  pace.poke();
  pace.stop();
  await wait(950);
  expect(at.length).toBe(saved + 1);
});

test("undo goes back through every change and steps over one that is blocked", async () => {
  const blocked = new Set(["a"]);
  const done: string[] = [];
  const undos = new Undos(async (batch) => { if (blocked.has(batch)) throw { code: "conflict" }; done.push(batch); });
  for (const batch of ["a", "b", "c"]) undos.add({ batch, label: batch.toUpperCase() });
  expect(undos.list().map((c) => c.label)).toEqual(["C", "B", "A"]);
  expect(undos.undo("a")).rejects.toEqual({ code: "conflict" });
  await wait(0);
  expect(undos.list().length).toBe(3);
  expect(undos.last()?.batch).toBe("c");
  await undos.undo("c");
  blocked.clear();
  expect(undos.last()?.batch).toBe("b");
  await undos.undo("b");
  expect(undos.last()?.batch).toBe("a");
  await undos.undo("a");
  expect([done, undos.last(), undos.list()]).toEqual([["c", "b", "a"], undefined, []]);
});

test("two presses never undo one change twice", async () => {
  let runs = 0;
  const undos = new Undos(async () => { runs++; await wait(10); });
  undos.add({ batch: "a", label: "A" });
  expect(await Promise.all([undos.undo("a"), undos.undo("a")])).toEqual([true, false]);
  expect(runs).toBe(1);
});

test("the standard Mac shortcuts, with Command-Z left to text", () => {
  const press = (key: string, editing = false, more = {}) => shortcut({ key, metaKey: true, ctrlKey: false, altKey: false, shiftKey: false, ...more }, editing);
  expect(["k", "n", "s", "f", ",", "z"].map((k) => press(k))).toEqual(["palette", "new", "save", "find", "settings", "undo"]);
  expect([press("z", true), press("s", true), press("q"), press("n", false, { metaKey: false }), press("l", false, { ctrlKey: true }), press("z", false, { shiftKey: true })]).toEqual([null, "save", null, null, null, null]);
  expect([newPage("/policies/p1"), newPage("/customers"), newPage("/"), newPage("/settings/trash")]).toEqual(["/policies/new", "/customers/new", null, null]);
  const once = new Once();
  expect([once.allow("new", 0), once.allow("new", 100), once.allow("undo", 100), once.allow("new", 200)]).toEqual([true, false, true, true]);
});

test("only an address inside the app is opened after an unlock", () => {
  for (const good of ["/", "/customers/c1?tab=Policies", "/documents/new?kind=customer&title=Ann%20B"]) expect(isPlace(good)).toBe(true);
  for (const bad of [null, "", "https://example.com", "//example.com", "/\\example.com", "customers", "/a b", 3]) expect(isPlace(bad)).toBe(false);
});

test("a new page starts at the top, and a tab or Back does not", () => {
  expect(keepsPlace("link", "/settings/backup", "/customers")).toBe(false);
  expect(keepsPlace("goto", "/customers/c1", "/customers/c1")).toBe(true);
  expect(keepsPlace("popstate", "/policies/p1", "/customers")).toBe(true);
  // SvelteKit's own rule decides which position comes back.
  expect(read("src/routes/+layout.svelte")).toContain("export const snapshot");
});

test("places", () => {
  expect(sectionOf("/customers/c1")).toEqual({ name: "Customers", to: "/customers", known: true });
  expect(sectionOf("/")).toEqual({ name: "Today", to: "/", known: true });
  expect(sectionOf("/customersx").known).toBe(false);
});

test("lists keep what they showed, and saved views survive bad text", () => {
  expect(recall("list:x")).toBeUndefined();
  keep("list:x", { text: "a" });
  expect(recall<{ text: string }>("list:x")).toEqual({ text: "a" });
  const one = addView([], " Warren leads ", { text: "w" });
  const two = addView(addView(one, "Other", { text: "o" }), "warren LEADS", { text: "new" });
  expect(two).toEqual([{ label: "Other", state: { text: "o" } }, { label: "warren LEADS", state: { text: "new" } }]);
  expect(parseViews(JSON.stringify(two))).toEqual(two);
  for (const bad of [null, "", "{", "{}", "[1, null, {}]", '[{"label":"x"}]']) expect(parseViews(bad)).toEqual([]);
  expect(sameView({ a: 1 }, { a: 1 })).toBe(true);
});

test("a typed ZIP fills in one county, asks for several and leaves a choice alone", () => {
  expect(suggest(["39165"], "", "")).toBe("39165");
  expect(suggest(["39113", "39165"], "", "")).toBeNull();
  // A county that an earlier ZIP filled in goes away. One the user chose stays.
  expect(suggest(["39113", "39165"], "39061", "39061")).toBe("");
  expect(suggest([], "39061", "39061")).toBe("");
  expect(suggest(["39165"], "39061", "39061")).toBe("39165");
  expect(suggest(["39165"], "39061", "")).toBeNull();
  expect(suggest(["39165"], "39165", "39165")).toBeNull();
});

test("every formula has a name in words", () => {
  const rust = read("src-tauri/src/records/reports/mod.rs");
  const arms = (name: string) => new RegExp(`fn ${name}\\(formula[\\s\\S]*?\\n\\}`).exec(rust)![0];
  const codes = [...arms("how").matchAll(/^ {8}"(\w+)" =>/gm)].map((m) => m[1]);
  expect(codes.length).toBeGreaterThan(20);
  for (const code of codes) expect(arms("formula_name")).toMatch(new RegExp(`^ {8}"${code}" => "[A-Z]`, "m"));
  // The interface shows the name, and never the code.
  for (const file of sources.filter((f) => f.includes("reports") && f.endsWith(".svelte"))) expect(read(file)).not.toMatch(/\{f\.formula\}/);
});

test("a plan amount that nobody checked starts empty on a policy", () => {
  const plan = { default_commission: 500, default_residual: 0, review: "[]" };
  const start = (p: typeof plan) => [startingAmount(p, "default_commission"), startingAmount(p, "default_residual")];
  expect(start(plan)).toEqual([500, 0]);
  expect(start({ ...plan, review: '["default_commission_unverified","premium_unverified"]' })).toEqual([null, 0]);
  expect(start({ ...plan, review: '["copied","default_residual_unverified"]' })).toEqual([500, null]);
  expect(start({ ...plan, default_commission: -1 })).toEqual([null, 0]);
  expect(read("src/lib/policies/PolicyForm.svelte")).not.toMatch(/moneyInput\(plan\./);
});

test("every kind that can't be restored has its own words", () => {
  const rust = read("src-tauri/src/records/trash.rs");
  const body = /pub fn collision[\s\S]*?\n\}/.exec(rust)![0];
  // The codes Rust reports: those of rows that stay, and the one for a seat that lost its customer.
  const kinds = new Set([...body.matchAll(/^ +"(\w+)",$|Stays\("(\w+)"\)|Without\([^\n]*, "(\w+)"\)/gm)].map((m) => m[1] ?? m[2] ?? m[3]));
  expect([...kinds].sort()).toEqual(["customer", "customer_interest", "document_link", "event_policy", "policy_residual", "task"]);
  const general = taken(undefined);
  for (const kind of kinds) expect(taken(kind)).not.toBe(general);
});

test("problems that only this app can have are put in words", () => {
  const call = read("src/lib/app/call.ts");
  for (const code of ["duplicate", "partial_left", "busy"]) expect(call).toContain(`case "${code}":`);
  for (const file of ["settings/Notices", "app/Island"]) expect(read(`src/lib/${file}.svelte`)).toContain('"damaged_documents"');
  const line = sources.map(read).filter((text) => text.includes("No partial file was left behind"));
  expect(line.length).toBe(1);
  expect(line[0]).toContain('{left ? "" : " No partial file was left behind."}');
});

test("every page has a main heading, whatever it shows", () => {
  const heading = /<Hero|<h1|heading="h1"/;
  const titled = (file: string, depth = 3): boolean => {
    const text = read(file);
    if (heading.test(text)) return true;
    if (!depth) return false;
    const found = [...text.matchAll(/import \w+ from "(\$lib|\.)\/([\w/]+\.svelte)"/g)].map((m) => (m[1] === "." ? join(file, "..", m[2]) : join("src/lib", m[2])));
    return found.filter((f) => !/app\/(Section|Empty)\.svelte$/.test(f)).some((f) => titled(f, depth - 1));
  };
  const pages = sources.filter((f) => f.endsWith("+page.svelte"));
  expect(pages.length).toBeGreaterThan(50);
  expect(pages.filter((f) => !titled(f))).toEqual([]);
  // Something that takes the place of a whole page has the heading itself.
  const gone = /<Empty mood="worry"[^>]*title="This (proof|person|policy|figure)/;
  for (const file of sources) for (const line of read(file).split("\n")) if (gone.test(line)) expect(`${file} ${line.includes('heading="h1"')}`).toBe(`${file} true`);
});

test("every save offers undo, and dialogs with input ignore outside clicks", () => {
  let saves = 0;
  for (const file of sources) {
    const text = read(file);
    for (const m of text.matchAll(/form\.submit\(/g)) {
      saves++;
      let at = m.index + m[0].length;
      for (let depth = 1; depth; at++) depth += text[at] === "(" ? 1 : text[at] === ")" ? -1 : 0;
      // The last argument says what was saved, and the form offers undo with it.
      expect(`${file} ${/,\s*[^,]*"[^"]*"\s*\)$/.test(text.slice(m.index, at))}`).toBe(`${file} true`);
    }
  }
  expect(saves).toBeGreaterThan(12);
  expect(read("src/lib/app/Ask.svelte")).toContain('interactOutsideBehavior={children ? "ignore" : "close"}');
});

test("deleting a record with links always counts them first", () => {
  for (const file of ["policies/PolicyPage", "plans/PlanPage", "tasks/TaskDetail", "activities/ActivityDetail"]) expect(read(`src/lib/${file}.svelte`)).toContain("<DeleteAsk bind:open={deleting}");
  expect(read("src/lib/app/DeleteAsk.svelte")).toContain("disabled={!links}");
});

test("scrolling and clicking count as use", () => {
  const shell = read("src/lib/app/Shell.svelte");
  for (const name of ["onpointermove", "onpointerdowncapture", "onwheelcapture"]) expect(shell).toContain(`${name}={active}`);
});

test("Nura's head stays smooth", () => {
  expect(read("src/lib/nura/Nura.svelte")).not.toContain("M62 18Q60 25");
  expect(read("packaging/icon.svg")).not.toContain("M62 18Q60 25");
});

test("every place agrees on the version that a tag releases", () => {
  const version = JSON.parse(read("src-tauri/tauri.conf.json")).version;
  expect(JSON.parse(read("package.json")).version).toBe(version);
  expect(read("src-tauri/Cargo.toml")).toMatch(new RegExp(`^\\[package\\][^\\[]*^version = "${version.replace(/\./g, "\\.")}"$`, "m"));
});

test("every place agrees on the oldest macOS", () => {
  const oldest = JSON.parse(read("src-tauri/tauri.conf.json")).bundle.macOS.minimumSystemVersion;
  expect(read("src-tauri/.cargo/config.toml")).toContain(`MACOSX_DEPLOYMENT_TARGET = { value = "${oldest}"`);
  const swift = [...read("src-tauri/build.rs").matchAll(/apple-macosx([\d.]+)/g)].map((m) => m[1]);
  expect(swift.length).toBeGreaterThan(0);
  expect(swift.every((v) => v === oldest)).toBe(true);
});

test("a two-digit year offers only dates that can be", () => {
  expect(centuries("07/04/49", "2026-12-03")).toEqual(["1949-07-04"]);
  expect(centuries("7-4-19", "2026-12-03")).toEqual(["1919-07-04", "2019-07-04"]);
  expect(centuries("2/29/00", "2026-12-03")).toEqual(["2000-02-29"]);
  for (const bad of ["07/04/1949", "13/40/49", "O7/04/49", ""]) expect(centuries(bad, "2026-12-03")).toEqual([]);
});

test("after a decision the review goes on with the next open record", () => {
  const list = (["open", "approved", "open", "skipped"] as const).map((state, i) => ({ id: String(i), state }));
  expect([nextOpen(list, "0"), nextOpen(list, "2"), nextOpen(list, "gone")]).toEqual(["2", "0", "0"]);
  expect(nextOpen(list.filter((r) => r.state !== "open"), "1")).toBeNull();
});

test("every mark, doubt, refusal and left-out line of a scan is put in words", () => {
  const variants = (file: string, name: string) => [...new RegExp(`pub enum ${name} \\{([\\s\\S]*?)\\n\\}`).exec(read(`src-tauri/src/scan/${file}`))![1].matchAll(/^ {4}([A-Z]\w+),$/gm)].map((m) => m[1].replace(/(?!^)[A-Z]/g, (c) => `_${c}`).toLowerCase());
  const marks = variants("fields.rs", "Mark");
  expect(marks.length).toBeGreaterThan(10);
  for (const mark of marks) expect([mark, markText(mark, "phone")]).not.toEqual([mark, markText("nothing", "phone")]);
  for (const doubt of variants("layout.rs", "Doubt")) expect(doubtText[doubt]).toBeTruthy();
  for (const why of variants("layout.rs", "Why")) expect(whyLeft[why as "title"]).toBeTruthy();
  for (const [, code] of read("src-tauri/src/scan/commands.rs").matchAll(/refused\("(\w+)"\)/g)) expect(refused[code]).toBeTruthy();
  for (const file of ["macos", "ios"]) {
    for (const [, code] of read(`src-tauri/swift/${file}/ScanDevices.swift`).matchAll(/(?:end\(|problem = |setOpen\(false, )"(\w+)"/g)) expect(deviceProblem[code]).toBeTruthy();
  }
});

test("the allowance is never in an export that nobody chose it for", () => {
  // It can suggest a health condition. The columns that start ticked leave it out.
  expect(read("src/lib/reports/ExportList.svelte")).toContain('!["notes", "birth_date", "allowance", "allowance_on"].includes(key)');
});

test("a person's open questions come in order and lead to the next one", () => {
  const value = (field: string, marks: string[] = [], settled = false) => ({ field, read: "x", value: "x", marks, settled, edited: false, reordered: false, others: [], spots: [] });
  const line = (id: string, reads: ReturnType<typeof value>[], more = {}) => ({ id, reads, doubts: [], seen: false, checked: false, open: 0, choice: { action: null, target: null, fields: [] }, existing: null, repeat: null, wants: true, spots: [], ...more });
  const person = {
    id: "p", state: "open" as const, reads: [value("name"), value("email", ["cut_off"]), value("phone", ["disagree"], true)], doubts: [], seen: false, checked: false, likely: [], action: null, target: null, fields: [], cells: [], carrier: "C",
    lines: [line("a", [value("end_date", ["missing"])]), line("b", [value("product", ["disagree"])], { wants: false }), line("c", [value("sale_date", ["disagree"])], { repeat: "Ada" })], offers: [{ id: "o", name: "Ada" }], apart: [],
  };
  const all = questions(person);
  expect(all.map((q) => q.id)).toEqual(["offer:o", ":email", "a:end_date", "c:repeat", "c:sale_date"]);
  expect(following(all, all.filter((q) => q.id !== ":email"), ":email")?.id).toBe("a:end_date");
  expect(following(all, [all[0]], "c:sale_date")?.id).toBe("offer:o");
  expect(firm(value("end_date", ["missing"]))).toBe(true);
  expect(firm(value("email", ["cut_off"]))).toBe(false);
});

test("the version macOS shows is the release version without its pre-release part", () => {
  const version: string = JSON.parse(read("src-tauri/tauri.conf.json")).version;
  const shown = /<key>CFBundleShortVersionString<\/key>\s*<string>([^<]+)<\/string>/.exec(read("src-tauri/Info.plist"))?.[1];
  expect(shown).toBe(version.split("-")[0]);
  expect(shown).toMatch(/^\d+\.\d+\.\d+$/);
});
