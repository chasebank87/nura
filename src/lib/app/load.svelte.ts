import { onDestroy } from "svelte";
import { asError, changed, explain } from "./call";

/** Loads data for one section, and again after any change. Keeps old data while it reloads. */
export class Loaded<T> {
  data = $state.raw<T>();
  problem = $state("");
  /** Why it failed, such as "not_found". */
  code = $state("");
  #work: () => Promise<T>;
  #turn = 0;

  constructor(work: () => Promise<T>) {
    this.#work = work;
    const again = () => void this.reload();
    changed.addEventListener("change", again);
    onDestroy(() => changed.removeEventListener("change", again));
    again();
  }

  /** The latest load, so a caller can wait for one that a change started. */
  latest: Promise<void> = Promise.resolve();

  reload = (): Promise<void> => (this.latest = this.#load());

  #load = async () => {
    const turn = ++this.#turn;
    try {
      const data = await this.#work();
      if (turn !== this.#turn) return;
      this.data = data;
      this.problem = this.code = "";
    } catch (error) {
      if (turn !== this.#turn) return;
      this.code = asError(error).code;
      this.problem = explain(asError(error));
    }
  };
}
