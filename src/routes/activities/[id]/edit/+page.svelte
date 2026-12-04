<script lang="ts">
  import { page } from "$app/state";
  import { activities } from "$lib/activities/api";
  import ActivityForm from "$lib/activities/ActivityForm.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  const activity = new Loaded(() => activities.get(page.params.id!));
</script>

<Section from={activity}>{#snippet children(a)}<ActivityForm activity={a} />{/snippet}</Section>
