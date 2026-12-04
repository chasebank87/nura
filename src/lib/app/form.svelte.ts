import { beforeNavigate, goto } from "$app/navigation";
import { onDestroy, onMount } from "svelte";
import { asError, call, changed, explain, offerUndo, type Receipt, type Row } from "./call";
import { Pace } from "./pace";
import { firstToAsk } from "./shortcuts";

type Values = Record<string, string | boolean>;

// Forms on screen, oldest first. Before the window closes, the newest one with changes asks first.
const open: Form[] = [];

/** Closes the window once every form with changes has had its say. A form that asks stops it, and closes again after its answer. */
export function closeWindow() {
  if (document.dispatchEvent(new CustomEvent("app-close", { cancelable: true }))) void call("window_close");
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
    void this.#restore().finally(() => (this.#ready = true));
    $effect(() => {
      JSON.stringify(this.values);
      if (this.#ready && !this.#done) this.#pace.poke();
    });
    beforeNavigate((navigation) => {
      if (this.#done || !this.dirty || !navigation.to) return;
      navigation.cancel();
      this.leaving = navigation.to.url;
    });
    // The window is about to close. Shell closes it unless a form has a question first. One form asks at a time.
    const closing = (event: Event) => {
      if (event.defaultPrevented || firstToAsk(open, (form) => form.#asks()) !== this) return;
      event.preventDefault();
      this.leaving = "close";
    };
    onMount(() => {
      open.push(this);
      document.addEventListener("app-close", closing);
      return () => {
        open.splice(open.indexOf(this), 1);
        document.removeEventListener("app-close", closing);
      };
    });
    onDestroy(() => this.#pace.stop());
  }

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

  stay = () => (this.leaving = null);

  keepDraft = async () => {
    this.#pace.stop();
    await this.#save();
    this.#leave();
  };

  discard = async () => {
    await this.#finish();
    this.#leave();
  };

  #leave() {
    const to = this.leaving;
    this.#done = true;
    this.leaving = null;
    // Other forms may still have changes, so the close goes through them before the window shuts.
    if (to === "close") closeWindow();
    else if (to) void goto(to);
  }

  #save(body = this.dirty ? JSON.stringify(this.values) : null) {
    return (this.#saving = this.#saving.then(() => call("draft_save", { key: this.#key, body }).catch(() => {})));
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
