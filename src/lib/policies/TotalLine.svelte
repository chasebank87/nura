<script lang="ts">
  import { day, money, plural } from "$lib/app/format";
  import { stateName, type Total } from "./api";
  let { total, label }: { total: Total; label: string } = $props();
  const period = $derived(!total.from ? "Now" : total.from === total.to ? day(total.from) : `${day(total.from)} to ${day(total.to)}`);
  // Only what was actually left out is said.
  const gaps = $derived([
    total.undated > 0 ? (total.formula === "pipeline" ? `${total.undated.toLocaleString()} without an effective date` : `${total.undated.toLocaleString()} left out for a missing date`) : "",
    total.missing > 0 ? `${plural(total.missing, "amount")} missing` : "",
  ].filter(Boolean));
  const included = $derived(total.formula === "pipeline" ? "Pending policies" : total.formula === "run_rate" ? "In force, any status" : `Started policies: ${total.statuses.map(stateName).join(", ")}`);
</script>

<div>
  <dt class="text-muted-foreground text-sm font-semibold">{label}</dt>
  <dd><b class="text-xl">{money(total.cents)}</b>
    <span class="text-muted-foreground block text-sm">{period}. {included}. {plural(total.policy_ids.length, "policy", "policies")} counted.</span>
    {#if gaps.length}<span class="block text-sm font-semibold text-[var(--warn)]">{gaps.join(", ").replace(/^./, (c) => c.toUpperCase())}.</span>
    {:else}<span class="text-muted-foreground block text-sm">No missing dates or amounts.</span>{/if}
    {#if total.estimated > 0}<span class="text-muted-foreground block text-sm">{plural(total.estimated, "policy", "policies")} estimated from <a class="underline" href="/settings/plan-types">stand-in amounts</a>.</span>{/if}
  </dd>
</div>
