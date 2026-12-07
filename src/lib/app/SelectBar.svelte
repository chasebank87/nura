<script lang="ts">
  import { tick, untrack, type Snippet } from "svelte";
  import { Button } from "$lib/components/ui/button";

  // The bar under every list while rows are selected: how many, what can be done with them, and Clear.
  // Lists render it all the time. It shows only while something is selected, but the count stays mounted, so
  // VoiceOver hears the first selection and the clearing too.
  let { count, onclear, children }: { count: number; onclear: () => void; children?: Snippet } = $props();

  let home = $state<HTMLElement>();
  let bar = $state<HTMLElement>();
  const spoken = $derived(count ? `${count.toLocaleString()} selected` : "");
  let said = $state("");
  $effect(() => {
    const next = spoken;
    // Nothing is said when the list first shows with nothing selected.
    if (next || untrack(() => said)) said = next || "Selection cleared";
  });

  // When the selection ends while focus is in the bar, or in a dialog the bar opened, the focused button goes
  // away with it. Focus then stays here, where the list is, rather than going back to the top of the page.
  $effect.pre(() => {
    if (count || !bar) return;
    const was = document.activeElement;
    const inBar = !!was && bar.contains(was);
    const inDialog = !!was?.closest?.("[role=dialog], [role=alertdialog]");
    if (!inBar && !inDialog) return;
    const land = () => { if (!document.activeElement || document.activeElement === document.body) home?.focus(); };
    if (inBar) void tick().then(land);
    // A dialog gives focus back once it has closed.
    else setTimeout(land, 400);
  });
</script>

<div class="contents">
  <p class="sr-only" role="status" tabindex="-1" bind:this={home}>{said}</p>
  {#if count}
    <section bind:this={bar} class="note chosen flex flex-wrap items-center gap-2" aria-label="Selected rows">
      <b class="mr-auto" aria-hidden="true">{count.toLocaleString()} selected</b>
      {@render children?.()}
      <Button size="sm" variant="ghost" onclick={onclear}>Clear</Button>
    </section>
  {/if}
</div>

<style>
  /* Phones: the bar stays in view above the tab bar. Sticky measures from inside the page's bottom padding,
     which already clears the tab bar by 10px more than the bar needs. */
  @media (max-width: 700px) {
    .chosen { position: sticky; z-index: 5; bottom: -10px; background: var(--popover); box-shadow: var(--shadow-float); }
  }
</style>
