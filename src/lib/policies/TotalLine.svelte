<script lang="ts">
  import { day, money, plural } from "$lib/app/format";
  import { stateName, type Total } from "./api";
  let { total, label }: { total: Total; label: string } = $props();
  const period = $derived(!total.from ? "Now" : total.from === total.to ? day(total.from) : `${day(total.from)} to ${day(total.to)}`);
  const included = $derived(total.formula === "pipeline" ? "Pending policies" : total.formula === "run_rate" ? "In force, any status" : `Started policies: ${total.statuses.map(stateName).join(", ")}`);
</script>

<div>
  <dt class="text-muted-foreground text-sm font-semibold">{label}</dt>
  <dd><b class="text-xl">{money(total.cents)}</b>
    <span class="text-muted-foreground block text-sm">{period}. {included}. {plural(total.policy_ids.length, "policy", "policies")} counted.</span>
    {#if total.undated > 0 || total.missing > 0}<span class="block text-sm font-semibold text-[var(--warn)]">{total.formula === "pipeline" ? `${total.undated.toLocaleString()} without an effective date` : `${total.undated.toLocaleString()} left out for a missing date`}, {plural(total.missing, "amount")} missing.</span>
    {:else}<span class="text-muted-foreground block text-sm">No missing dates or amounts.</span>{/if}
    {#if total.estimated > 0}<span class="text-muted-foreground block text-sm">{plural(total.estimated, "policy", "policies")} estimated from <a class="underline" href="/settings/plan-types">stand-in amounts</a>.</span>{/if}
  </dd>
</div>
