<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { customers } from "$lib/customers/api";
  import ProofForm from "$lib/customers/ProofForm.svelte";
  import { Button } from "$lib/components/ui/button";
  const id = page.params.id!;
  const wanted = page.url.searchParams.get("id");
  const loaded = new Loaded(async () => ({ customer: await customers.get(id), types: await customers.planTypes(), related: await customers.related(id) }));
</script>

<Section from={loaded}>
  {#snippet children(x)}
    {@const proof = x.customer.proofs.find((p) => p.id === wanted)}
    {#if wanted && !proof}<section class="card"><Empty mood="worry" heading="h1" title="This proof no longer exists"><Button href="/customers/{id}">Back to {x.customer.record.name}</Button></Empty></section>
    {:else}<ProofForm customer={x.customer.record} {proof} types={x.types} documents={x.related.documents} />{/if}
  {/snippet}
</Section>
