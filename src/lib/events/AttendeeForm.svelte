<script lang="ts">
  import { goto } from "$app/navigation";
  import type { Snippet } from "svelte";
  import { toast } from "svelte-sonner";
  import { asError } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { consent, type Listed } from "$lib/customers/api";
  import { events, numbers, roles, seats, type Attendee, type Event_ } from "./api";
  import Picker from "./Picker.svelte";

  // `people` is the customer list, for a new entry.
  let { event, person, people = [], side }: { event: Event_; person?: Attendee; people?: Listed[]; side?: Snippet } = $props();

  // svelte-ignore state_referenced_locally
  const first = person;
  // svelte-ignore state_referenced_locally
  const back = `/events/${event.record.id}`;
  // svelte-ignore state_referenced_locally
  const form = new Form(first ? `attendee:${first.id}` : `attendee:new:${event.record.id}`, {
    ...Object.fromEntries(["name", "email", "phone", "source", "notes"].map((f) => [f, String(first?.[f] ?? "")])),
    role: first?.role ?? "prospect",
    registered: first ? first.registered === 1 : true,
    registered_on: first ? (first.registered_on ?? "") : todayText(),
    attended: first?.attended === null || first?.attended === undefined ? "" : String(first.attended),
    ...(first ? {} : { customer_id: "" }),
  });
  let full = $state(false);
  const customer = $derived(people.find((p) => p.id === form.values.customer_id));

  function pick(id: string) {
    const entry = event.attendees.find((a) => a.customer_id === id);
    if (entry) return open(entry);
    const found = people.find((p) => p.id === id);
    if (!found) return;
    Object.assign(form.values, { customer_id: id, name: found.name, email: found.email ?? "", phone: found.phone ?? "" });
    if (found.status !== "inactive") form.values.role = found.status;
  }

  function open(entry: Attendee) {
    toast.info(`${entry.name} is already on the list. This is their entry.`);
    void goto(`${back}/people/${entry.id}`);
  }

  async function save(over: boolean) {
    let refused = false;
    let taken = false;
    const receipt = await form.submit(async () => {
      try {
        const patch = form.patch();
        if (!first && !("registered_on" in patch) && form.values.registered) patch.registered_on = form.values.registered_on as string;
        if (!first && !form.values.registered) patch.registered = 0;
        // A new entry says what each contact field holds, so an emptied one stays empty.
        if (!first) Object.assign(patch, { role: form.values.role, name: form.values.name, email: form.values.email, phone: form.values.phone });
        return await events.saveAttendee(event.record.id, first?.id ?? null, numbers(patch, ["attended"]), person?.version ?? null, over);
      } catch (error) {
        refused = asError(error).field === "capacity";
        taken = asError(error).code === "conflict" && !!form.values.customer_id;
        throw error;
      }
    }, "Person saved");
    if (receipt) {
      await goto(back);
    } else if (refused) {
      form.problem = "";
      full = true;
    } else if (taken) {
      const now = await events.get(event.record.id).catch(() => null);
      const entry = now?.attendees.find((a) => a.customer_id === form.values.customer_id);
      if (entry) open(entry);
    }
    return receipt !== null;
  }
</script>

<form class="contents" onsubmit={(e) => { e.preventDefault(); void save(false); }}>
  <Hero title={first ? first.name : "Add person"} detail={event.record.name} trail={[{ label: "Events", href: "/events" }, { label: event.record.name, href: back }, { label: "People", href: `${back}?tab=people` }, { label: first ? first.name : "Add person" }]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save person"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <div class="split">
    <section class="card grid gap-4">
      {#if customer}
        <p class="note flex flex-wrap items-center gap-2"><span class="mr-auto">Linked to customer <b>{customer.name}</b> <Chip tone={consent(customer).tone}>{consent(customer).text}</Chip></span>
          <Button size="sm" variant="secondary" onclick={() => (form.values.customer_id = "")}>Remove link</Button></p>
      {/if}
      <Field {form} name="name" label="Name" required />
      <div class="two"><Field {form} name="email" label="Email" type="email" /><Field {form} name="phone" label="Phone" type="tel" /></div>
      <div class="two"><Field {form} name="role" label="Here as" type="select" options={roles} /><Field {form} name="attended" label="Attendance" type="select" options={[["", "Not recorded"], ["1", "Came"], ["0", "Did not come"]]} /></div>
      <div class="two">
        <label class="flex items-center gap-2 self-center font-semibold"><Checkbox bind:checked={form.values.registered as boolean} />Registered</label>
        <Field {form} name="registered_on" label="Registered on" type="date" />
      </div>
      <Field {form} name="source" label="How they heard" />
      <Field {form} name="notes" label="Notes" type="area" />
    </section>
    <div class="grid gap-3.5">
      {#if !first}
        <section class="card grid gap-2">
          <Picker label="Choose a customer" none="You have no customers yet. Type the person's name instead." onpick={pick}
            items={people.map((p) => ({ id: p.id, title: p.name, note: consent(p), detail: event.attendees.some((a) => a.customer_id === p.id) ? "Already on the list" : [p.email, p.phone].filter(Boolean).join(", ") || "No contact details" }))} />
          <p class="text-muted-foreground text-sm">Or type anyone's name. They don't have to be a customer.</p>
        </section>
      {/if}
      {@render side?.()}
    </div>
  </div>
</form>

<Ask bind:open={full} title="This event is full" detail="{seats(event.record, event.results.counts.registered)} are taken. You can add this person anyway." action="Add anyway" onconfirm={async () => void (await save(true))} />
