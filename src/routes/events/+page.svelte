<script lang="ts">
  import { MediaQuery } from "svelte/reactivity";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, money, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { events, hours, kinds, named, nearness, seats, statuses, statusTone, type Listed } from "$lib/events/api";
  import EventCard from "$lib/events/EventCard.svelte";
  import Month from "$lib/events/Month.svelte";

  const list = new Loaded(events.list);
  // A phone opens on the list, since a month grid has no room for event names. Either view can still be chosen.
  const phone = new MediaQuery("max-width: 700px");
  const view = $derived.by(() => {
    const asked = page.url.searchParams.get("view");
    return asked === "list" || asked === "month" ? asked : phone.current ? "list" : "month";
  });
  const asked = $derived(page.url.searchParams.get("month") ?? "");
  const month = $derived(/^\d{4}-(0[1-9]|1[0-2])$/.test(asked) ? asked : todayText().slice(0, 7));
  const show = (query: string) => goto(query, { replaceState: true, keepFocus: true, noScroll: true });

  const columns: Column<Listed>[] = [
    { key: "name", label: "Name", value: (e) => e.name },
    { key: "when", label: "When", value: (e) => nearness(e.date) },
    { key: "status", label: "Status", value: (e) => named(statuses, e.status) },
    { key: "kind", label: "Type", value: (e) => named(kinds, e.kind) },
    { key: "seats", label: "Registered", value: (e) => e.registered, numeric: true },
    { key: "came", label: "Came", value: (e) => e.attended, numeric: true },
    { key: "policies", label: "Policies", value: (e) => e.policies, numeric: true },
    { key: "cost", label: "Cost", value: (e) => e.total_cost, numeric: true },
    { key: "overlaps", label: "Overlaps", value: (e) => e.overlaps.map((o) => o.name).join(" and ") || null },
  ];
  const filters = [
    ...statuses.map(([key, label]) => ({ label, match: (e: Listed) => e.status === key })),
    { label: "Past, still open", match: (e: Listed) => e.past_due === 1 },
    { label: "Overlapping", match: (e: Listed) => e.overlaps.length > 0 },
  ];
</script>

<Hero title="Events" detail={list.data ? plural(list.data.length, "event") : ""} mood="happy" prop="calendar">
  {#snippet actions()}
    <Button href="/events/new">New event</Button>
  {/snippet}
</Hero>
<Section from={list}>
  {#snippet children(rows)}
    {#if rows.length === 0}
      <section class="card"><Empty title="No events yet" detail="Plan your first event."><Button href="/events/new">New event</Button></Empty></section>
    {:else}
      <div class="segment" role="group" aria-label="View">
        <button type="button" class="pill" aria-pressed={view === "month"} onclick={() => show("?view=month")}>Month</button>
        <button type="button" class="pill" aria-pressed={view === "list"} onclick={() => show("?view=list")}>List</button>
      </div>
    {#if view === "month"}
      <Month events={rows} {month} onmonth={(to) => show(`?view=month&month=${to}`)} />
    {:else}
      <DataList name="events" {rows} {columns} {filters} sort="when" find={(e) => `${e.name} ${e.location ?? ""}`} href={(e) => `/events/${e.id}`}>
        {#snippet card(e)}<EventCard event={e} />{/snippet}
        {#snippet cell(e, key)}
          {#if key === "when"}{day(e.date)}{hours(e) ? `, ${hours(e)}` : ""}
          {:else if key === "status"}<Chip tone={e.past_due ? "warn" : statusTone(e.status)}>{named(statuses, e.status)}{e.past_due ? ", past" : ""}</Chip>
          {:else if key === "kind"}{named(kinds, e.kind)}
          {:else if key === "seats"}{seats(e, e.registered)}
          {:else if key === "came"}{e.attended}
          {:else if key === "policies"}{e.policies}
          {:else if key === "cost"}{money(e.total_cost)}
          {:else if key === "overlaps"}{e.overlaps.map((o) => o.name).join(" and ") || "None"}
          {:else}{e.name}{/if}
        {/snippet}
        {#snippet empty()}<Empty title="No events yet" />{/snippet}
      </DataList>
    {/if}
    {/if}
  {/snippet}
</Section>
