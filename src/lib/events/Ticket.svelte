<script lang="ts">
  import type { Snippet } from "svelte";
  import Chip from "$lib/app/Chip.svelte";
  import Crumbs from "$lib/app/Crumbs.svelte";
  import { day } from "$lib/app/format";
  import Nura from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { hours, kinds, named, statuses, statusTone, weekday, type Record_ } from "./api";
  let { event, pastDue, actions }: { event: Record_; pastDue: boolean; actions: Snippet } = $props();
</script>

<header class="ticket">
  <div class="text">
    <Crumbs trail={[{ label: "Events", href: "/events" }, { label: event.name }]} />
    <h1>{event.name}</h1>
    <p>{weekday(event.date)}, {day(event.date, "long")}{hours(event) ? `, ${hours(event)}` : ", no time set"}</p>
    <p>{event.location ?? "No place set"}</p>
    <p class="mt-2 flex flex-wrap gap-1.5">
      <Chip tone={statusTone(event.status)}>{named(statuses, event.status)}</Chip><Chip>{named(kinds, event.kind)}</Chip>
      {#if pastDue}<Chip tone="warn">Past, still open</Chip>{/if}
      {#if event.registration}<Chip>Registration needed</Chip>{/if}
    </p>
  </div>
  <div class="actions">{@render actions()}</div>
  {#if prefs.show_nura}<div class="stub"><Nura mood={event.status === "cancelled" ? "sleep" : "happy"} size={92} /></div>{/if}
</header>

<style>
  .ticket {
    --r: 13px; display: flex; flex-wrap: wrap; align-items: center; gap: 14px; padding: 26px 38px; border-radius: 32px; background: var(--section-soft);
    mask: radial-gradient(var(--r) at 0 50%, #0000 98%, #000) left / 51% 100% no-repeat, radial-gradient(var(--r) at 100% 50%, #0000 98%, #000) right / 51% 100% no-repeat;
  }
  .text { flex: 1 1 240px; min-width: 0; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .stub { padding-left: 22px; border-left: 3px dashed color-mix(in srgb, var(--section) 45%, transparent); }
  @container page (width < 786px) { .stub { display: none; } }
</style>
