// The assistant's words and the small rules the chat panel follows, kept apart from the components so
// tests can hold them. Device names come from `here`, never written out.
import { here } from "../app/device";

/** The consent dialog (spec §10.6). Off until the user chooses Turn on (R8). */
export const CONSENT = {
  title: "Let Nura use OpenRouter?",
  lines: [
    "Nura will send requests to openrouter.ai, which passes them to an AI model.",
    "What's sent: your questions, with the client names Nura recognizes swapped for codes. Totals about your book, with groups under 11 hidden. A few general facts about a client you pick, like status, plan type and carrier. Public plan data and news.",
    "Never sent: names, phone numbers, emails, street addresses, full ZIP codes, birth dates, member IDs, Social Security or Medicare numbers, notes, documents or scans. Health details are never sent alongside a client.",
    "Use @ to mention a client. Names typed any other way are sent as you typed them. Nura blocks text it recognizes from your notes, but a note retyped in your own words is sent as you typed it.",
    "You can see every request under What Nura sent, and turn this off at any time.",
  ],
  cancel: "Not now",
  action: "Turn on",
} as const;

/** About, on the Settings page: the §10.6 line and the §4.3 threat-model sentence. */
export const ABOUT = [
  "Nura is for your own work. It isn't approved marketing material, legal advice or a plan recommendation.",
  "Groups under 11 are hidden in each conversation. Comparing many conversations could still narrow a group down.",
] as const;

/** Under the composer's field (§4.6, §10.2). */
export const HINT = "Use @ to mention a client. Anything else you type is sent as written.";
export const STARTERS = [
  "What changed in my book last month?",
  "Who turns 65 in the next 3 months?",
  "Which of my clients' plans change next year?",
  "What's new in Medicare in my counties?",
] as const;
export const FOOTER = "Nura can be wrong. Check carrier materials and Medicare.gov before sharing anything with a client.";
export const PUBLIC_ONLY = "Public plan data only";
export const ANSWERING = "Nura is answering";
export const LOCKED = "Nura stopped when the app locked. Ask again?";
export const OTHER_DEVICE = "Sent from another device. Its record of what was sent is kept there.";
export const OFF = "Nura won't contact OpenRouter. Your insight cards and conversations stay.";
export const CAPTION = "Nura saw these numbers with groups under 11 hidden.";
export const SETTINGS_TILE = ["Nura assistant", "/settings/nura", "Ask questions about your book and the Medicare market"] as const;
/** The assistant is off on this device. */
export const IS_OFF = `Nura is off on ${here}. Turn it on to ask about your book and the Medicare market.`;

/** The OpenRouter account settings the user ticks (§6.2), with the page for each. */
export const CHECKLIST = [
  ["zdr_only", "ZDR enforcement is set to ZDR only, so Safety Retention endpoints are left out.", "https://openrouter.ai/docs/guides/features/zdr"],
  ["logging_off", "Input & Output Logging is off.", "https://openrouter.ai/docs/guides/features/input-output-logging"],
  ["inputs_off", "\"Use of inputs/outputs\" for the 1% discount is off.", "https://openrouter.ai/docs/guides/privacy/data-collection"],
  ["training_off", "Training on inputs is off for paid and free endpoints.", "https://openrouter.ai/docs/guides/privacy/provider-logging"],
] as const;

/** A chip in the composer: what the field shows, and the handle that goes in its place. */
export type Chip = { label: string; handle: string };

/** The text as it goes to Rust: each `@label` of a chip becomes `⟦handle⟧`, so the name never goes into the message. A chip whose text the user changed stays as typed, and the redactor sees it. */
export function withTokens(text: string, chips: readonly Chip[]): string {
  let out = text;
  // Longer labels first, so "@Mary Lopez" wins over "@Mary".
  for (const chip of [...chips].sort((a, b) => b.label.length - a.label.length)) out = out.split(`@${chip.label}`).join(`⟦${chip.handle}⟧`);
  return out;
}

/** The label a new chip shows. A second client with the same name gets a number, so each `@label` stands for one handle. */
export function chipLabel(chips: readonly Chip[], name: string): string {
  const taken = new Set(chips.map((c) => c.label));
  if (!taken.has(name)) return name;
  let n = 2;
  while (taken.has(`${name} (${n})`)) n++;
  return `${name} (${n})`;
}

/** The chips still in the text, so a removed one isn't kept. */
export const chipsIn = (text: string, chips: readonly Chip[]) => chips.filter((c) => text.includes(`@${c.label}`));

/** The word after an @ the user is typing, when the caret sits at its end. */
export function mentionAt(text: string, caret: number): { start: number; query: string } | null {
  const before = text.slice(0, caret);
  const at = before.lastIndexOf("@");
  if (at < 0 || (at > 0 && !/\s/.test(before[at - 1]))) return null;
  const query = before.slice(at + 1);
  if (query.length > 40 || /[\n@]/.test(query)) return null;
  return { start: at, query };
}

/** How the panel sits: a full-width sheet on a phone or a narrow page, a drawer over the page, or a drawer that pushes the page left at 1280 px or wider. iPad below 1000 px uses the sheet. */
export type Mode = "sheet" | "drawer" | "push";
export function panelMode(width: number, ios: boolean): Mode {
  if (width < 700 || (ios && width < 1000)) return "sheet";
  return width >= 1280 ? "push" : "drawer";
}

/** The drawer's width: 380 px unless the user drags it, between 320 px and 720 px, and never more than 60% of the window. */
export const PANEL_WIDTH = { start: 380, min: 320, max: 720 };
export function panelWidth(wanted: number, window: number): number {
  const most = Math.max(PANEL_WIDTH.min, Math.min(PANEL_WIDTH.max, Math.floor(window * 0.6)));
  return Math.round(Math.min(most, Math.max(PANEL_WIDTH.min, Number.isFinite(wanted) ? wanted : PANEL_WIDTH.start)));
}

/** Says each finished answer once to VoiceOver, never the stream. */
export class Announcer {
  #said = new Set<string>();
  /** The text to announce for a finished answer, by the stored message's id, or null when it was said already. */
  done(id: string, text: string): string | null {
    if (!id || this.#said.has(id) || !text.trim()) return null;
    this.#said.add(id);
    return text;
  }
}

/** The element that opened the panel, so focus goes back to it on close. */
export class Opener {
  #el: { focus(options?: FocusOptions): void; isConnected: boolean } | null = null;
  keep(el: Element | null) {
    this.#el = el && "focus" in el ? (el as unknown as { focus(): void; isConnected: boolean }) : null;
  }
  /** Gives focus back. False when the opener is gone. */
  restore(): boolean {
    const el = this.#el;
    this.#el = null;
    if (!el?.isConnected) return false;
    el.focus({ preventScroll: true });
    return true;
  }
}

/** The palette's text as the composer starts with it. Nothing is sent: the user reviews it and presses Send. */
export const paletteDraft = (text: string) => text.trim();

/** A stored message's text with its tokens, for "Ask again". */
export type Inline =
  | { kind: "text"; text: string; bold: boolean }
  | { kind: "token"; token: string; bold: boolean }
  | { kind: "figure"; figure: { text: string; unit: string; period: string }; bold: boolean }
  | { kind: "source"; chip: { id: string; label: string; url: string | null } }
  | { kind: "unchecked"; text: string; label: string; bold: boolean }
  | { kind: "from_news"; text: string; label: string; source: { id: string; label: string; url: string | null } | null; bold: boolean };
export type Block = { kind: "paragraph"; spans: Inline[] } | { kind: "list"; ordered: boolean; items: Inline[][] } | { kind: "table"; rows: Inline[][][] };

/** One message as `ai_messages` gives it. */
export type Said = {
  id: string; role: "user" | "assistant"; turn: string; blocks: Block[]; tools: string[]; charts: string[]; sets: string[]; shows: string[];
  notice: { code: string; copy: string; try_again: boolean } | null; cost: number | null;
};
/** A chart's exact figures as `ai_show_chart` and `ai_insight_charts` give them. */
export type Bar = { label: string; value: number; text: string };
export type ChartView = { caption: string; as_of: string; series: { measure: string; bars: Bar[]; unknown: Bar | null; total: Bar | null }[] };
/** A conversation as `ai_messages` gives it. */
export type View = { title: string | null; has_person: boolean; public_only: boolean; messages: Said[] };

const spanText = (s: Inline) => (s.kind === "token" ? `⟦${s.token}⟧` : s.kind === "figure" ? s.figure.text : s.kind === "source" ? s.chip.label : s.text);
const lineText = (spans: Inline[]) => spans.map(spanText).join("");

/** The text of a message's blocks, tokens kept. */
export function plainOf(blocks: readonly Block[]): string {
  return blocks
    .map((b) => (b.kind === "paragraph" ? lineText(b.spans) : b.kind === "list" ? b.items.map(lineText).join("\n") : b.rows.map((r) => r.map(lineText).join(" | ")).join("\n")))
    .join("\n\n");
}

/** A tool's name in plain words, for "How I got this". */
export const toolName = (tool: string) => tool.replace(/_/g, " ");

/** The short name a set token's list button shows. */
export const setButton = (count: number | null) => (count === null ? "See the list" : `See the ${count} ${count === 1 ? "person" : "people"}`);
