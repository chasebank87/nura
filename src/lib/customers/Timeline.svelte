<script lang="ts">
  import { CalendarDays, Check, FileText, MessageCircle, PencilLine, ShieldCheck } from "@lucide/svelte";
  import { clock, day } from "$lib/app/format";
  import Empty from "$lib/app/Empty.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import type { Entry } from "./api";
  let { entries, brief = false }: { entries: Entry[]; brief?: boolean } = $props();
  const uid = $props.id();
  const kinds = [["", "Everything"], ["contact", "Contact"], ["policies", "Policies"], ["tasks", "Tasks"], ["documents", "Documents"], ["events", "Events"], ["changes", "Changes"]] as const;
  const icons = { contact: MessageCircle, policies: ShieldCheck, tasks: Check, documents: FileText, events: CalendarDays, changes: PencilLine } as Record<string, typeof Check>;
  let kind = $state("");
  let from = $state("");
  let to = $state("");
  let shown = $state(100);
  // An entry without a date can't be inside a date range.
  const found = $derived(entries.filter((e) => (!kind || e.kind === kind) && (!from || (e.date !== null && e.date >= from)) && (!to || (e.date !== null && e.date <= to))));
  const visible = $derived(found.slice(0, brief ? 4 : shown));
</script>

{#if !brief}
  <div class="flex flex-wrap items-end gap-3">
    <div class="flex flex-wrap gap-1.5" role="group" aria-label="Type">{#each kinds as [key, label] (key)}<button type="button" class="pill" aria-pressed={kind === key} onclick={() => (kind = key)}>{label} {entries.filter((e) => !key || e.kind === key).length.toLocaleString()}</button>{/each}</div>
    <div class="grid gap-1"><Label for="{uid}-from">From</Label><Input id="{uid}-from" type="date" bind:value={from} /></div>
    <div class="grid gap-1"><Label for="{uid}-to">To</Label><Input id="{uid}-to" type="date" bind:value={to} /></div>
  </div>
{/if}
<section class="card">
  {#if brief}<h2>Recent history</h2>{/if}
  {#if found.length === 0}
    {#if entries.length === 0}<p class="text-muted-foreground mt-2">Nothing has happened yet.</p>
    {:else}<Empty mood="happy" title="Nothing matches" detail="Try another type or date."><button type="button" class="pill" onclick={() => { kind = from = to = ""; }}>Clear filters</button></Empty>{/if}
  {:else}
    <ol class="mt-2 grid gap-3">
      {#each visible as e, i (i)}
        {@const Icon = icons[e.kind] ?? Check}
        <li class="flex gap-3"><span class="icon"><Icon size={16} aria-hidden="true" /></span>
          <span class="min-w-0">{#if e.href}<a class="font-bold underline-offset-2 hover:underline" href={e.href}>{e.title}</a>{:else}<b>{e.title}</b>{/if}
            <span class="text-muted-foreground block text-sm">{e.date ? day(e.date) : "Date unknown"}{e.time ? `, ${clock(e.time)}` : ""}{#if e.detail}<span class="whitespace-pre-wrap">. {e.detail}</span>{/if}</span></span></li>
      {/each}
    </ol>
    {#if !brief && visible.length < found.length}<Button class="mt-4" variant="secondary" onclick={() => (shown += 100)}>Show more, {(found.length - visible.length).toLocaleString()} left</Button>{/if}
  {/if}
</section>

<style>
  .icon { display: grid; place-items: center; flex: none; width: 32px; height: 32px; border-radius: var(--pebble-1); background: var(--section-soft); color: var(--section); }
  li:nth-child(3n + 2) > .icon { border-radius: var(--pebble-3); }
  li:nth-child(3n) > .icon { border-radius: var(--pebble-4); }
</style>
