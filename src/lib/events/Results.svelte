<script lang="ts">
  import { day, money, plural, todayText } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { costs, type Event_ } from "./api";
  let { event }: { event: Event_ } = $props();
  const r = $derived(event.results);
  const came = $derived(r.outcome?.attended ?? r.counts.attended);
  const maybe = (cents: number | null) => (cents === null ? "Not available" : money(cents));
  const left = (...parts: [number, string][]) => parts.filter(([n]) => n > 0).map(([n, what]) => `${n} ${what}`).join(", ");
  const commissionLeft = $derived(left([r.money.commission_undated, "undated"], [r.money.commission_missing, "without an amount"], [r.money.commission_estimated, "estimated from stand-ins"]));
  const residualLeft = $derived(left([r.money.residual_undated, "undated"], [r.money.residual_missing, "without an amount"], [r.money.residual_estimated, "estimated from stand-ins"]));
</script>

<div class="two items-start">
  <section class="card">
    <div class="flex items-center gap-2"><h2 class="mr-auto">Costs</h2><Button size="sm" variant="secondary" href="/events/{event.record.id}/edit">Edit costs</Button></div>
    <dl class="facts">
      {#each costs as [key, label] (key)}<dt>{label}</dt><dd>{money(event.record[key])}</dd>{/each}
      <dt>Total</dt><dd>{money(r.total_cost)}</dd>
    </dl>
  </section>
  <section class="card">
    <h2>What came of it</h2>
    <dl class="facts">
      <dt>People who came</dt><dd>{came}</dd>
      <dt>Policies linked</dt><dd>{event.policies.length}</dd>
      <dt>Expected commission, started</dt><dd>{money(r.money.commission)}</dd>
      <dt>Expected monthly residual now</dt><dd>{money(r.money.residual)}</dd>
      <dt>Cost for each person</dt><dd>{maybe(r.cost_per_person)}</dd>
      <dt>Cost for each policy</dt><dd>{maybe(r.cost_per_policy)}</dd>
      <dt>Commission for each $1 spent</dt><dd>{maybe(r.commission_per_dollar)}</dd>
    </dl>
    <p class="text-muted-foreground mt-3 text-sm">
      These are expected amounts, as of {day(todayText())}. {plural(r.money.primary, "policy has", "policies have")} this as the main event. Commission counts {r.money.started} that started by today.
      Residual counts {r.money.in_force} in force today.
      {#if commissionLeft}Commission leaves out {commissionLeft}.{/if}
      {#if residualLeft}Residual leaves out {residualLeft}.{/if}
    </p>
  </section>
</div>
