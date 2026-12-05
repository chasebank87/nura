<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { age, day, todayText } from "$lib/app/format";
  import { consent, statusName, statusTone, type Listed } from "./api";
  import Avatar, { colorOf } from "./Avatar.svelte";
  let { customer, county }: { customer: Listed; county: string | null } = $props();
  const years = $derived(age(customer.birth_date));
  const may = $derived(consent(customer));
  const late = $derived(customer.next_follow_up !== null && customer.next_follow_up < todayText());
</script>

<a href="/customers/{customer.id}" class="card lift person grid grid-cols-[minmax(0,1fr)] content-start gap-3">
  <svg class="wash" viewBox="0 0 300 72" preserveAspectRatio="none" aria-hidden="true" style:color={colorOf(customer.name)}>
    <path d="M0 0H300V44Q240 76 160 50T0 56z" fill="currentColor" opacity=".5" />
    <path d="M180 26Q214 26 220 16T300 10" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" opacity=".9" /><circle cx="180" cy="26" r="5" fill="currentColor" />
  </svg>
  <span class="who"><Avatar name={customer.name} size={56} /><span class="min-w-0 flex-1"><b class="block truncate" title={customer.name}>{customer.name}</b><span class="text-muted-foreground block truncate text-sm">{years === null ? "Age unknown" : `Age ${years}`}, {county ?? "county unknown"}</span></span></span>
  <span class="flex min-w-0 flex-wrap gap-1.5"><Chip tone={statusTone(customer.status)}>{statusName(customer.status)}</Chip><Chip tone={may.tone}>{may.text}</Chip></span>
  <span class="text-sm" class:text-destructive={late} class:text-muted-foreground={!late}>{customer.next_follow_up ? `Follow-up ${day(customer.next_follow_up)}${late ? ", overdue" : ""}` : "No follow-up"}</span>
</a>

<style>
  .person { position: relative; overflow: hidden; padding-top: 62px; }
  .wash { position: absolute; inset: 0 0 auto; width: 100%; height: 72px; }
  .who { position: relative; display: flex; align-items: center; gap: 12px; min-width: 0; }
  /* The picture sits half on the color, with a ring in the card's own color. */
  .who > :global(.avatar) { margin-top: -28px; box-shadow: 0 0 0 5px var(--card); transition: border-radius 0.5s; }
  @media (hover: hover) { .person:hover .who > :global(.avatar) { border-radius: var(--pebble-2); } }
  @media (prefers-reduced-motion: reduce) { .who > :global(.avatar) { transition: none; } }
</style>
