<script lang="ts">
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { insights } from "./api";
  import { card, EMPTY } from "./card";

  // Its own load, so a failure here shows Section's retry without touching the rest of Today.
  const week = new Loaded(insights.get);
</script>

<Section from={week}>
  {#snippet children(data)}
    {@const shown = card(data)}
    {#if shown.state !== "hidden"}
      <section class="card" aria-labelledby="nura-week">
        <div class="mb-2 flex items-center gap-3">
          <h2 id="nura-week" class="flex-1">Nura's week</h2>
          <Button size="sm" variant="secondary" href="/insights">All insights</Button>
        </div>
        {#if shown.state === "empty"}
          <p class="text-muted-foreground">{EMPTY}</p>
        {:else}
          <ul class="grid gap-2">
            {#each shown.items as item (item.id)}
              <li class="finding">
                <p>{item.text}</p>
                <Button size="sm" variant="secondary" href={item.href}>{item.button}</Button>
              </li>
            {/each}
          </ul>
          {#if shown.more}<p class="mt-2 text-muted-foreground text-sm">{shown.more === 1 ? "1 more finding is" : `${shown.more} more findings are`} on the Insights page.</p>{/if}
        {/if}
      </section>
    {/if}
  {/snippet}
</Section>

<style>
  .finding { display: grid; justify-items: start; gap: 8px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
</style>
