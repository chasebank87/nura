<script lang="ts">
  import { goto } from "$app/navigation";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { day } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { consent } from "$lib/customers/api";
  import { events, linkKinds, type Event_, type PolicyChoice, type PolicyLink } from "./api";
  import Picker from "./Picker.svelte";

  let { event, link, choices = [] }: { event: Event_; link?: PolicyLink; choices?: PolicyChoice[] } = $props();

  // svelte-ignore state_referenced_locally
  const first = link;
  // svelte-ignore state_referenced_locally
  const id = event.record.id;
  const back = `/events/${id}?tab=policies`;
  const form = new Form(first ? `event-policy:${first.id}` : `event-policy:new:${id}`, {
    kind: first?.kind ?? "direct",
    is_primary: first ? first.is_primary === 1 : true,
    source: first?.source ?? "",
    notes: first?.notes ?? "",
    ...(first ? {} : { policy_id: "" }),
  });
  const chosen = $derived(choices.find((c) => c.id === form.values.policy_id));
  const holder = $derived(first ? (first.primary_event_id === id ? null : first.primary_event) : (chosen?.primary_event ?? null));
  const taking = $derived(form.values.is_primary === true && holder !== null);

  function pick(policy: string) {
    form.values.policy_id = policy;
    form.values.is_primary = !choices.find((c) => c.id === policy)?.primary_event;
  }

  async function save(submit: SubmitEvent) {
    submit.preventDefault();
    const receipt = await form.submit(() => {
      const patch = form.patch();
      if (!first) patch.is_primary = Number(form.values.is_primary);
      return events.savePolicy(id, first?.id ?? null, patch, link?.version ?? null, taking);
    }, "Policy link saved");
    if (!receipt) return;
    await goto(back);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title={first ? "Edit policy link" : "Link a policy"} detail={event.record.name} trail={[{ label: "Events", href: "/events" }, { label: event.record.name, href: `/events/${id}` }, { label: "Policies", href: back }, { label: first ? "Edit policy link" : "Link a policy" }]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save link"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <section class="card grid gap-4">
    {#if first}<p class="font-bold">{first.customer_name}, {first.plan_name}</p>
    {:else if chosen}
      <p class="note flex flex-wrap items-center gap-2"><span class="mr-auto"><b>{chosen.customer_name}</b>, {chosen.plan_name}</span>
        <Button size="sm" variant="secondary" onclick={() => (form.values.policy_id = "")}>Choose another</Button></p>
    {:else}
      <Picker label="Policy" none="There are no policies left to link." onpick={pick}
        items={choices.map((c) => ({ id: c.id, note: consent(c), title: `${c.customer_name}, ${c.plan_name}`, detail: `${c.carrier}, ${c.status}, ${c.sale_date ? `sold ${day(c.sale_date)}` : "sale date not set"}${c.here ? ", on this event's list" : ""}` }))} />
      {#if form.errors.policy_id}<p class="text-destructive text-sm" role="alert">Choose a policy.</p>{/if}
    {/if}
    <div class="two"><Field {form} name="kind" label="How it came about" type="select" options={linkKinds} /><Field {form} name="source" label="Source" /></div>
    <div>
      <label class="flex items-center gap-2 font-semibold"><Checkbox bind:checked={form.values.is_primary as boolean} />This is the policy's main event</label>
      <p class="text-muted-foreground mt-1 text-sm">
        {#if taking}{holder} is the main event now. Saving moves the expected money here.
        {:else if holder}{holder} is the main event, so the expected money counts there.
        {:else}Expected money counts only under the main event.{/if}
      </p>
    </div>
    <Field {form} name="notes" label="Notes" type="area" />
  </section>
</form>
