<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { toast } from "svelte-sonner";
  import { act, asError, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { addDays, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { pick, type Mods } from "$lib/app/picks";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { consent } from "$lib/customers/api";
  import { channels, filled, priorities, purposes, tasks, type Choice, type Group } from "$lib/tasks/api";

  // A plan, policy or event can open this page with its own source, people and due date.
  const given = (name: string) => page.url.searchParams.get(name);
  const form = new Form(`tasks:group:${given("source_ref") ?? ""}`, {
    title: given("title") ?? "", notes: "", due_date: addDays(todayText(), Number(given("days")) || 0), priority: "medium",
    purpose: given("purpose") ?? "service", channel: "call", is_follow_up: false,
  });
  const links = new Loaded(tasks.links);

  // A selection can be long, so it comes with the navigation and not in the address.
  let chosen = $state<string[]>(page.state.customers ?? given("customers")?.split(",").filter(Boolean) ?? []);
  let text = $state("");
  let choices = $state.raw<Choice[]>([]);
  let problem = $state("");
  let turn = 0;

  const picked = $derived(new Set(chosen));
  const matches = $derived.by(() => {
    const needle = text.trim().toLowerCase();
    return (links.data?.customers ?? []).filter((c) => `${c.name} ${c.email ?? ""} ${c.phone ?? ""}`.toLowerCase().includes(needle));
  });
  const group = $derived.by((): Group => {
    const { channel, ...task } = form.values;
    const outreach = form.values.purpose === "outreach";
    return { customers: chosen, task: filled(task), channel: outreach ? String(channel) : null, source_kind: given("source_kind"), source_ref: given("source_ref") };
  });
  const included = $derived(choices.filter((c) => c.included));
  // Only an up-to-date preview may be confirmed.
  let shown = $state("");
  const current = $derived(shown === JSON.stringify(group));

  $effect(() => {
    const wanted = group;
    const mine = ++turn;
    if (wanted.customers.length === 0) { choices = []; problem = ""; return; }
    const timer = setTimeout(async () => {
      try {
        const found = await tasks.preview(wanted);
        if (mine === turn) { choices = found; problem = ""; shown = JSON.stringify(wanted); }
      } catch (raw) {
        if (mine === turn) { choices = []; problem = explain(asError(raw)); }
      }
    }, 150);
    return () => clearTimeout(timer);
  });

  const reasons: Record<string, string> = {
    do_not_contact: "Do not contact", denied: "Contact denied", unverified: "PTC unverified", unknown: "PTC unknown",
    channel: "Not allowed on this channel", duplicate: "Already has this task open",
  };

  const toggle = (id: string) => (chosen = picked.has(id) ? chosen.filter((c) => c !== id) : [...chosen, id]);
  // Shift-click ticks every customer from the last one clicked, as on the lists.
  let anchor: string | null = null;
  const click = (id: string, mods: Mods) => ({ selected: chosen, anchor } = pick(chosen, id, matches.slice(0, 100).map((c) => c.id), anchor, mods));

  async function save(event: SubmitEvent) {
    event.preventDefault();
    let created = 0;
    const receipt = await form.submit(async () => {
      const added = await tasks.addGroup(group);
      created = added.created;
      return added;
    }, "");
    if (!receipt) return;
    if (created === 0) toast.info("No tasks added. Everyone you chose was left out.");
    else await act(async () => receipt, `${plural(created, "task")} added`);
    await goto("/tasks");
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title="Tasks for a group" detail="Each person gets their own task." trail={[{ label: "Tasks", href: "/tasks" }, { label: "Tasks for a group" }]}>
    {#snippet actions()}
      <Button variant="secondary" href="/tasks">Cancel</Button>
      <Button type="submit" disabled={form.busy || !current || included.length === 0}>{form.busy ? "Adding" : `Add ${plural(included.length, "task")}`}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <div class="two items-start">
    <section class="card grid gap-4">
      <Field {form} name="title" label="Task" required hint="Someone who already has this task open is left out." />
      <div class="two"><Field {form} name="due_date" label="Due" type="date" required /><Field {form} name="priority" label="Priority" type="select" options={priorities} /></div>
      <div class="two">
        <Field {form} name="purpose" label="Purpose" type="select" options={purposes} />
        {#if form.values.purpose === "outreach"}<Field {form} name="channel" label="Channel" type="select" options={channels} hint="Only people who allow it are included." />{/if}
      </div>
      <label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.values.is_follow_up as boolean} />Show this as the customer's next follow-up</label>
      <Field {form} name="notes" label="Notes" type="area" />
    </section>
    <div class="grid gap-3.5">
      <section class="card">
        <h2>Who</h2>
        <Section from={links}>
          {#snippet children()}
            <Input class="mt-3" type="search" aria-label="Find customers" placeholder="Find customers" bind:value={text} onkeydown={(e) => e.key === "Enter" && e.preventDefault()} />
            <div class="mt-2 flex flex-wrap gap-1.5">
              <button type="button" class="pill" disabled={matches.length === 0} onclick={() => (chosen = [...new Set([...chosen, ...matches.map((c) => c.id)])])}>Select all {matches.length.toLocaleString()} shown by this search</button>
              <button type="button" class="pill" disabled={chosen.length === 0} onclick={() => (chosen = [])}>Clear {chosen.length.toLocaleString()} selected</button>
            </div>
            <ul class="mt-3 grid max-h-64 gap-1 overflow-auto">
              {#each matches.slice(0, 100) as c (c.id)}
                {@const may = consent(c)}
                <li><label class="flex flex-wrap items-center gap-2 rounded-full px-2 py-1"><input type="checkbox" checked={picked.has(c.id)} onclick={(e) => click(c.id, e)} /><b class="min-w-0 flex-1">{c.name}</b><Chip tone={may.tone}>{may.text}</Chip></label></li>
              {:else}<li class="text-muted-foreground">{links.data?.customers.length ? "Nobody matches." : "There are no customers yet."}</li>{/each}
              {#if matches.length > 100}<li class="text-muted-foreground text-sm">{(matches.length - 100).toLocaleString()} more. Search to find them.</li>{/if}
            </ul>
          {/snippet}
        </Section>
      </section>
      <section class="card" aria-live="polite">
        <h2>Who is included</h2>
        {#if problem}<p class="text-destructive mt-2" role="alert">{problem}</p>
        {:else if choices.length === 0}<p class="text-muted-foreground mt-2">Choose at least one person.</p>
        {:else}
          <p class="mt-2">{plural(included.length, "person", "people")} included, {choices.length - included.length} left out.</p>
          <ul class="mt-3 grid max-h-64 gap-1.5 overflow-auto">
            {#each choices.toSorted((a, b) => Number(b.reason !== null) - Number(a.reason !== null)).slice(0, 200) as c (c.id)}
              <li class="flex flex-wrap items-center gap-2"><b class="min-w-0 flex-1">{c.name}</b>
                {#if c.reason}<Chip tone={c.included ? "warn" : "bad"}>{reasons[c.reason] ?? "Check this person"}</Chip>{/if}
                <Chip tone={c.included ? "good" : "plain"}>{c.included ? "Included" : "Left out"}</Chip>
                <button type="button" class="pill" aria-label="Remove {c.name}" onclick={() => toggle(c.id)}>Remove</button></li>
            {/each}
            {#if choices.length > 200}<li class="text-muted-foreground text-sm">{(choices.length - 200).toLocaleString()} more are counted above.</li>{/if}
          </ul>
        {/if}
      </section>
    </div>
  </div>
</form>
