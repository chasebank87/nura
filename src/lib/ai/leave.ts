// Leaving the chat needs a click on a button that names the target (tools.md §5.7). The page it opens isn't added to Recents.
import { goto } from "$app/navigation";
import { memory } from "../app/recents.svelte";

/** Opens a page from a Nura button, with `no_visit`. */
export function leave(href: string) {
  memory.skipVisit(href);
  void goto(href);
}
