<script lang="ts">
  import { page } from "$app/state";
  import { places } from "./places";
</script>

<nav class="flex flex-wrap gap-2" aria-label="Settings">
  {#each places as [name, to] (to)}
    <a class="pill" href={to} aria-current={page.url.pathname.startsWith(to) ? "page" : undefined}>{name}</a>
  {/each}
</nav>

<style>
  .pill[aria-current] { background: var(--section); color: var(--primary-foreground); }
</style>
