<script lang="ts">
  // A frozen chart with its exact figures, drawn on the device, and its table view. The model only had the released numbers.
  import { call } from "$lib/app/call";
  import { CAPTION, type Bar, type ChartView as Chart } from "./copy";

  // A saved insight's copy comes as `given`; a chart in a conversation is read by its handle.
  let { conversation = "", handle = "", given }: { conversation?: string; handle?: string; given?: Chart } = $props();
  const uid = $props.id();
  let read = $state.raw<Chart | null>(null);
  const chart = $derived(given ?? read);
  let table = $state(false);
  $effect(() => {
    if (given || !handle) return;
    void call<Chart | null>("ai_show_chart", { conversation, handle }).then((c) => (read = c), () => (read = null));
  });
  const most = (bars: Bar[]) => Math.max(1, ...bars.map((b) => Math.abs(b.value)));
</script>

{#if chart && chart.series.some((s) => s.bars.length)}
  <figure class="chart" aria-labelledby="{uid}-cap">
    {#each chart.series as s, i (i)}
      {#if table}
        <table class="w-full text-sm">
          <caption class="sr-only">{s.measure}</caption>
          <thead><tr><th scope="col" class="text-left">Group</th><th scope="col" class="text-right">{s.measure}</th></tr></thead>
          <tbody>
            {#each [...s.bars, ...(s.unknown ? [s.unknown] : []), ...(s.total ? [s.total] : [])] as b, j (j)}<tr><th scope="row" class="text-left font-normal">{b.label}</th><td class="text-right">{b.text}</td></tr>{/each}
          </tbody>
        </table>
      {:else}
        <ul class="bars" aria-hidden="true">
          {#each s.bars as b, j (j)}
            <li><span class="label">{b.label}</span><span class="track"><i style:width="{(Math.abs(b.value) / most(s.bars)) * 100}%"></i></span><b>{b.text}</b></li>
          {/each}
        </ul>
        {#if s.total}<p class="text-muted-foreground text-xs" aria-hidden="true">{s.total.label}: {s.total.text}{s.unknown ? `. ${s.unknown.label}: ${s.unknown.text}` : ""}</p>{/if}
      {/if}
    {/each}
    <button type="button" class="toggle" aria-pressed={table} onclick={() => (table = !table)}>{table ? "Show chart" : "Show table"}</button>
    <figcaption id="{uid}-cap" class="text-muted-foreground text-xs">{chart.caption || CAPTION} As of {chart.as_of}.</figcaption>
  </figure>
{/if}

<style>
  .chart { display: grid; gap: 8px; margin: 8px 0; padding: 12px; border-radius: 20px; background: var(--background); }
  .bars { display: grid; gap: 6px; }
  .bars li { display: grid; grid-template-columns: minmax(0, 9rem) minmax(0, 1fr) auto; gap: 8px; align-items: center; font-size: 13px; }
  .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .track { height: 10px; border-radius: 99px; background: var(--secondary); overflow: hidden; }
  .track i { display: block; height: 100%; border-radius: 99px; background: var(--section, var(--primary)); }
  .toggle { justify-self: start; min-height: 32px; padding: 0 12px; border-radius: var(--pebble-4); background: var(--secondary); font-size: 13px; font-weight: 700; }
  @media (pointer: coarse) { .toggle { min-height: 44px; } }
  th, td { padding: 4px 0; }
</style>
