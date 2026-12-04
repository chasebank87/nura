export type Change = { batch: string; label: string };

/** Changes that can still be undone, newest first. Locking destroys the page, and this list with it. */
export class Undos {
  #run: (batch: string) => Promise<unknown>;
  #list: (Change & { stuck: boolean })[] = [];
  #busy = false;

  constructor(run: (batch: string) => Promise<unknown>) {
    this.#run = run;
  }

  add(change: Change) {
    this.#list = [{ ...change, stuck: false }, ...this.#list];
  }

  list(): Change[] {
    return this.#list.map(({ batch, label }) => ({ batch, label }));
  }

  /** The newest change that isn't waiting for a later one to be undone first. */
  last(): Change | undefined {
    return this.#list.find((c) => !c.stuck);
  }

  /** Throws when it can't be undone. Returns false when another undo is running. */
  async undo(batch: string): Promise<boolean> {
    if (this.#busy) return false;
    this.#busy = true;
    try {
      await this.#run(batch);
      // What this one covered may be free now.
      this.#list = this.#list.filter((c) => c.batch !== batch).map((c) => ({ ...c, stuck: false }));
      return true;
    } catch (error) {
      this.#list = this.#list.map((c) => (c.batch === batch ? { ...c, stuck: true } : c));
      throw error;
    } finally {
      this.#busy = false;
    }
  }
}
