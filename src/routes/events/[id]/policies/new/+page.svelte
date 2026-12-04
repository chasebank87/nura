<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { events } from "$lib/events/api";
  import PolicyForm from "$lib/events/PolicyForm.svelte";
  const both = new Loaded(() => Promise.all([events.get(page.params.id!), events.policyChoices(page.params.id!)]));
</script>

<Section from={both}>{#snippet children([event, choices])}<PolicyForm {event} {choices} />{/snippet}</Section>
