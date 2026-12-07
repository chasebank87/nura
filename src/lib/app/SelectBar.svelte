<script lang="ts">
  import type { Snippet } from "svelte";
  import { Button } from "$lib/components/ui/button";

  // The bar under every list while rows are selected: how many, what can be done with them, and Clear.
  let { count, onclear, children }: { count: number; onclear: () => void; children?: Snippet } = $props();
</script>

<section class="note chosen flex flex-wrap items-center gap-2" aria-label="Selected rows">
  <b class="mr-auto" role="status">{count.toLocaleString()} selected</b>
  {@render children?.()}
  <Button size="sm" variant="ghost" onclick={onclear}>Clear</Button>
</section>

<style>
  /* Phones: the bar stays in view above the tab bar. Sticky measures from inside the page's bottom padding,
     which already clears the tab bar by 10px more than the bar needs. */
  @media (max-width: 700px) {
    .chosen { position: sticky; z-index: 5; bottom: -10px; background: var(--popover); box-shadow: var(--shadow-float); }
  }
</style>
