import { beforeNavigate, goto } from "$app/navigation";
import { onDestroy, onMount } from "svelte";
import { asError, call, changed, explain, offerUndo, type Receipt, type Row } from "./call";
import { ios } from "./device";
import { Pace } from "./pace";
import { rebase, type Clash, type Values } from "./rebase";
import { firstToAsk } from "./shortcuts";

/** The row as it is saved now, as form values, with its version. */
export type Latest = { values: Values; version: number };

/** What a form needs to recover when its save loses a race: the version it loaded, and a way to load the row again. */
export type Saved = { version: number | null; latest: () => Promise<Latest | null> };

/** Something on screen that may ask before the window closes: a form, or a page with its own unsaved work. `reopen` makes it ask again after it said to close. */
export type CloseGuard = { asks: () => boolean; ask: () => void; reopen: () => void };

// Guards on screen, oldest first. Before the window closes, the newest one with changes asks first.
const open: CloseGuard[] = [];
// Guards that answered the window closing. If a later one keeps editing, the window stays open, so these ask again next time.
const answered = new Set<() => void>();
// A navigation that carries page state, which a form that stops it passes on once the user decides.
let carrying: { url: string; state: App.PageState } | null = null;

/**
 * Closes the window once every guard with changes has had its say. A guard that asks stops it, and closes again after its answer.
 * iOS has one window that must stay, so there it goes back instead, or to Today when there is nothing to go back to.
 */
export function closeWindow() {
  if (!document.dispatchEvent(new CustomEvent("app-close", { cancelable: true }))) return;
  if (!ios) void call("window_close");
  else if (history.length > 1) history.back();
  else void goto("/");
}

/** Puts `guard` in line to ask before the window closes. Call it from onMount; it returns the cleanup. */
export function askBeforeClose(guard: CloseGuard) {
  const closing = (event: Event) => {
    if (event.defaultPrevented || firstToAsk(open, (g) => g.asks()) !== guard) return;
    event.preventDefault();
    guard.ask();
  };
  open.push(guard);
  document.addEventListener("app-close", closing);
  return () => {
    open.splice(open.indexOf(guard), 1);
    answered.delete(guard.reopen);
    document.removeEventListener("app-close", closing);
  };
}

/** A guard said to close anyway. `reopen` makes it ask again if a later guard keeps the window open. */
export function closeAnswered(reopen: () => void) {
  answered.add(reopen);
  closeWindow();
}

/** A guard kept the window open, so every guard that already answered asks again next time. */
export function closeKept() {
  const all = [...answered];
  answered.clear();
  for (const reopen of all) reopen();
}

/** The page state a blocked navigation to `to` carries, for a guard that stops it to pass on once the user decides. */
export function carried(to: URL): App.PageState | undefined {
  return carrying?.url === to.href ? carrying.state : undefined;
}

/** Goes to `href` with page state. A form that asks first keeps the state for when the user leaves. */
export async function goWith(href: string, state: App.PageState) {
  carrying = { url: new URL(href, location.href).href, state };
  try {
    await goto(href, { state });
  } finally {
    carrying = null;
  }
}

const clashProblem = "This record was saved somewhere else while you were editing. Everything you typed is still here. Choose which value to keep for each field below, then save again.";

/** A form that sends only what changed, keeps input after errors, and saves an encrypted draft. */
export class Form {
  values = $state<Values>({});
  errors = $state<Record<string, string>>({});
  problem = $state("");
  busy = $state(false);
  restored = $state(false);
  /** The version of the row the form started from. Saves send it, and a save that lost a race moves it on. */
  version = $state<number | null>(null);
  /** Fields that were changed elsewhere while the user changed them too. The user picks a value for each. */
  clashes = $state<Clash[]>([]);
  /** Field names and choices, from the fields on screen, for the clash notice. */
  labels: Record<string, { label: string; options?: readonly (readonly [string, string])[] }> = {};
  /** A blocked navigation or window close, until the user decides. */
  leaving = $state<URL | "close" | null>(null);
  /** Settles once the stored draft has been read. */
  loaded: Promise<void>;
  #state: App.PageState | undefined;
  #original: Values = {};
  #key: string;
  #pace = new Pace(() => void this.#save());
  // One save at a time, so an earlier draft never lands on a later one.
  #saving: Promise<unknown> = Promise.resolve();
  #ready = $state(false);
  #done = false;
  #latest: Saved["latest"] | null = null;

  /** `key` names the draft, such as "customer:new". `saved` is there when the form edits a saved row. */
  constructor(key: string, initial: Values, saved?: Saved) {
    this.#key = key;
    this.version = saved?.version ?? null;
    this.#latest = saved?.latest ?? null;
    this.#original = { ...initial };
    this.values = { ...initial };
    // Nothing is saved before the stored draft was read, so it can't be erased first.
    this.loaded = this.#restore().finally(() => (this.#ready = true));
    $effect(() => {
      JSON.stringify(this.values);
      if (this.#ready && !this.#done) this.#pace.poke();
    });
    beforeNavigate((navigation) => {
      if (this.#done || !this.dirty || !navigation.to) return;
      navigation.cancel();
      this.leaving = navigation.to.url;
      this.#state = carried(navigation.to.url);
    });
    // The window is about to close. Shell closes it unless a guard has a question first. One asks at a time.
    onMount(() => askBeforeClose({ asks: () => this.#asks(), ask: () => (this.leaving = "close"), reopen: this.#reopen }));
    // iOS can stop the app in the background without warning, so what is typed goes into the draft as the app
    // leaves the screen (`app-leaving` from lib.rs) or the page goes away, not only after a pause in typing.
    onMount(() => {
      const flush = () => this.#flush();
      const hidden = () => document.visibilityState === "hidden" && this.#flush();
      document.addEventListener("app-leaving", flush);
      document.addEventListener("visibilitychange", hidden);
      window.addEventListener("pagehide", flush);
      return () => {
        document.removeEventListener("app-leaving", flush);
        document.removeEventListener("visibilitychange", hidden);
        window.removeEventListener("pagehide", flush);
      };
    });
    onDestroy(() => this.#pace.stop());
  }

  /** Saves the draft now instead of after the pause in typing. */
  #flush() {
    if (!this.#ready || this.#done || !this.dirty) return;
    this.#pace.stop();
    void this.#save();
  }

  #reopen = () => {
    this.#done = false;
    if (this.dirty) this.#pace.poke();
  };

  #asks() {
    return !this.#done && this.dirty;
  }

  get dirty() {
    return Object.keys(this.values).some((k) => this.values[k] !== this.#original[k]);
  }

  /** Changed fields only. An emptied field becomes null. */
  patch(): Row {
    const out: Row = {};
    for (const [key, value] of Object.entries(this.values)) {
      if (value === this.#original[key]) continue;
      out[key] = typeof value === "boolean" ? Number(value) : value === "" ? null : value;
    }
    return out;
  }

  /**
   * Saves, then says `done` and offers undo. An empty `done` leaves both to the caller. `work` reads
   * `patch()` and `version` when it runs: when the row changed elsewhere since the form loaded it, the
   * form loads it again and runs `work` once more with only the user's fields.
   */
  async submit(work: () => Promise<Receipt>, done: string): Promise<Receipt | null> {
    if (this.busy) return null;
    if (this.clashes.length) {
      this.problem = clashProblem;
      return null;
    }
    this.busy = true;
    this.errors = {};
    this.problem = "";
    try {
      const receipt = await work().catch(async (raw) => {
        if (asError(raw).code !== "conflict" || !(await this.#catchUp())) throw raw;
        if (this.clashes.length) return null;
        return work();
      });
      if (!receipt) {
        this.problem = clashProblem;
        return null;
      }
      await this.#finish();
      changed.dispatchEvent(new Event("change"));
      if (done) offerUndo(receipt, done);
      return receipt;
    } catch (raw) {
      const error = asError(raw);
      if (error.code === "invalid" && error.field && error.field in this.values) {
        this.errors = { [error.field]: explain(error) };
        this.problem = "Check the marked field. Everything you typed is still here.";
        requestAnimationFrame(() => document.querySelector<HTMLElement>("[aria-invalid=true]")?.focus());
      } else {
        this.problem = explain(error);
      }
      return null;
    } finally {
      this.busy = false;
    }
  }

  /** Loads the row again after a save lost a race. False when it didn't change, so the conflict was something else. */
  async #catchUp(): Promise<boolean> {
    const latest = await this.#latest?.().catch(() => null);
    if (!latest || latest.version === this.version) return false;
    const next = rebase(this.#original, this.values, latest.values);
    this.#original = next.original;
    this.values = next.values;
    this.version = latest.version;
    this.clashes = next.clashes;
    return true;
  }

  /** The user picked a value for a field that changed in both places. */
  settle(field: string, keep: "mine" | "theirs") {
    const clash = this.clashes.find((c) => c.field === field);
    if (!clash) return;
    this.values[field] = keep === "mine" ? clash.mine : clash.theirs;
    this.clashes = this.clashes.filter((c) => c !== clash);
    if (!this.clashes.length) this.problem = "";
  }

  stay = () => {
    if (this.leaving === "close") closeKept();
    this.leaving = null;
  };

  /** Takes values handed over from elsewhere and saves them as this form's draft. False if the draft couldn't be saved. */
  adopt(given: Values): Promise<boolean> {
    for (const key of Object.keys(this.values)) if (key in given) this.values[key] = given[key];
    this.#pace.stop();
    return this.#save();
  }

  /** Saves the draft and leaves. False if the draft couldn't be saved. */
  keepDraft = async () => {
    this.#pace.stop();
    const saved = await this.#save();
    this.#leave();
    return saved;
  };

  /** Asks again before leaving and keeps saving the draft, after a leave that didn't happen. */
  resume = () => this.#reopen();

  discard = async () => {
    await this.#finish();
    this.#leave();
  };

  #leave() {
    const to = this.leaving;
    this.#done = true;
    this.leaving = null;
    // Other guards may still have changes, so the close goes through them before the window shuts.
    if (to === "close") closeAnswered(this.#reopen);
    else if (to) void goto(to, { state: this.#state });
  }

  #save(body = this.dirty ? JSON.stringify(this.values) : null): Promise<boolean> {
    const saved = this.#saving.then(() => call("draft_save", { key: this.#key, body }).then(() => true, () => false));
    this.#saving = saved;
    return saved;
  }

  async #finish() {
    this.#done = true;
    this.#pace.stop();
    await this.#save(null);
  }

  async #restore() {
    const body = await call<string | null>("draft_load", { key: this.#key }).catch(() => null);
    if (!body || this.dirty) return;
    const draft = JSON.parse(body) as Values;
    for (const key of Object.keys(this.values)) if (key in draft) this.values[key] = draft[key];
    this.restored = this.dirty;
  }
}
