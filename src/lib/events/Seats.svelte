<script lang="ts">
  import { seats } from "./api";
  let { capacity, registered }: { capacity: number | null; registered: number } = $props();
</script>

<h2>Seats</h2>
<p class="mt-2 text-2xl font-extrabold">{seats({ capacity }, registered)}</p>
{#if capacity !== null && capacity <= 80}
  <div class="seats" aria-hidden="true">{#each { length: capacity } as _, i (i)}<i class:on={i < registered}></i>{/each}</div>
{:else if capacity !== null}
  <div class="bar" aria-hidden="true"><i style:width="{Math.min(100, (registered / capacity) * 100)}%"></i></div>
{/if}
{#if capacity !== null && registered >= capacity}
  <p class="text-warn font-semibold">{registered > capacity ? `${registered - capacity} over the limit` : "Full"}</p>
{/if}

<style>
  .seats { display: flex; flex-wrap: wrap; gap: 6px; margin: 12px 0; }
  .seats i { width: 19px; height: 22px; border-radius: 9px 9px 6px 6px; background: var(--secondary); transition: background 0.25s; }
  .seats i.on { background: var(--section); }
  .bar { height: 14px; margin: 12px 0; border-radius: 99px; overflow: hidden; background: var(--secondary); }
  .bar i { display: block; height: 100%; border-radius: 99px; background: var(--section); }
  .text-warn { color: var(--warn); }
  @media (prefers-reduced-motion: reduce) { .seats i { transition: none; } }
</style>
