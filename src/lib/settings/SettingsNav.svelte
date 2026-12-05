<script lang="ts">
  import { page } from "$app/state";
  import { shown } from "./places.svelte";

  // On a phone the row scrolls sideways, so the page in view starts in view.
  function reveal(nav: HTMLElement) {
    if (!matchMedia("(max-width: 700px)").matches) return;
    nav.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest", inline: "center" });
  }
</script>

<nav class="flex flex-wrap gap-2" aria-label="Settings" {@attach reveal}>
  {#each shown() as [name, to] (to)}
    <a class="pill" href={to} aria-current={page.url.pathname.startsWith(to) ? "page" : undefined}>{name}</a>
  {/each}
</nav>

<style>
  .pill[aria-current] { background: var(--section); color: var(--primary-foreground); }
  /* Phones: one row that scrolls sideways instead of three rows above every settings page. */
  @media (max-width: 700px) {
    nav { flex-wrap: nowrap; margin-inline: -12px; padding: 2px 12px; overflow-x: auto; scrollbar-width: none; overscroll-behavior-x: contain; }
    nav::-webkit-scrollbar { display: none; }
    .pill { flex: none; }
  }
</style>
