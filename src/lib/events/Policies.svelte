<script lang="ts">
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { Button } from "$lib/components/ui/button";
  import { events, linkKinds, named, type Event_ } from "./api";
  let { event }: { event: Event_ } = $props();
  const base = $derived(`/events/${event.record.id}/policies`);
</script>

<section class="card">
  <div class="mb-3 flex flex-wrap items-center gap-2"><h2 class="mr-auto">Policies from this event</h2><Button variant="secondary" href="{base}/new">Link policy</Button><Button href="/policies/new?event={event.record.id}">New policy</Button></div>
  {#if event.policies.length === 0}
    <Empty title="No policies linked" detail="Add or link a policy that this event helped you sell." />
  {:else}
    <ul class="grid gap-1.5">
      {#each event.policies as p (p.id)}
        <li class="flex flex-wrap items-center gap-3 rounded-3xl px-2 py-2">
          <span class="min-w-40 flex-1">
            <a class="block font-bold" href="/policies/{p.policy_id}">{p.customer_name}, {p.plan_name}</a>
            <span class="text-muted-foreground text-sm">{p.carrier}, {p.policy_status}. {named(linkKinds, p.kind)}{p.source ? `, ${p.source}` : ""}</span>
            {#if p.notes}<span class="block text-sm whitespace-pre-wrap">{p.notes}</span>{/if}
          </span>
          {#if p.is_primary}<Chip tone="good">Main event</Chip>
          {:else}<Chip>{p.primary_event ? `Counted under ${p.primary_event}` : "No main event"}</Chip>{/if}
          <Button size="sm" variant="secondary" href="{base}/{p.id}">Edit<span class="sr-only"> link to {p.plan_name}</span></Button>
          <Button size="sm" variant="ghost" onclick={() => act(() => events.removePolicy(p.id), "Link removed")}>Remove<span class="sr-only"> link to {p.plan_name}</span></Button>
        </li>
      {/each}
    </ul>
    <p class="text-muted-foreground mt-3 text-sm">A policy's expected money counts once, under its main event.</p>
  {/if}
</section>
