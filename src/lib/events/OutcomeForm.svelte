<script lang="ts">
  import { goto } from "$app/navigation";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { events, named, numbers, ratings, type Event_ } from "./api";

  let { event }: { event: Event_ } = $props();

  const countFields = [["attended", "Came"], ["prospects", "Prospects"], ["leads", "Leads"], ["clients", "Clients"]] as const;
  const words = ["override_reason", "notes", "follow_up_notes"] as const;
  // svelte-ignore state_referenced_locally
  const id = event.record.id;
  // svelte-ignore state_referenced_locally
  const first = event.results.outcome;
  // svelte-ignore state_referenced_locally
  const task = event.results.follow_up;
  const back = `/events/${id}?tab=outcome`;
  const form = new Form(`outcome:${id}`, {
    ...Object.fromEntries([...countFields.map(([k]) => k), ...words, "rating"].map((k) => [k, String(first?.[k] ?? "")])),
    follow_up: first?.follow_up === 1,
    due_date: task?.due_date ?? "",
  });
  const overriding = $derived(countFields.some(([k]) => form.values[k] !== ""));

  async function save(submit: SubmitEvent) {
    submit.preventDefault();
    const receipt = await form.submit(() => {
      const { due_date: _, ...patch } = form.patch();
      const due = form.values.follow_up ? String(form.values.due_date) : null;
      return events.saveOutcome(id, first?.id ?? null, numbers(patch, [...countFields.map(([k]) => k), "rating"]), event.results.outcome?.version ?? null, due);
    }, "Outcome saved");
    if (!receipt) return;
    await goto(back);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title={event.record.name} detail="Record the outcome" trail={[{ label: "Events", href: "/events" }, { label: event.record.name, href: `/events/${event.record.id}` }, { label: "Outcome" }]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save outcome"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <div class="split">
    <section class="card grid gap-4">
      <div><h2>Counts</h2><p class="text-muted-foreground text-sm">Your attendee list fills these in. Type a number only to replace one.</p></div>
      <div class="grid grid-cols-2 gap-4 lg:grid-cols-4">
        {#each countFields as [key, label] (key)}<Field {form} name={key} {label} hint="Your list says {event.results.counts[key]}." />{/each}
      </div>
      {#if overriding || form.errors.override_reason}<Field {form} name="override_reason" label="Why the counts differ" required />{/if}
      <Field {form} name="rating" label="Rating" type="select" options={ratings} />
      <Field {form} name="notes" label="Notes" type="area" />
    </section>
    <section class="card grid gap-4">
      <h2>Follow-up</h2>
      <label class="flex items-center gap-2 font-semibold"><Checkbox bind:checked={form.values.follow_up as boolean} />This event needs a follow-up</label>
      {#if form.values.follow_up}
        <Field {form} name="due_date" label="Follow up by" type="date" required hint={task ? (task.state === "open" ? "Changes the task you already have." : "The task is closed. A new date opens it again.") : "Makes one task."} />
        <Field {form} name="follow_up_notes" label="What to do" type="area" />
      {:else if task?.state === "open"}<p class="text-muted-foreground">Saving cancels the open follow-up task.</p>{/if}
    </section>
  </div>
</form>
