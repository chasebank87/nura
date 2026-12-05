// Every address in the app must point at a page. This reads the source and needs nothing running.
import { expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const files = (dir: string, ends: string[]) =>
  (readdirSync(join(root, dir), { recursive: true }) as string[])
    .filter((f) => ends.some((e) => f.endsWith(e)) && !f.includes("components/ui"))
    .map((f) => join(dir, f));
const read = (file: string) => readFileSync(join(root, file), "utf8");

const routes = files("src/routes", ["+page.svelte"]).map((f) => f.replace("src/routes", "").replace(/\/?\+page\.svelte$/, "") || "/");

/** A page that another part of the work adds. Remove a line once its page is here. */

/** Every place in the text, with `*` for a part that is filled in while running. */
export function targets(source: string): string[] {
  // Import paths, comments and drawings are not links. Neither are stylesheets.
  const text = source
    .replace(/<style[\s\S]*?<\/style>/g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/^\s*(import|export) .* from .*$/gm, "");
  const fill = (raw: string) => raw.replace(/\$?\{[^{}]*(?:\{[^{}]*\}[^{}]*)*\}/g, "*");
  const out: string[] = [];
  const found = [...text.matchAll(/(["'`])(\/(?:[A-Za-z*$][^\n]*?)?)\1/g)].map((m) => m[2]);
  // A link that starts with a value declared in the same file, such as href="{base}/new".
  for (const [, name, rest] of text.matchAll(/href="\{(\w+)\}(\/[^"]*)"/g)) {
    const declared = new RegExp(`const ${name} = \\$derived\\(\`([^\`]*)\`\\)|const ${name} = \`([^\`]*)\``).exec(text);
    if (!declared) throw new Error(`Can't follow ${name} in a link`);
    found.push((declared[1] ?? declared[2]) + rest);
  }
  for (let raw of found) {
    raw = fill(raw).replace(/[?#].*$/, "");
    // A conditional query string leaves a fill on the last word, such as /policies/new*.
    raw = raw.replace(/([a-z])\*$/, "$1");
    if (raw !== "/" && raw.endsWith("/")) raw += "*";
    if (/^\/[a-z*\-/]*$/.test(raw) && !raw.startsWith("/*")) out.push(raw);
  }
  return out;
}

/** A fixed word needs a page of that name, and a filled-in part needs a page that takes one. */
export function reaches(target: string): boolean {
  const want = target.split("/");
  return routes.some((route) => {
    const have = route.split("/");
    return have.length === want.length && have.every((part, i) => (part.startsWith("[") ? want[i] === "*" : want[i] === part));
  });
}

// Addresses that are not pages of the app.
const NOT_PAGES = /^\/(pdfjs|bin|tmp)\b/;

test("the reader finds every way a link is written", () => {
  expect(targets('<a href="/customers/{c.id}">')).toEqual(["/customers/*"]);
  expect(targets("goto(`/events/${id}/people/${entry.id}`)")).toEqual(["/events/*/people/*"]);
  expect(targets('goto(x ? `/a/${f("b")}` : "/policies/new?customer=1")')).toEqual(["/a/*", "/policies/new"]);
  expect(targets("const base = $derived(`/events/${e.id}/people`);\n<a href=\"{base}/new\">")).toEqual(["/events/*/people", "/events/*/people/new"]);
  expect(targets('["customers", "/customers/"]')).toEqual(["/customers/*"]);
  expect(targets("href={`/policies/new?a=1${b ? `&c=${d}` : \"\"}`}")).toContain("/policies/new");
  expect(reaches("/customers/nobody")).toBe(false);
  expect(reaches("/customers/*")).toBe(true);
  expect(reaches("/")).toBe(true);
});

test("every link and command points at a page that exists", () => {
  const missing: string[] = [];
  let seen = 0;
  for (const file of files("src", [".svelte", ".ts"])) {
    for (const target of targets(read(file))) {
      if (NOT_PAGES.test(target)) continue;
      seen++;
      // A shared start such as `/events/*/people` is a prefix of links, checked with its ending.
      const prefix = routes.some((r) => r.split("/").length > target.split("/").length && r.split("/").slice(0, target.split("/").length).every((p, i) => (p.startsWith("[") ? "*" : p) === target.split("/")[i]));
      const declaredOnly = prefix && new RegExp(`const \\w+ = (\\$derived\\()?\`${target.replaceAll("*", "\\$\\{[^}]*\\}")}\``).test(read(file));
      if (!reaches(target) && !declaredOnly) missing.push(`${file}: ${target}`);
    }
  }
  for (const [, target] of read("src-tauri/src/records/timeline.rs").matchAll(/format!\("(\/[^"]*)"/g)) {
    seen++;
    const filled = target.replace(/\{[^}]*\}/g, "*").replace(/[?#].*$/, "");
    if (!reaches(filled)) missing.push(`timeline.rs: ${filled}`);
  }
  expect(missing).toEqual([]);
  expect(seen).toBeGreaterThan(100);
});

test("every settings page is in the settings menu and shows it", () => {
  const places = read("src/lib/settings/places.svelte.ts");
  for (const dir of readdirSync(join(root, "src/routes/settings"), { withFileTypes: true })) {
    if (!dir.isDirectory()) continue;
    expect(places).toContain(`"/settings/${dir.name}"`);
    const page = `src/routes/settings/${dir.name}/+page.svelte`;
    expect(existsSync(join(root, page))).toBe(true);
    expect(`${dir.name} ${read(page).includes("<SettingsNav />")}`).toBe(`${dir.name} true`);
  }
});
