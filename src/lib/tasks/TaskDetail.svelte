<script lang="ts">
  import { goto } from "$app/navigation";
  import { act } from "$lib/app/call";
  import DeleteAsk from "$lib/app/DeleteAsk.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { addDays, instant, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import PinButton from "$lib/app/PinButton.svelte";
  import { memory } from "$lib/app/recents.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import LinkedDocuments from "$lib/documents/LinkedDocuments.svelte";
  import History from "$lib/settings/History.svelte";
  import { dues, dueTone, keepFresh, named, priorities, purposes, tasks, when } from "./api";

  let { id }: { id: string } = $props();
  const task = new Loaded(() => tasks.get(id));
  $effect(() => { if (task.code === "not_found") void memory.forget({ kind: "task", id }); });
  let deleting = $state(false);
  $effect(() => keepFresh(task.reload));

  const sources: Record<string, string> = { batch: "A group of tasks", plan: "A plan", policy: "A policy", event: "An event", activity: "A logged activity" };

  async function remove() {
    const receipt = await act(() => tasks.remove([id]), "Moved to Trash");
    if (receipt) {
      await goto("/tasks");
      // After leaving, so the page can't record the visit again. Undo brings it back on the next visit.
      void memory.forget({ kind: "task", id });
    }
    return receipt !== null;
  }
</script>

<Section from={task}>
  {#snippet children(t)}
    <Hero title={t.title} detail={when(t)} trail={[{ label: "Tasks", href: "/tasks" }, { label: t.title }]}>
      {#snippet actions()}
        <PinButton kind="task" {id} name={t.title} />
        <Button variant="ghost" onclick={() => (deleting = true)}>Delete</Button>
        <Button variant="secondary" href="/tasks/{id}/edit">Edit</Button>
        {#if t.state === "open"}
          <Button onclick={() => act(() => tasks.setState([id], "completed"), "Nice, one done.", `Completed ${t.title}`)}>Complete</Button>
        {:else}
          <Button onclick={() => act(() => tasks.setState([id], "open"), "Task reopened")}>Reopen</Button>
        {/if}
      {/snippet}
    </Hero>
    <div class="split">
      <section class="card">
        <h2>Notes</h2>
        <p class="mt-2 whitespace-pre-wrap">{t.notes ?? "No notes."}</p>
        {#if t.state === "open"}
          <h2 class="mt-5">Move it</h2>
          <div class="mt-2 flex flex-wrap gap-2">
            <Button variant="secondary" onclick={() => act(() => tasks.reschedule([id], addDays(todayText(), 1)), "Moved to tomorrow")}>Tomorrow</Button>
            <Button variant="secondary" onclick={() => act(() => tasks.reschedule([id], addDays(todayText(), 7)), "Moved one week from today")}>In one week</Button>
            <Button variant="secondary" onclick={() => act(() => tasks.setState([id], "cancelled"), "Task cancelled")}>Cancel task</Button>
          </div>
        {/if}
      </section>
      <div class="grid gap-3.5">
      <section class="card">
        <h2>About</h2>
        <dl class="facts">
          <dt>State</dt><dd><Chip tone={dueTone(t.due)}>{named(dues, t.due)}</Chip></dd>
          {#if t.completed_at}<dt>Completed</dt><dd>{instant(t.completed_at)}</dd>{/if}
          <dt>Priority</dt><dd>{named(priorities, t.priority)}</dd>
          <dt>Purpose</dt><dd>{named(purposes, t.purpose)}</dd>
          <dt>Follow-up</dt><dd>{t.is_follow_up ? "Yes" : "No"}</dd>
          <dt>Customer</dt><dd>{#if t.customer}<a class="underline" href="/customers/{t.customer_id}">{t.customer}</a>{:else}None{/if}</dd>
          <dt>Policy</dt><dd>{#if t.policy}<a class="underline" href="/policies/{t.policy_id}">{t.policy}</a>{:else}None{/if}</dd>
          <dt>Event</dt><dd>{#if t.event}<a class="underline" href="/events/{t.event_id}">{t.event}</a>{:else}None{/if}</dd>
          {#if t.source_kind}<dt>Came from</dt><dd>{#if t.source_live}<a class="underline" href="/activities/{t.source_ref}">A logged activity</a>{:else}{sources[t.source_kind] ?? "Another record"}{/if}</dd>{/if}
        </dl>
      </section>
      <LinkedDocuments kind="task" {id} title={t.title} />
      </div>
    </div>
    <History table="task" {id} />
    <DeleteAsk bind:open={deleting} table="task" {id} title="Move this task to Trash?" onconfirm={remove} />
  {/snippet}
</Section>
