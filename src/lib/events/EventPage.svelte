<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { act } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import { plural } from "$lib/app/format";
  import Review from "$lib/app/Review.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import PinButton from "$lib/app/PinButton.svelte";
  import { memory } from "$lib/app/recents.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import LinkedDocuments from "$lib/documents/LinkedDocuments.svelte";
  import History from "$lib/settings/History.svelte";
  import { events, type Event_, type Preview } from "./api";
  import OutcomeView from "./OutcomeView.svelte";
  import People from "./People.svelte";
  import Policies from "./Policies.svelte";
  import Results from "./Results.svelte";
  import Ticket from "./Ticket.svelte";

  let { id }: { id: string } = $props();
  const event = new Loaded(() => events.get(id));
  let deleting = $state(false);
  let preview = $state<Preview>();
  $effect(() => { if (event.code === "not_found") void memory.forget({ kind: "event", id }); });

  const tabs = (e: Event_) => [["people", `People ${e.attendees.length}`], ["policies", `Policies ${e.policies.length}`], ["costs", "Costs and results"], ["outcome", "Outcome"], ["documents", "Documents"], ["about", "About"]] as const;
  const tab = $derived(page.url.searchParams.get("tab") ?? "people");

  async function askDelete() {
    preview = await events.preview(id).catch(() => undefined);
    deleting = true;
  }

  async function remove() {
    const receipt = await act(() => events.remove(id), "Moved to Trash");
    if (receipt) {
      await goto("/events");
      // After leaving, so the page can't record the visit again. Undo brings it back on the next visit.
      void memory.forget({ kind: "event", id });
    }
    return receipt !== null;
  }
</script>

<Section from={event}>
  {#snippet children(e)}
    <Ticket event={e.record} pastDue={e.past_due}>
      {#snippet actions()}
        <PinButton kind="event" {id} name={e.record.name} />
        {#if e.past_due}<Button onclick={() => act(() => events.save(id, { status: "completed" }, e.record.version), "Event completed")}>Mark completed</Button>{/if}
        <Button variant="secondary" href="/events/{id}/edit">Edit</Button>
        <Button variant="ghost" onclick={askDelete}>Delete</Button>
      {/snippet}
    </Ticket>
    {#if e.overlaps.length}
      <p class="note">This overlaps {#each e.overlaps as o, i (o.id)}{i ? " and " : ""}<a class="font-bold underline" href="/events/{o.id}">{o.name}</a>{/each}.</p>
    {/if}
    <Review table="event" {id} marks={e.record.review} />
    <div class="flex flex-wrap gap-1.5" role="group" aria-label="Event sections">
      {#each tabs(e) as [key, label] (key)}
        <button type="button" class="pill" aria-pressed={tab === key} onclick={() => goto(`?tab=${key}`, { replaceState: true, keepFocus: true, noScroll: true })}>{label}</button>
      {/each}
    </div>
    {#if tab === "policies"}<Policies event={e} />
    {:else if tab === "costs"}<Results event={e} />
    {:else if tab === "outcome"}<OutcomeView event={e} />
    {:else if tab === "documents"}<LinkedDocuments kind="event" {id} title={e.record.name} />
    {:else if tab === "about"}
      <section class="card">
        <h2>Description</h2><p class="mt-1 whitespace-pre-wrap">{e.record.description ?? "None"}</p>
        <h2 class="mt-4">Your notes</h2><p class="mt-1 whitespace-pre-wrap">{e.record.notes ?? "None"}</p>
      </section>
    {:else}<People event={e} />{/if}
    <History table="event" {id} />
    <Ask bind:open={deleting} title="Move {e.record.name} to Trash?" detail="You can restore this for 30 days." action="Move to Trash" danger disabled={!preview} onconfirm={remove}>
      {#if preview}
        <p>Also going to Trash: {plural(preview.attendees, "attendee entry", "attendee entries")}, {plural(preview.policies, "policy link")}, {plural(preview.outcomes, "outcome")} and {plural(preview.follow_up, "follow-up task")}.</p>
        <p>Staying: every customer and policy, {plural(preview.tasks, "other task")}, {plural(preview.activities, "activity", "activities")} and {plural(preview.documents, "document")}. They lose this link until you restore the event.</p>
      {:else}<p role="alert">The related records couldn't be counted, so nothing can be deleted.</p>{/if}
    </Ask>
  {/snippet}
</Section>
