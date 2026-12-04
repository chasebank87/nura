<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import CustomerForm from "$lib/customers/CustomerForm.svelte";
  import ProtectedFields from "$lib/customers/ProtectedFields.svelte";
  const id = page.params.id!;
  const loaded = new Loaded(async () => ({ customer: await customers.get(id), planTypes: await customers.planTypes() }));
</script>

<Section from={loaded}>
  {#snippet children(x)}
    <CustomerForm customer={x.customer} planTypes={x.planTypes} />
    <ProtectedFields customer={id} saved={x.customer.protected} />
  {/snippet}
</Section>
