<script lang="ts">
  // One saved insight on the Insights page: its plain-text title and body, its refs as kind chips and its own copies of
  // the charts, which outlive the conversation it came from.
  import ChartBox from "$lib/ai/ChartBox.svelte";
  import type { ChartView } from "$lib/ai/copy";
  import { call } from "$lib/app/call";
  import type { Saved } from "./api";
  import { refLabels } from "./card";

  let { saved }: { saved: Saved } = $props();
  let charts = $state.raw<ChartView[]>([]);
  $effect(() => {
    void call<ChartView[]>("ai_insight_charts", { insight: saved.id }).then((c) => (charts = c), () => (charts = []));
  });
  const chips = $derived(refLabels(saved.refs));
</script>

<article class="item" id="saved-{saved.id}">
  <h3>{saved.title}</h3>
  <p>{saved.body}</p>
  {#if chips.length}<ul class="chips">{#each chips as c, i (i)}<li>{c}</li>{/each}</ul>{/if}
  {#each charts as chart, i (i)}<ChartBox given={chart} />{/each}
  <p class="text-muted-foreground text-sm">Saved {new Date(saved.created_at * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })}</p>
</article>

<style>
  .item { display: grid; justify-items: start; gap: 8px; padding: 10px 12px; border-radius: 22px; background: var(--background); scroll-margin-top: 80px; }
  .item :global(.chart) { justify-self: stretch; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chips li { padding: 2px 10px; border-radius: var(--pebble-4); background: var(--section-soft); font-size: 13px; font-weight: 600; }
</style>
