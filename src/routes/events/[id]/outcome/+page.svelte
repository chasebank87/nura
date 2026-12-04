<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { events } from "$lib/events/api";
  import OutcomeForm from "$lib/events/OutcomeForm.svelte";
  const event = new Loaded(() => events.get(page.params.id!));
</script>

<Section from={event}>{#snippet children(e)}<OutcomeForm event={e} />{/snippet}</Section>
