<script lang="ts">
  // The narrator's words. A number it wrote bare gets a dotted underline and says Nura didn't get it from the data.
  import type { Inline } from "$lib/ai/copy";

  let { spans }: { spans: Inline[] } = $props();
</script>

{#each spans as s, i (i)}
  {#if s.kind === "unchecked" || s.kind === "from_news"}
    <span class="unchecked" title={s.label}>{s.text}<span class="sr-only"> ({s.label})</span></span>
  {:else if s.kind === "text"}{s.text}{/if}
{/each}

<style>
  .unchecked { text-decoration: underline dotted; text-underline-offset: 3px; text-decoration-thickness: 1.5px; cursor: help; }
</style>
