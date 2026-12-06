// The Ask Nura panel, its consent and Settings words, checked against the spec. Every name and value is invented.
import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { ABOUT, Announcer, chipLabel, chipsIn, CONSENT, FOOTER, HINT, mentionAt, Opener, paletteDraft, panelMode, plainOf, STARTERS, withTokens, type Block } from "../src/lib/ai/copy";
import { complete } from "../src/lib/ai/settings";
import { shortcut } from "../src/lib/app/shortcuts";

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8");
const spec = read(".scratch/nura-ai/spec.md");

test("the consent dialog says exactly what spec §10.6 says", () => {
  expect(CONSENT).toMatchSnapshot();
  const section = spec.slice(spec.indexOf("### 10.6"), spec.indexOf("### 10.7"));
  expect(section).toContain(`Title: "${CONSENT.title}"`);
  for (const line of CONSENT.lines) expect(section).toContain(`"${line}"`);
  expect(section).toContain(`Buttons: ${CONSENT.cancel}, ${CONSENT.action}.`);
});

test("About holds the §10.6 line and the §4.3 threat-model sentence", () => {
  expect(ABOUT).toMatchSnapshot();
  expect(spec).toContain(`About: "${ABOUT[0]}"`);
  const threat = spec.slice(spec.indexOf("- **Threat model.**"), spec.indexOf("### 4.4"));
  expect(threat).toContain(`"${ABOUT[1]}"`);
  expect(spec).toContain(`"${HINT}"`);
  expect(spec).toContain(`the footer "${FOOTER}"`);
  for (const s of STARTERS) expect(spec).toContain(`"${s}"`);
});

test("⌘J toggles the panel, even while typing in the composer", () => {
  const press = { key: "j", metaKey: true, ctrlKey: false, altKey: false, shiftKey: false };
  expect(shortcut(press, false)).toBe("ask");
  expect(shortcut(press, true)).toBe("ask");
  expect(shortcut({ ...press, key: "J" }, false)).toBe("ask");
  expect(shortcut({ ...press, metaKey: false }, false)).toBeNull();
  const shell = read("src/lib/app/Shell.svelte");
  expect(shell).toContain('command === "ask"');
  expect(shell).toMatch(/event\.key === "Escape" && panel\.open/);
});

test("closing gives focus back to the opener", () => {
  const opener = new Opener();
  let focused = 0;
  const button = { focus: () => focused++, isConnected: true } as unknown as Element;
  opener.keep(button);
  expect(opener.restore()).toBe(true);
  expect(focused).toBe(1);
  // Once only, and never to an element that left the page.
  expect(opener.restore()).toBe(false);
  opener.keep({ focus: () => focused++, isConnected: false } as unknown as Element);
  expect(opener.restore()).toBe(false);
  expect(focused).toBe(1);
  const state = read("src/lib/ai/chat.svelte.ts");
  expect(state.slice(state.indexOf("  close() {"), state.indexOf("  toggle("))).toContain("this.opener.restore()");
});

test("palette text waits in the composer until Send", () => {
  expect(paletteDraft("  who turns 65 soon ")).toBe("who turns 65 soon");
  const state = read("src/lib/ai/chat.svelte.ts");
  const fromPalette = state.slice(state.indexOf("  fromPalette("), state.indexOf("  async about("));
  expect(fromPalette).not.toContain("ai_send");
  expect(read("src/lib/app/Palette.svelte")).not.toContain("ai_send");
  // Only the composer's Send and "Ask again" after a lock send a message.
  for (const file of readdirSync(join(import.meta.dir, "../src/lib/ai"))) {
    const text = read(`src/lib/ai/${file}`);
    if (text.includes('"ai_send"')) expect(["Composer.svelte", "Panel.svelte"]).toContain(file);
  }
  const composer = read("src/lib/ai/Composer.svelte");
  expect(composer.indexOf('call<Submitted>("ai_send"')).toBeGreaterThan(composer.indexOf("async function send("));
});

test("a chip goes out as its handle, never the name", () => {
  const chips = [{ label: "Synthetic Okonkwo", handle: "p_abcdef" }, { label: "Synthetic", handle: "p_ghijkl" }];
  expect(withTokens("Tell me about @Synthetic Okonkwo and @Synthetic", chips)).toBe("Tell me about ⟦p_abcdef⟧ and ⟦p_ghijkl⟧");
  // A chip the user edited stays as typed, and the redactor sees it.
  expect(withTokens("About @Synthetic Okonk", chips.slice(0, 1))).toBe("About @Synthetic Okonk");
  expect(chipsIn("About @Synthetic", chips)).toEqual([chips[1]]);
  expect(mentionAt("Tell me about @Syn", 18)).toEqual({ start: 14, query: "Syn" });
  expect(mentionAt("email@example", 13)).toBeNull();
  expect(mentionAt("@Syn\nnext", 9)).toBeNull();
});

test("two clients with the same name get chips that go out as their own handles", () => {
  const first = { label: chipLabel([], "Synthetic Okonkwo"), handle: "p_abcdef" };
  const second = { label: chipLabel([first], "Synthetic Okonkwo"), handle: "p_ghijkl" };
  expect(second.label).toBe("Synthetic Okonkwo (2)");
  expect(chipLabel([first, second], "Synthetic Okonkwo")).toBe("Synthetic Okonkwo (3)");
  const text = `Compare @${first.label} with @${second.label}`;
  expect(withTokens(text, chipsIn(text, [first, second]))).toBe("Compare ⟦p_abcdef⟧ with ⟦p_ghijkl⟧");
});

test("the panel is a sheet on a phone, a drawer, or pushes the page at 1280 px", () => {
  expect(panelMode(375, true)).toBe("sheet");
  expect(panelMode(700, true)).toBe("sheet");
  expect(panelMode(700, false)).toBe("drawer");
  expect(panelMode(699, false)).toBe("sheet");
  expect(panelMode(1000, true)).toBe("drawer");
  expect(panelMode(1000, false)).toBe("drawer");
  expect(panelMode(1280, false)).toBe("push");
  expect(panelMode(1280, true)).toBe("push");
  const panel = read("src/lib/ai/Panel.svelte");
  expect(panel).toContain("width: 380px");
  expect(panel).toContain("--vv-height");
  expect(panel).toMatch(/<aside[^>]*aria-labelledby/);
});

test("VoiceOver hears each answer once, when it is complete", () => {
  const a = new Announcer();
  expect(a.done("turn-1", "34 of your clients are with one carrier.")).toBe("34 of your clients are with one carrier.");
  expect(a.done("turn-1", "34 of your clients are with one carrier.")).toBeNull();
  expect(a.done("turn-2", "  ")).toBeNull();
  expect(a.done("turn-2", "Next answer.")).toBe("Next answer.");
  const panel = read("src/lib/ai/Panel.svelte");
  // One polite region, filled only by `finished`; the stream itself is hidden from it.
  expect(panel.match(/aria-live="polite"/g)?.length).toBe(1);
  expect(panel).toMatch(/class="streaming" aria-hidden="true"/);
  expect(panel.indexOf("announced = text")).toBeGreaterThan(panel.indexOf("async function finished("));
});

test("Ask again resends the stopped question with its tokens", () => {
  const blocks: Block[] = [{ kind: "paragraph", spans: [{ kind: "text", text: "Tell me about ", bold: false }, { kind: "token", token: "p_abcdef", bold: false }] }];
  expect(plainOf(blocks)).toBe("Tell me about ⟦p_abcdef⟧");
});

test("the release config needs all three answers", () => {
  const a = { by: "counsel" as const, text: "Confirmed.", on: "2026-12-01" };
  expect(complete({ q1: a, q2: a, q10: a })).toBe(true);
  expect(complete({ q1: a, q2: a })).toBe(false);
  expect(complete({ q1: a, q2: a, q10: { ...a, text: " " } })).toBe(false);
  expect(complete({ q1: a, q2: a, q10: { ...a, on: "" } })).toBe(false);
});

test("Settings has the Nura assistant tile and page", () => {
  const places = read("src/lib/settings/places.svelte.ts");
  expect(places).toContain('["Nura assistant", "/settings/nura", "Ask questions about your book and the Medicare market"]');
  const page = read("src/routes/settings/nura/+page.svelte");
  for (const word of ["ai_commission_set", "ai_narrator_set", "ai_release_set", "ai_model_set", "ai_checklist_set", "KeyConnect", "SentList", "Delete all conversations", "Include my commission figures"]) expect(page).toContain(word);
  expect(read("src/lib/ai/SentList.svelte")).toContain("OTHER_DEVICE");
});

test("no new component names the device directly", () => {
  const files = [
    ...readdirSync(join(import.meta.dir, "../src/lib/ai")).map((f) => `src/lib/ai/${f}`),
    "src/routes/settings/nura/+page.svelte",
  ];
  expect(files.length).toBeGreaterThan(10);
  for (const file of files) {
    const text = read(file).split("\n").filter((line) => !/^\s*(\/\/|\/\*|\*)/.test(line)).join("\n");
    expect({ file, mac: /\bMac\b/.test(text) }).toEqual({ file, mac: false });
  }
});
