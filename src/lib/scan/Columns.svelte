<script lang="ts">
  import type { Page } from "./api";
  // The columns that were found, over a small picture of the page.
  let { page, url, number }: { page: Page; url: string | undefined; number: number } = $props();

  const ratio = $derived((page.height ?? 1) / (page.width ?? 1));
  const edges = $derived(page.columns?.edges ?? []);
</script>

<figure class="grid gap-1">
  <div class="sheet" style="aspect-ratio:{1 / ratio}">
    {#if url}<img src={url} alt="Page {number} with its columns" draggable="false" />
      <svg viewBox="0 0 1 {ratio}" preserveAspectRatio="none" aria-hidden="true">
        {#each edges as [top, bottom], i (i)}
          {@const next = edges[i + 1] ?? [top + 0.06, bottom + 0.06]}
          <polygon class:odd={i % 2 === 1} points="{top},0 {next[0]},0 {next[1]},{ratio} {bottom},{ratio}" />
          <line x1={top} y1="0" x2={bottom} y2={ratio} />
        {/each}
      </svg>
    {:else}<span class="p-3 text-sm" role="status">{url === "" ? "This picture can't be shown." : "Loading"}</span>{/if}
  </div>
  <figcaption class="text-sm"><b>Page {number}</b> {page.columns?.named ? "has the column names" : page.columns?.sure ? "fits" : "fits badly, so check it"}</figcaption>
</figure>

<style>
  .sheet { position: relative; overflow: hidden; border-radius: 16px; background: #fff; color: #352d48; }
  img, svg { position: absolute; inset: 0; width: 100%; height: 100%; }
  /* The page is white in both themes. */
  polygon { fill: #2c5cc51c; }
  polygon.odd { fill: #a537821c; }
  line { stroke: #a53782; stroke-width: 1.2px; vector-effect: non-scaling-stroke; }
</style>
