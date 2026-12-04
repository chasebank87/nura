<script lang="ts">
  import { act } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { consent, customers } from "$lib/customers/api";
  import { events, type Attendee, type Event_, type Match } from "./api";
  import Picker from "./Picker.svelte";

  let { event, person }: { event: Event_; person: Attendee } = $props();
  const people = new Loaded(customers.list);
  const matches = new Loaded(() => events.matches(person.id));
  let choosing = $state(false);
  let making = $state(false);
  const base = $derived(`/events/${event.record.id}/people`);

  const link = (id: string | null, done: string) =>
    act(() => events.saveAttendee(event.record.id, person.id, { customer_id: id }, person.version), done);

  async function make(different: boolean) {
    return (await act(() => events.makeCustomer(person.id, person.version, different), `${person.name} is now a customer`)) !== null;
  }

  const entryOf = (id: string) => event.attendees.find((a) => a.customer_id === id && a.id !== person.id);
  const reason = (m: Match) => `Same ${m.why.join(" and ")}`;
</script>

<section class="card grid gap-3" id="customer">
  <h2>Customer</h2>
  {#if person.customer_name}
    <p>Linked to <a class="font-bold underline" href="/customers/{person.customer_id}">{person.customer_name}</a></p>
    <Button variant="secondary" onclick={() => link(null, "Link removed")}>Remove link</Button>
  {:else}
    <Section from={matches}>
      {#snippet children(found)}
        {#if found.length}
          <p>{found.length === 1 ? "This may be a customer you already have." : "These may be customers you already have."}</p>
          <ul class="grid gap-2">
            {#each found as m (m.id)}
              <li class="note flex flex-wrap items-center gap-2">
                <span class="min-w-32 flex-1"><a class="block font-bold underline" href="/customers/{m.id}">{m.name}</a><span class="text-sm">{reason(m)}</span></span>
                {#if m.attendee_id}<Button size="sm" variant="secondary" href="{base}/{m.attendee_id}">Open their entry</Button>
                {:else}<Button size="sm" onclick={() => link(m.id, "Customer linked")}>Link<span class="sr-only"> {m.name}</span></Button>{/if}
              </li>
            {/each}
          </ul>
          <Button variant="secondary" onclick={() => (making = true)}>Someone else, make customer</Button>
        {:else}
          <p class="text-muted-foreground">No customer has this name, email or phone.</p>
          <Button onclick={() => make(false)}>Make customer</Button>
        {/if}
      {/snippet}
    </Section>
    <p class="text-muted-foreground text-sm">A new customer starts as a lead. Permission to Contact (PTC) stays unknown until you record it. Save any edits here first.</p>
    {#if choosing}
      <Section from={people}>
        {#snippet children(all)}
          <Picker label="Link another customer" none="You have no customers yet." onpick={(id) => link(id, "Customer linked")}
            items={all.filter((p) => !entryOf(p.id)).map((p) => ({ id: p.id, title: p.name, note: consent(p), detail: [p.email, p.phone].filter(Boolean).join(", ") || "No contact details" }))} />
          <p class="text-muted-foreground text-sm">Customers already on this event's list are left out.</p>
        {/snippet}
      </Section>
    {:else}<Button variant="ghost" onclick={() => (choosing = true)}>Link another customer</Button>{/if}
  {/if}
</section>

<Ask bind:open={making} title="Make a new customer?" detail="{person.name} shares details with a customer you already have. Only continue if this is a different person." action="Make customer" onconfirm={() => make(true)} />
