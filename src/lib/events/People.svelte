<script lang="ts">
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { money } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import Avatar from "$lib/customers/Avatar.svelte";
  import { events, named, roles, type Event_ } from "./api";
  import Seats from "./Seats.svelte";
  let { event }: { event: Event_ } = $props();

  let text = $state("");
  const shown = $derived(event.attendees.filter((a) => `${a.name} ${a.email ?? ""} ${a.phone ?? ""}`.toLowerCase().includes(text.trim().toLowerCase())));
  const base = $derived(`/events/${event.record.id}/people`);
</script>

<div class="split">
  <section class="card">
    <div class="mb-3 flex flex-wrap items-center gap-2">
      <h2 class="mr-auto">People</h2>
      {#if event.attendees.length > 8}<Input class="max-w-52" type="search" aria-label="Find a person" placeholder="Find a person" bind:value={text} />{/if}
      <Button href="{base}/new">Add person</Button>
    </div>
    {#if event.attendees.length === 0}
      <Empty title="Nobody on the list yet" detail="Add people as they register or arrive." />
    {:else if shown.length === 0}
      <p role="status">Nobody matches.</p>
    {:else}
      <ul class="grid gap-1.5">
        {#each shown as a (a.id)}
          <li class="flex flex-wrap items-center gap-3 rounded-3xl px-2 py-2">
            <Avatar name={a.name} size={40} />
            <span class="min-w-36 flex-1">
              <a class="block font-bold" href="{base}/{a.id}">{a.name}</a>
              <span class="text-muted-foreground text-sm">{named(roles, a.role)}, {a.customer_name ? "customer" : "not a customer yet"}{a.registered ? "" : ", not registered"}</span>
            </span>
            {#if a.attended === 1}
              <Chip tone="good">Came</Chip>
              <Button size="sm" variant="ghost" onclick={() => act(() => events.checkIn(a.id, null), "Check-in removed")}>Undo check-in<span class="sr-only"> for {a.name}</span></Button>
            {:else}
              {#if a.attended === 0}<Chip>Did not come</Chip>{/if}
              <Button size="sm" variant="secondary" onclick={() => act(() => events.checkIn(a.id, true), `${a.name} checked in`)}>Check in<span class="sr-only"> {a.name}</span></Button>
            {/if}
            {#if !a.customer_name}<Button size="sm" variant="ghost" href="{base}/{a.id}#customer">Make customer<span class="sr-only"> from {a.name}</span></Button>{/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
  <div class="grid gap-3.5">
    <section class="card"><Seats capacity={event.record.capacity} registered={event.results.counts.registered} /></section>
    <section class="card"><h2>Cost so far</h2><p class="mt-2 text-2xl font-extrabold">{money(event.results.total_cost)}</p></section>
  </div>
</div>
