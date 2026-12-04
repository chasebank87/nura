<script lang="ts">
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import CustomerForm from "$lib/customers/CustomerForm.svelte";
  const types = new Loaded(customers.planTypes);
</script>

<Section from={types}>{#snippet children(planTypes)}<CustomerForm {planTypes} />{/snippet}</Section>
