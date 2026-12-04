<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import { policies } from "$lib/policies/api";
  import PolicyForm from "$lib/policies/PolicyForm.svelte";
  const loaded = new Loaded(async () => {
    const [policy, people] = await Promise.all([policies.get(page.params.id!), customers.list()]);
    return { policy, people };
  });
</script>

<Section from={loaded}>{#snippet children({ policy, people })}<PolicyForm {policy} {people} />{/snippet}</Section>
