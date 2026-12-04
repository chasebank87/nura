<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { plans, planTypes } from "$lib/plans/api";
  import PlanForm from "$lib/plans/PlanForm.svelte";
  const loaded = new Loaded(async () => {
    const [plan, types] = await Promise.all([plans.get(page.params.id!), planTypes.list()]);
    return { plan: plan.record, types };
  });
</script>

<Section from={loaded}>{#snippet children({ plan, types })}<PlanForm {plan} {types} />{/snippet}</Section>
