<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { day } from "$lib/app/format";
  import { hours, named, seats, statuses, statusTone, type Listed } from "./api";
  let { event: e }: { event: Listed } = $props();
</script>

<a href="/events/{e.id}" class="card lift grid content-start gap-2">
  <span class="flex items-start gap-2"><b class="min-w-0 flex-1 break-words">{e.name}</b><Chip tone={statusTone(e.status)}>{named(statuses, e.status)}</Chip></span>
  <span class="text-muted-foreground">{day(e.date)}{hours(e) ? `, ${hours(e)}` : ""}</span>
  {#if e.location}<span class="text-muted-foreground truncate text-sm">{e.location}</span>{/if}
  <span class="text-sm">{e.status === "completed" ? `${e.attended} came` : seats(e, e.registered)}</span>
  {#if e.past_due}<span><Chip tone="warn">Past, still open</Chip></span>{/if}
  {#if e.overlaps.length}<span class="text-sm font-semibold" style:color="var(--warn)">Overlaps {e.overlaps.map((o) => o.name).join(" and ")}</span>{/if}
</a>
