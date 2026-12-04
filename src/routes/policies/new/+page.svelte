<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import { events } from "$lib/events/api";
  import PolicyForm from "$lib/policies/PolicyForm.svelte";
  const from = page.url.searchParams.get("event");
  const loaded = new Loaded(() => Promise.all([customers.list(), from ? events.get(from) : undefined]));
</script>

<Section from={loaded}>{#snippet children([people, event])}<PolicyForm {people} event={event?.record} />{/snippet}</Section>
