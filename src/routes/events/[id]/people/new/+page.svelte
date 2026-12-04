<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { customers } from "$lib/customers/api";
  import { events } from "$lib/events/api";
  import AttendeeForm from "$lib/events/AttendeeForm.svelte";
  const both = new Loaded(() => Promise.all([events.get(page.params.id!), customers.list()]));
</script>

<Section from={both}>{#snippet children([event, people])}<AttendeeForm {event} {people} />{/snippet}</Section>
