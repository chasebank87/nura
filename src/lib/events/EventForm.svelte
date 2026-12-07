<script lang="ts">
  import { goto } from "$app/navigation";
  import Empty from "$lib/app/Empty.svelte";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { money, moneyInput, parseMoney } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { costs, events, hours, kinds, numbers, statuses, weekday, type DayEvent, type Event_ } from "./api";

  let { event }: { event?: Event_ } = $props();

  // svelte-ignore state_referenced_locally
  const record = event?.record;
  const amounts = costs.map(([key]) => key);
  const form = new Form(record ? `event:${record.id}` : "event:new", {
    ...Object.fromEntries(["name", "date", "start_time", "end_time", "location", "description", "notes", "capacity"].map((f) => [f, String(record?.[f] ?? "")])),
    ...Object.fromEntries(amounts.map((f) => [f, record?.[f] ? moneyInput(record[f]) : ""])),
    kind: record?.kind ?? "seminar",
    status: record?.status ?? "planned",
    registration: record?.registration === 1,
  });
  const back = record ? `/events/${record.id}` : "/events";
  const total = $derived(amounts.reduce((sum, f) => sum + (parseMoney(String(form.values[f])) ?? 0), 0));

  // What else is on that day.
  let others = $state.raw<DayEvent[] | null>(null);
  let dayProblem = $state(false);
  const date = $derived(String(form.values.date));
  const clashes = $derived(form.values.status === "cancelled" ? [] : (others ?? []).filter((o) => o.overlaps));
  $effect(() => {
    const [on, start, end] = [date, String(form.values.start_time) || null, String(form.values.end_time) || null];
    others = null;
    dayProblem = false;
    if (!/^\d{4}-\d{2}-\d{2}$/.test(on)) return;
    let current = true;
    const timer = setTimeout(async () => {
      try {
        const found = await events.day(on, start, end, record?.id ?? null);
        if (current) others = found;
      } catch {
        if (current) dayProblem = true;
      }
    }, 150);
    return () => { current = false; clearTimeout(timer); };
  });

  async function save(submit: SubmitEvent) {
    submit.preventDefault();
    // svelte-ignore state_referenced_locally
    const receipt = await form.submit(() => events.save(record?.id ?? null, numbers(form.patch(), ["capacity"], amounts), record?.version ?? null), "Event saved");
    if (!receipt) return;
    await goto(`/events/${receipt.id}`);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title={record ? `Edit ${record.name}` : "Plan an event"} detail={record ? "" : "Only a name and date are required."} trail={[{ label: "Events", href: "/events" }, ...(record ? [{ label: record.name, href: `/events/${record.id}` }, { label: "Edit" }] : [{ label: "Plan an event" }])]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save event"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <div class="split">
    <section class="card grid gap-4">
      <Field {form} name="name" label="Name" required />
      <div class="grid gap-4 sm:grid-cols-3">
        <Field {form} name="date" label="Date" type="date" required /><Field {form} name="start_time" label="Starts" type="time" /><Field {form} name="end_time" label="Ends" type="time" />
      </div>
      <Field {form} name="location" label="Where" />
      <div class="two"><Field {form} name="kind" label="Type" type="select" options={kinds} /><Field {form} name="status" label="Status" type="select" options={statuses} /></div>
      <div class="two">
        <Field {form} name="capacity" label="Seats" hint="A whole number. Leave empty for no limit." />
        <label class="flex items-center gap-2 self-center font-semibold"><Checkbox bind:checked={form.values.registration as boolean} />People must register</label>
      </div>
      <Field {form} name="description" label="Description" type="area" />
      <Field {form} name="notes" label="Your notes" type="area" />
    </section>
    <div class="grid gap-3.5">
      <section class="card" aria-live="polite">
        {#if dayProblem}<p>Other events on that day couldn't be checked. You can still save.</p>
        {:else if others === null}<h2>That day</h2><p class="text-muted-foreground mt-1">{date ? "Checking" : "Pick a date to see what else is on."}</p>
        {:else if others.length === 0}<Empty mood="happy" title="Nothing else that day" detail="{weekday(date)} is open." />
        {:else}
          <h2>Also that day</h2>
          {#if clashes.length}<p class="mt-1 font-semibold" style:color="var(--warn)">Overlaps {clashes.map((o) => o.name).join(" and ")}. You can still save.</p>{/if}
          <ul class="mt-2 grid gap-1">
            {#each others as o (o.id)}<li><b>{o.name}</b>, {hours(o) || "no time set"}{o.status === "cancelled" ? ", cancelled" : ""}</li>{/each}
          </ul>
        {/if}
      </section>
      <section class="card grid gap-4">
        <h2>Costs</h2>
        {#each costs as [key, label] (key)}<Field {form} name={key} {label} hint="" />{/each}
        <p class="font-bold">Total {Number.isNaN(total) ? "not available until every amount is a number" : money(total)}</p>
      </section>
    </div>
  </div>
</form>
