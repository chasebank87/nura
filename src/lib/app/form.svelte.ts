import { beforeNavigate, goto } from "$app/navigation";
import { onDestroy, onMount } from "svelte";
import { asError, call, changed, explain, offerUndo, type Receipt, type Row } from "./call";
import { Pace } from "./pace";
import { firstToAsk } from "./shortcuts";

type Values = Record<string, string | boolean>;

/** Something on screen that may ask before the window closes: a form, or a page with its own unsaved work. `reopen` makes it ask again after it said to close. */
export type CloseGuard = { asks: () => boolean; ask: () => void; reopen: () => void };

// Guards on screen, oldest first. Before the window closes, the newest one with changes asks first.
const open: CloseGuard[] = [];
// Guards that answered the window closing. If a later one keeps editing, the window stays open, so these ask again next time.
const answered = new Set<() => void>();
// A navigation that carries page state, which a form that stops it passes on once the user decides.
let carrying: { url: string; state: App.PageState } | null = null;

/** Closes the window once every guard with changes has had its say. A guard that asks stops it, and closes again after its answer. */
export function closeWindow() {
  if (document.dispatchEvent(new CustomEvent("app-close", { cancelable: true }))) void call("window_close");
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

/** A form that sends only what changed, keeps input after errors, and saves an encrypted draft. */
export class Form {
  values = $state<Values>({});
  errors = $state<Record<string, string>>({});
  problem = $state("");
  busy = $state(false);
  restored = $state(false);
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

  /** `key` names the draft, such as "customer:new". */
  constructor(key: string, initial: Values) {
    this.#key = key;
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
    onDestroy(() => this.#pace.stop());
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

  /** Saves, then says `done` and offers undo. An empty `done` leaves both to the caller. */
  async submit(work: () => Promise<Receipt>, done: string): Promise<Receipt | null> {
    if (this.busy) return null;
    this.busy = true;
    this.errors = {};
    this.problem = "";
    try {
      const receipt = await work();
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
