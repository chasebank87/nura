<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { events } from "$lib/events/api";
  import EventForm from "$lib/events/EventForm.svelte";
  const event = new Loaded(() => events.get(page.params.id!));
</script>

<Section from={event}>{#snippet children(e)}<EventForm event={e} />{/snippet}</Section>
