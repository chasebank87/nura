<script lang="ts">
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { money, plural } from "$lib/app/format";
  import { keyAction, pick, rowSelects, set, type Mods } from "$lib/app/picks";
  import SelectBar from "$lib/app/SelectBar.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import Avatar from "$lib/customers/Avatar.svelte";
  import { events, named, roles, type Event_ } from "./api";
  import Seats from "./Seats.svelte";
  let { event }: { event: Event_ } = $props();

  let text = $state("");
  const shown = $derived(event.attendees.filter((a) => `${a.name} ${a.email ?? ""} ${a.phone ?? ""}`.toLowerCase().includes(text.trim().toLowerCase())));
  const base = $derived(`/events/${event.record.id}/people`);

  // Several people at once, for marking who came after the door closes. Only people in view count.
  let selected = $state<string[]>([]);
  let anchor = $state<string | null>(null);
  const picked = $derived(new Set(selected));
  const chosen = $derived(shown.filter((a) => picked.has(a.id)));
  const clear = () => { selected = []; anchor = null; };
  const click = (id: string, mods: Mods) => ({ selected, anchor } = pick(selected, id, shown.map((a) => a.id), anchor, mods));
  const every = (on: boolean) => { selected = on ? set(selected, shown.map((a) => a.id), true) : []; anchor = null; };
  function rowClick(e: MouseEvent, id: string) {
    // A click on the box itself is the box's to handle, or it would count twice.
    if (!rowSelects(e)) return;
    e.preventDefault();
    click(id, { shiftKey: e.shiftKey });
  }
  // Shift-clicking a row would also select its text.
  const noText = (e: MouseEvent) => e.shiftKey && e.preventDefault();
  function keys(e: KeyboardEvent) {
    const action = keyAction(e);
    if (action === "clear" && selected.length) { clear(); e.preventDefault(); }
    else if (action === "all" && shown.length) { every(true); e.preventDefault(); }
  }
  async function mark(attended: boolean | null, done: (people: string) => string) {
    const ids = chosen.map((a) => a.id);
    if (await act(() => events.checkInMany(ids, attended), done(plural(ids.length, "person", "people")))) clear();
  }
</script>

<div class="split">
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <section class="card" aria-label="People" onkeydown={keys}>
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
      {#if shown.length > 1}
        <label class="mb-1 flex items-center gap-3 px-2 text-sm font-semibold"><input type="checkbox" class="tick" checked={chosen.length === shown.length} indeterminate={chosen.length > 0 && chosen.length < shown.length}
          onchange={(e) => every(e.currentTarget.checked)} />Select all {shown.length.toLocaleString()}</label>
      {/if}
      <ul class={["grid gap-1.5", chosen.length && "mb-3"]}>
        {#each shown as a (a.id)}
          <!-- ⌘, Ctrl and Shift clicks select. The box is the way in for the keyboard and VoiceOver. -->
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <li class="flex flex-wrap items-center gap-3 rounded-3xl px-2 py-2" class:on={picked.has(a.id)} onclickcapture={(e) => rowClick(e, a.id)} onmousedown={noText}>
            <input type="checkbox" class="tick" aria-label="Select {a.name}" checked={picked.has(a.id)} onclick={(e) => click(a.id, e)} />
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
      <!-- Straight in the card, so on a phone it stays in view while the list scrolls. -->
      <SelectBar count={chosen.length} onclear={clear}>
        <Button size="sm" onclick={() => mark(true, (p) => `${p} checked in`)}>Check in</Button>
        <Button size="sm" variant="secondary" onclick={() => mark(false, (p) => `${p} marked as did not come`)}>Did not come</Button>
        <Button size="sm" variant="secondary" onclick={() => mark(null, (p) => `Check-in cleared for ${p}`)}>Clear check-in</Button>
      </SelectBar>
    {/if}
  </section>
  <div class="grid gap-3.5">
    <section class="card"><Seats capacity={event.record.capacity} registered={event.results.counts.registered} /></section>
    <section class="card"><h2>Cost so far</h2><p class="mt-2 text-2xl font-extrabold">{money(event.results.total_cost)}</p></section>
  </div>
</div>

<style>
  /* A selected person is tinted, so a range shows at a glance. */
  li.on { background: color-mix(in srgb, var(--section) 9%, var(--card)); }
</style>
