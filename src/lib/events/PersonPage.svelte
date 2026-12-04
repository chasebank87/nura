<script lang="ts">
  import { goto } from "$app/navigation";
  import { act } from "$lib/app/call";
  import Empty from "$lib/app/Empty.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { events, type Attendee } from "./api";
  import AttendeeCustomer from "./AttendeeCustomer.svelte";
  import AttendeeForm from "./AttendeeForm.svelte";

  let { eventId, id }: { eventId: string; id: string } = $props();
  const event = new Loaded(() => events.get(eventId));

  async function remove(person: Attendee) {
    // Leave only after it worked. The toast offers undo.
    if (await act(() => events.removeAttendee(id), `${person.name} removed`)) await goto(`/events/${eventId}`);
  }
</script>

<Section from={event}>
  {#snippet children(e)}
    {@const person = e.attendees.find((a) => a.id === id)}
    {#if person}
      <AttendeeForm event={e} {person}>
        {#snippet side()}
          <AttendeeCustomer event={e} {person} />
          <section class="card grid gap-2"><h2>Remove from this event</h2><p class="text-muted-foreground text-sm">A linked customer stays.</p><Button variant="ghost" onclick={() => remove(person)}>Remove person</Button></section>
        {/snippet}
      </AttendeeForm>
    {:else}
      <section class="card"><Empty mood="worry" heading="h1" title="This person is not on the list" detail="The entry may have been removed."><Button href="/events/{eventId}">Back to event</Button></Empty></section>
    {/if}
  {/snippet}
</Section>
