import { onDestroy } from "svelte";
import { SvelteMap } from "svelte/reactivity";
import { scan, type Page } from "./api";

/** Page pictures, in memory only. The oldest go first, and all of them go with the screen. */
export class Pictures {
  #urls = new SvelteMap<string, string>();
  #asked = new Set<string>();
  #gone = false;
  #limit: number;

  constructor(limit: number) {
    this.#limit = limit;
    onDestroy(() => {
      this.#gone = true;
      for (const url of this.#urls.values()) if (url) URL.revokeObjectURL(url);
    });
  }

  /** The address of a picture, undefined while it loads, or empty when it can't be shown. */
  get = (page: Pick<Page, "id" | "width" | "state">): string | undefined => this.#urls.get(this.#key(page));

  /** A page gets a new picture when it is straightened. */
  #key = (page: Pick<Page, "id" | "width" | "state">) => `${page.id}:${page.state}:${page.width}`;

  want = async (page: Pick<Page, "id" | "width" | "state">) => {
    const key = this.#key(page);
    if (this.#asked.has(key)) return;
    this.#asked.add(key);
    const data = await scan.image(page.id).catch(() => null);
    if (this.#gone) return;
    this.#urls.set(key, data ? URL.createObjectURL(new Blob([data], { type: "image/jpeg" })) : "");
    while (this.#urls.size > this.#limit) {
      const [old, url] = this.#urls.entries().next().value!;
      if (url) URL.revokeObjectURL(url);
      this.#urls.delete(old);
      this.#asked.delete(old);
    }
  };
}
