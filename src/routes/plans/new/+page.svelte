<script lang="ts">
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { planTypes } from "$lib/plans/api";
  import PlanForm from "$lib/plans/PlanForm.svelte";
  const types = new Loaded(planTypes.list);
</script>

<Section from={types}>{#snippet children(t)}<PlanForm types={t} />{/snippet}</Section>
