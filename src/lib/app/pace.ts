/** Runs `work` soon after the last change, and at least once a second while changes keep coming. */
export class Pace {
  #work: () => void;
  #first: number | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(work: () => void) {
    this.#work = work;
  }

  poke() {
    const now = Date.now();
    this.#first ??= now;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      this.#first = null;
      this.#work();
    }, Math.max(0, Math.min(500, 900 - (now - this.#first))));
  }

  stop() {
    clearTimeout(this.#timer);
    this.#first = null;
  }
}
