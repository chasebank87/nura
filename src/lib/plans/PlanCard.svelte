<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { day, money, todayText } from "$lib/app/format";
  import { isRetired, reviewMarks, yearName, type Plan } from "./api";
  let { plan }: { plan: Plan } = $props();
  const retired = $derived(isRetired(plan, todayText()));
</script>

<a href="/plans/{plan.id}" class="card lift grid content-start gap-2">
  <b class="break-words">{plan.name}</b>
  <span class="text-muted-foreground text-sm">{plan.carrier}, {plan.type_name}</span>
  <span class="flex flex-wrap gap-1.5">
    <Chip tone="accent">{yearName(plan.plan_year)}</Chip>
    <Chip tone={plan.premium === null ? "warn" : "plain"}>{plan.premium === null ? "Premium unknown" : `${money(plan.premium)} premium`}</Chip>
    {#if retired}<Chip tone="bad">Retired</Chip>{:else if plan.retired_on}<Chip tone="warn">Retires {day(plan.retired_on)}</Chip>{/if}
    {#if reviewMarks(plan.review).length > 0}<Chip tone="warn">Needs review</Chip>{/if}
  </span>
</a>
