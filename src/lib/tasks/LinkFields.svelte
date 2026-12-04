<script lang="ts">
  import type { Form } from "$lib/app/form.svelte";
  import { day } from "$lib/app/format";
  import type { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { consent } from "$lib/customers/api";
  import type { Links } from "./api";
  import Picker from "./Picker.svelte";

  // The customer, event and policy that a task or activity is about. All are optional.
  let { form, from }: { form: Form; from: Loaded<Links> } = $props();
</script>

<Section {from}>
  {#snippet children(links)}
    <Picker label="Customer" items={links.customers.map((c) => ({ id: c.id, name: c.name, detail: c.phone ?? c.email ?? "", note: consent(c) }))}
      bind:value={form.values.customer_id as string} error={form.errors.customer_id} onchange={() => (form.values.policy_id = "")} />
    <div class="two">
      <Picker label="Policy" items={links.policies.filter((p) => p.customer_id === form.values.customer_id || p.id === form.values.policy_id).map((p) => ({ ...p, detail: p.carrier }))}
        bind:value={form.values.policy_id as string} error={form.errors.policy_id} />
      <Picker label="Event" items={links.events.map((e) => ({ id: e.id, name: e.name, detail: day(e.date) }))}
        bind:value={form.values.event_id as string} error={form.errors.event_id} />
    </div>
    {#if !form.values.customer_id}<p class="text-muted-foreground text-sm">Choose a customer to see their policies.</p>{/if}
  {/snippet}
</Section>
