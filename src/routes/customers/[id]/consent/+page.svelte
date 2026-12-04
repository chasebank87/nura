<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import ConsentForm from "$lib/customers/ConsentForm.svelte";
  const customer = new Loaded(() => customers.get(page.params.id!));
</script>

<Section from={customer}>{#snippet children(c)}<ConsentForm record={c.record} />{/snippet}</Section>
