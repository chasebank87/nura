<script lang="ts">
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { insights } from "./api";
  import { card, EMPTY, pinned } from "./card";
  import Narrated from "./Narrated.svelte";

  // Its own load, so a failure here shows Section's retry without touching the rest of Today.
  const week = new Loaded(insights.get);
</script>

<Section from={week}>
  {#snippet children(data)}
    {@const shown = card(data)}
    {@const saved = pinned(data)}
    {#if shown.state !== "hidden" || saved.length}
      <section class="card" aria-labelledby="nura-week">
        <div class="mb-2 flex items-center gap-3">
          <h2 id="nura-week" class="flex-1">Nura's week</h2>
          <Button size="sm" variant="secondary" href="/insights">All insights</Button>
        </div>
        {#if shown.state === "hidden"}
          <!-- Weekly insights are off; only saved insights show. -->
        {:else if shown.state === "empty"}
          <p class="text-muted-foreground">{EMPTY}</p>
        {:else}
          <ul class="grid gap-2">
            {#each shown.items as item (item.id)}
              <li class="finding">
                {#if item.headline && item.why}
                  <p class="font-semibold"><Narrated spans={item.headline} /></p>
                  <p class="text-muted-foreground text-sm"><Narrated spans={item.why} /></p>
                {:else}
                  <p>{item.text}</p>
                {/if}
                {#if item.button && item.href}<Button size="sm" variant="secondary" href={item.href}>{item.button}</Button>{/if}
              </li>
            {/each}
          </ul>
          {#if shown.more}<p class="mt-2 text-muted-foreground text-sm">{shown.more === 1 ? "1 more finding is" : `${shown.more} more findings are`} on the Insights page.</p>{/if}
        {/if}
        {#if saved.length}
          <h3 class="mt-3 mb-2 text-sm font-bold">Saved</h3>
          <ul class="grid gap-2">
            {#each saved as s (s.id)}<li><a class="saved" href={s.href}>{s.title}</a></li>{/each}
          </ul>
        {/if}
      </section>
    {/if}
  {/snippet}
</Section>

<style>
  .finding { display: grid; justify-items: start; gap: 8px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
  .saved { display: flex; align-items: center; min-height: 40px; padding: 0 14px; border-radius: var(--pebble-3); background: var(--background); font-weight: 600; }
  @media (pointer: coarse) { .saved { min-height: 44px; } }
</style>
