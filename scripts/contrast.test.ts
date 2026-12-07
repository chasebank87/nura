// WCAG 2.2 AA for the colors in app.css, the lock page and the Today scene, in both themes.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const css = read("src/app.css");
type Colors = Record<string, string>;

const tokens = (block: string): Colors => Object.fromEntries([...block.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})/g)].map((m) => [m[1], m[2]]));
const block = (selector: string, from: string) => new RegExp(`${selector}\\s*\\{([^}]*)\\}`).exec(from)?.[1] ?? "";
const dusk = /\/\* Dusk \*\/\s*@media \(prefers-color-scheme: dark\) \{([\s\S]*?)\n\}/.exec(css)![1];
const light = tokens(block(":root", css));
const dark = { ...light, ...tokens(dusk) };
const all = [...css.matchAll(/\[data-section="(\w+)"\] \{([^}]*)\}/g)].map((m) => [m[1], tokens(m[2])] as const);
const half = all.length / 2;
const sections = { light: [["Today", {}], ...all.slice(0, half)], dark: [["Today", {}], ...all.slice(half)] } as Record<string, (readonly [string, Colors])[]>;

const channel = (n: number) => ((n /= 255) <= 0.03928 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4);
const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const light_ = (hex: string) => { const [r, g, b] = rgb(hex).map(channel); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
export function contrast(a: string, b: string): number {
  const [x, y] = [light_(a), light_(b)].sort((m, n) => n - m);
  return (x + 0.05) / (y + 0.05);
}
/** `top` at `part` strength over `under`. */
const mix = (top: string, under: string, part: number) =>
  `#${rgb(top).map((n, i) => Math.round(n * part + rgb(under)[i] * (1 - part)).toString(16).padStart(2, "0")).join("")}`;

// The soft light behind the page, and the wave in a page header.
const part = (file: string, text: RegExp) => Number(text.exec(read(file))![1]) / 100;
const glow = part("src/lib/app/Shell.svelte", /var\(--section\) (\d+)%, transparent/);
const wave = part("src/lib/app/Hero.svelte", /var\(--section\) (\d+)%, var\(--section-soft\)/);

// Backgrounds of the delete button and the hovered main button, as the button itself sets them.
const button = "src/lib/components/ui/button/button.svelte";
const tints = {
  light: [part(button, /"bg-destructive\/(\d+)/), part(button, /" ?bg-destructive\/\d+ hover:bg-destructive\/(\d+)/)],
  dark: [part(button, /dark:bg-destructive\/(\d+)/), part(button, /dark:hover:bg-destructive\/(\d+)/)],
};
const hover = part(button, /hover:bg-primary\/(\d+)/);

const low: string[] = [];
function check(where: string, text: string, under: string, least = 4.5) {
  const found = contrast(text, under);
  if (found < least) low.push(`${where}: ${text} on ${under} is ${found.toFixed(2)}`);
}

test("the formula matches known values", () => {
  expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
  expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
  expect(half).toBe(9);
});

for (const [theme, base] of [["light", light], ["dark", dark]] as const) {
  test(`text is readable in the ${theme} theme`, () => {
    low.length = 0;
    for (const [name, own] of sections[theme]) {
      // In a section the main button and the focus ring take its color.
      const c: Colors = { ...base, ...own };
      c.primary = c.ring = c.section;
      const say = (a: string, b: string) => `${theme} ${name} ${a} on ${b}`;
      for (const under of ["background", "card", "popover", "secondary", "muted", "accent", "section-soft"]) check(say("foreground", under), c.foreground, c[under]);
      for (const under of ["background", "card", "popover", "secondary", "section-soft", "accent"]) check(say("muted-foreground", under), c["muted-foreground"], c[under]);
      for (const text of ["good", "warn", "info", "destructive", "section"]) for (const under of ["card", "secondary", "background"]) check(say(text, under), c[text], c[under]);
      check(say("section", "section-soft"), c.section, c["section-soft"]);
      check(say("primary-foreground", "section"), c["primary-foreground"], c.section);
      check(say("primary-foreground", "primary"), c["primary-foreground"], c.primary);
      for (const under of ["card", "background"]) for (const at of tints[theme]) check(say(`destructive button at ${at}`, under), c.destructive, mix(c.destructive, c[under], at));
      // Text over the wave of a page header, and the search field's page behind the glow.
      check(say("foreground", "header wave"), c.foreground, mix(c.section, c["section-soft"], wave));
      check(say("muted-foreground", "shell glow"), c["muted-foreground"], mix(c.section, c.background, glow));
      for (const under of ["card", "background", "section-soft"]) check(say("hovered main button", under), c["primary-foreground"], mix(c.primary, c[under], hover));
      // The focus ring is not text, so it needs 3 to 1.
      for (const under of ["background", "card", "secondary", "section-soft", "popover"]) check(say("ring", under), c.ring, c[under], 3);
      for (const text of ["warn", "destructive"]) check(say(text, "popover"), c[text], c.popover);
    }
    expect(low).toEqual([]);
  });
}

test("text is readable on the lock page and the Today scene", () => {
  low.length = 0;
  for (const [file, name] of [["src/lib/nura/Sea.svelte", "sea"], ["src/lib/today/Scene.svelte", "scene"]]) {
    const style = read(file).split("<style>")[1];
    for (const rule of [...style.matchAll(new RegExp(`\\.${name} \\{([^}]*linear-gradient\\(([^)]*)\\)[^}]*)\\}`, "g"))]) {
      const raw = /[ ;]color: (#[0-9a-f]{3,6})/.exec(rule[1])![1];
      const text = raw.length === 4 ? `#${[...raw.slice(1)].map((x) => x + x).join("")}` : raw;
      const stops = rule[2].match(/#[0-9a-f]{6}/g)!;
      expect(stops.length).toBe(3);
      for (const stop of stops) check(name, text, stop);
    }
  }
  expect(low).toEqual([]);
});

test("the focus ring is solid and takes the section's color", () => {
  expect(css).toMatch(/:focus-visible \{\s*outline: 3px solid var\(--section\);\s*outline-offset: 2px;/);
  expect(css).toMatch(/\[data-section\] \{ --primary: var\(--section\); --ring: var\(--section\); \}/);
  expect(css).not.toContain("outline-ring/");
  for (const file of ["button/button", "input/input", "textarea/textarea", "checkbox/checkbox", "switch/switch", "tabs/tabs-trigger"]) {
    const source = read(`src/lib/components/ui/${file}.svelte`);
    // A see-through ring falls below 3 to 1.
    expect(`${file} ${/focus-visible:ring-(ring|destructive)\//.test(source)}`).toBe(`${file} false`);
  }
  expect(read("src/lib/components/ui/tabs/tabs-trigger.svelte")).not.toContain("text-foreground/60");
});
