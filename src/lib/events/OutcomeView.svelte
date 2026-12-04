<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { states } from "$lib/tasks/api";
  import { named, ratings, type Event_ } from "./api";
  let { event }: { event: Event_ } = $props();
  const r = $derived(event.results);
  const rows = [["attended", "Came"], ["prospects", "Prospects"], ["leads", "Leads"], ["clients", "Clients"]] as const;
</script>

<section class="card">
  <div class="mb-3 flex flex-wrap items-center gap-2">
    <h2 class="mr-auto">Outcome</h2>
    <Button href="/events/{event.record.id}/outcome">{r.outcome ? "Edit outcome" : "Add outcome"}</Button>
  </div>
  <div class="grid grid-cols-2 gap-3 sm:grid-cols-4">
    {#each rows as [key, label] (key)}
      {@const own = r.outcome?.[key] ?? null}
      <div><p class="text-2xl font-extrabold">{own ?? r.counts[key]}</p><p class="text-muted-foreground text-sm">{label}{own === null ? ", from your list" : `, your list says ${r.counts[key]}`}</p></div>
    {/each}
  </div>
  <p class="text-muted-foreground mt-2 text-sm">Prospects, leads and clients are people marked as came, by how they are listed.</p>
  {#if r.outcome}
    <dl class="facts">
      {#if r.outcome.override_reason}<dt>Why the counts differ</dt><dd>{r.outcome.override_reason}</dd>{/if}
      <dt>Rating</dt><dd>{named(ratings, r.outcome.rating ?? "")}</dd>
      <dt>Follow-up</dt>
      <dd>
        {#if r.outcome.follow_up === 0}Not needed
        {:else if r.follow_up}<a class="underline" href="/tasks/{r.follow_up.id}">Task due {day(r.follow_up.due_date)}</a> <Chip tone={r.follow_up.state === "open" ? "info" : "plain"}>{named(states, r.follow_up.state)}</Chip>
        {:else}Needed, but it has no task. Edit the outcome to set a date.{/if}
      </dd>
    </dl>
    {#if r.outcome.notes}<h2 class="mt-4">Notes</h2><p class="mt-1 whitespace-pre-wrap">{r.outcome.notes}</p>{/if}
    {#if r.outcome.follow_up_notes}<h2 class="mt-4">Follow-up notes</h2><p class="mt-1 whitespace-pre-wrap">{r.outcome.follow_up_notes}</p>{/if}
  {:else}<Empty title="No outcome yet" detail="After the event, record how it went." />{/if}
</section>
