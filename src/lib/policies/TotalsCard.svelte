<script lang="ts">
  import { asError, explain } from "$lib/app/call";
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { policies, type ListedPolicy, type Totals } from "./api";
  import TotalLine from "./TotalLine.svelte";
  // The money engine totals every row that matches the filters, not only the visible ones.
  let { rows }: { rows: ListedPolicy[] } = $props();
  let totals = $state.raw<Totals>();
  let problem = $state("");
  let turn = 0;

  async function load() {
    const mine = ++turn;
    try {
      const next = await policies.totals(rows.map((r) => r.id));
      if (mine === turn) [totals, problem] = [next, ""];
    } catch (error) {
      if (mine === turn) [totals, problem] = [undefined, explain(asError(error))];
    }
  }
  $effect(() => {
    void rows;
    const timer = setTimeout(load, 80);
    return () => clearTimeout(timer);
  });
</script>

<section class="card" aria-label="Expected totals">
  <h2>Expected totals for {plural(rows.length, "listed policy", "listed policies")}</h2>
  {#if problem}<p class="mt-2" role="alert">{problem} <Button variant="secondary" onclick={load}>Try again</Button></p>
  {:else if totals}
    <p class="text-muted-foreground text-sm">{totals.in_force.toLocaleString()} in force today. These amounts are expected, not paid.</p>
    <dl class="mt-3 grid gap-4 sm:grid-cols-2">
      <TotalLine total={totals.commission} label="Expected commission, year to date" />
      <TotalLine total={totals.residual} label="Expected residual, year to date" />
      <TotalLine total={totals.run_rate} label="Expected monthly residual, run rate" />
      <TotalLine total={totals.pipeline} label="Expected commission, pending" />
    </dl>
  {/if}
</section>
