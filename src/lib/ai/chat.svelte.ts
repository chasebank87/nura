// The Ask Nura panel's state, shared by the shell, the palette, record pages and the panel itself.
// It lives for the whole run, so a lock that unmounts the shell can leave a note for the next unlock.
import { asError, call, explain } from "../app/call";
import { type Chip, Opener, PANEL_WIDTH, paletteDraft } from "./copy";

// The drawer's width stays on this device only: it is a number of pixels, never anything from the vault.
const WIDTH_KEY = "nura.panel.width";
function savedWidth(): number {
  try {
    const n = Number(localStorage.getItem(WIDTH_KEY));
    return n > 0 ? n : PANEL_WIDTH.start;
  } catch {
    return PANEL_WIDTH.start;
  }
}

export type Prefs = { enabled: boolean };
type Chipped = { conversation: string; handle: string };
export type AboutKind = "customer" | "policy" | "plan";

class Panel {
  open = $state(false);
  /** The conversation on screen. Null for a new one. */
  conversation = $state<string | null>(null);
  draft = $state("");
  chips = $state.raw<Chip[]>([]);
  history = $state(false);
  /** Whether the assistant is on for this device. Null until known. */
  enabled = $state<boolean | null>(null);
  /** The conversation whose answer is streaming. */
  streaming = $state<string | null>(null);
  /** The turn that is streaming, as `ai_send` returned it. Deltas and reads of any other turn are ignored. */
  turn = "";
  /** A conversation whose answer the lock stopped. */
  stopped = $state<string | null>(null);
  problem = $state("");
  /** Bumped when the composer should take focus. */
  focus = $state(0);
  /** The width the user dragged the drawer to. Shown clamped to the window by `panelWidth`. */
  width = $state(savedWidth());

  resize(width: number) {
    this.width = width;
    try {
      localStorage.setItem(WIDTH_KEY, String(Math.round(width)));
    } catch {
      // A private window or blocked storage: the width lasts until the app closes.
    }
  }
  readonly opener = new Opener();

  async refresh() {
    try {
      this.enabled = (await call<Prefs>("ai_prefs_get")).enabled;
    } catch {
      this.enabled = false;
    }
  }

  show(from: Element | null = document.activeElement) {
    if (!this.open) this.opener.keep(from);
    this.open = true;
    this.focus++;
    void this.refresh();
  }

  close() {
    if (!this.open) return;
    this.open = false;
    this.history = false;
    this.opener.restore();
  }

  toggle(from: Element | null = document.activeElement) {
    if (this.open) this.close();
    else this.show(from);
  }

  /** A new, empty conversation. */
  fresh() {
    this.conversation = null;
    this.draft = "";
    this.chips = [];
    this.problem = "";
    this.history = false;
    this.focus++;
  }

  /** "Ask Nura…" in the palette: the text goes into the composer, where it waits for Send. */
  fromPalette(text: string) {
    this.fresh();
    this.draft = paletteDraft(text);
    this.show(null);
  }

  /** "Ask Nura about this" on a record: a new conversation with a chip for the record. */
  async about(kind: AboutKind, id: string, name: string, from: Element | null) {
    this.show(from);
    await this.refresh();
    if (!this.enabled) return;
    this.fresh();
    try {
      const made = await call<Chipped>("ai_chip", { conversation: null, kind, record: id, via: "ask_about" });
      this.conversation = made.conversation;
      this.chips = [{ label: name, handle: made.handle }];
      this.draft = `@${name} `;
      this.focus++;
    } catch (error) {
      this.problem = explain(asError(error));
    }
  }

  /** Opens a conversation from the history. */
  pick(conversation: string) {
    this.fresh();
    this.conversation = conversation;
  }
}

export const panel = new Panel();
