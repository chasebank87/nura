<script lang="ts">
  import { day, plural, todayText } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import { birthdays, turning65 } from "./birthdays";
  // On Today: people who become eligible for Medicare soon, and birthdays worth a call or a card.
  const people = new Loaded(customers.list);
  const when = (days: number) => (days === 0 ? "today" : days === 1 ? "tomorrow" : `in ${plural(days, "day")}`);
</script>

<Section from={people}>
  {#snippet children(all)}
    {@const today = todayText()}
    {@const soon = turning65(all, today, 182)}
    {@const near = birthdays(all, today, 14).filter((p) => p.age !== 65)}
    {#if all.length}
      <section class="card" aria-labelledby="born">
        <h2 id="born">Birthdays and turning 65</h2>
        {#if soon.length}
          <p class="mt-3 text-sm font-semibold">Turning 65 in the next six months</p>
          <ul class="mt-1 grid gap-1">
            {#each soon.slice(0, 6) as p (p.id)}<li><a class="underline" href="/customers/{p.id}">{p.name}</a> <span class="text-muted-foreground text-sm">on {day(p.on)}, {when(p.days)}</span></li>{/each}
          </ul>
          {#if soon.length > 6}<p class="text-muted-foreground text-sm">And {(soon.length - 6).toLocaleString()} more.</p>{/if}
        {/if}
        {#if near.length}
          <p class="mt-3 text-sm font-semibold">Birthdays in the next two weeks</p>
          <ul class="mt-1 grid gap-1">
            {#each near.slice(0, 6) as p (p.id)}<li><a class="underline" href="/customers/{p.id}">{p.name}</a> <span class="text-muted-foreground text-sm">turns {p.age} {when(p.days)}</span></li>{/each}
          </ul>
          {#if near.length > 6}<p class="text-muted-foreground text-sm">And {(near.length - 6).toLocaleString()} more.</p>{/if}
        {/if}
        {#if !soon.length && !near.length}
          <p class="text-muted-foreground mt-2">No birthdays in the next two weeks, and nobody turns 65 in the next six months.</p>
        {/if}
      </section>
    {/if}
  {/snippet}
</Section>
