<script lang="ts">
  import { goto } from "$app/navigation";
  import { act } from "$lib/app/call";
  import DeleteAsk from "$lib/app/DeleteAsk.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { clock, day } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import LinkedDocuments from "$lib/documents/LinkedDocuments.svelte";
  import History from "$lib/settings/History.svelte";
  import { named, states, when } from "$lib/tasks/api";
  import { activities } from "./api";

  let { id }: { id: string } = $props();
  const activity = new Loaded(() => activities.get(id));
  const followUps = new Loaded(() => activities.followUps(id));
  let deleting = $state(false);

  async function remove() {
    const receipt = await act(() => activities.remove(id), "Moved to Trash");
    if (receipt) await goto("/activities");
    return receipt !== null;
  }
</script>

<Section from={activity}>
  {#snippet children(a)}
    {@const name = a.customer ? `${a.type_name}, ${a.customer}` : a.type_name}
    <Hero title={name} trail={[{ label: "Activities", href: "/activities" }, { label: name }]} detail={[day(a.date, "long"), clock(a.time)].filter(Boolean).join(" at ")}>
      {#snippet actions()}
        <Button variant="ghost" onclick={() => (deleting = true)}>Delete</Button>
        <Button href="/activities/{id}/edit">Edit</Button>
      {/snippet}
    </Hero>
    <div class="split">
      <section class="card"><h2>Notes</h2><p class="mt-2 whitespace-pre-wrap">{a.notes || "No notes."}</p></section>
      <div class="grid gap-3.5">
        <section class="card">
          <h2>About</h2>
          <dl class="facts">
            <dt>Type</dt><dd>{a.type_name}</dd>
            <dt>Customer</dt><dd>{#if a.customer}<a class="underline" href="/customers/{a.customer_id}">{a.customer}</a>{:else}None{/if}</dd>
            <dt>Policy</dt><dd>{#if a.policy}<a class="underline" href="/policies/{a.policy_id}">{a.policy}</a>{:else}None{/if}</dd>
            <dt>Event</dt><dd>{#if a.event}<a class="underline" href="/events/{a.event_id}">{a.event}</a>{:else}None{/if}</dd>
          </dl>
        </section>
        <Section from={followUps}>
          {#snippet children(list)}
            {#if list.length}
              <section class="card"><h2>Follow-up</h2>
                <ul class="mt-2 grid gap-2">{#each list as t (t.id)}<li class="flex flex-wrap items-center gap-2"><a class="underline" href="/tasks/{t.id}">{t.title}</a><span class="text-muted-foreground text-sm">{when(t)}</span><Chip>{named(states, t.state)}</Chip></li>{/each}</ul>
              </section>
            {/if}
          {/snippet}
        </Section>
        <LinkedDocuments kind="activity" {id} title={name} />
      </div>
    </div>
    <History table="activity" {id} />
    <DeleteAsk bind:open={deleting} table="activity" {id} title="Move this activity to Trash?" onconfirm={remove} />
  {/snippet}
</Section>
