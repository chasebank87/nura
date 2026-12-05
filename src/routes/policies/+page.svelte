<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, money } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { policies, stateText, stateTone, type ListedPolicy } from "$lib/policies/api";
  import TotalsCard from "$lib/policies/TotalsCard.svelte";

  const list = new Loaded(() => policies.list());
  const columns: Column<ListedPolicy>[] = [
    { key: "customer", label: "Customer", value: (p) => p.customer_name },
    { key: "plan", label: "Plan", value: (p) => p.plan_name },
    { key: "carrier", label: "Carrier", value: (p) => p.carrier },
    { key: "status", label: "Status", value: (p) => stateText(p) },
    { key: "effective", label: "Effective", value: (p) => p.effective_date },
    { key: "end", label: "Last day", value: (p) => p.end_date },
    { key: "residual", label: "Monthly", value: (p) => p.residual, numeric: true },
  ];
  const by = (label: string, match: (p: ListedPolicy) => boolean) => ({ label, match });
  const filters = [
    by("In force", (p) => p.in_force === 1), by("Pending", (p) => p.state === "pending"), by("Scheduled", (p) => p.state === "scheduled"),
    by("Active", (p) => p.state === "active"), by("Cancelled", (p) => p.state === "cancelled"), by("Ended", (p) => p.state === "ended"), by("Needs a date", (p) => p.in_force === null),
  ];
</script>

<Hero title="Policies" detail={list.data ? `${list.data.length.toLocaleString()} total, ${list.data.filter((p) => p.in_force === 1).length.toLocaleString()} in force` : ""} mood="happy" prop="cape">
  {#snippet actions()}<Button href="/policies/new">New policy</Button>{/snippet}
</Hero>
{#if list.data?.some((p) => p.plan_id === null)}
  {@const unlinked = list.data.filter((p) => p.plan_id === null).length}
  <div class="note flex flex-wrap items-center gap-3"><span class="flex-1">{unlinked.toLocaleString()} {unlinked === 1 ? "policy has" : "policies have"} no plan from your catalog, so {unlinked === 1 ? "its" : "their"} commission and residual can't come from a plan.</span><Button variant="secondary" href="/policies/link">Link to plans</Button></div>
{/if}
<Section from={list}>
  {#snippet children(rows)}
    <DataList name="policies" {rows} {columns} {filters} find={(p) => `${p.customer_name} ${p.plan_name} ${p.plan_type} ${p.carrier} ${p.policy_number ?? ""} ${day(p.effective_date)} ${p.effective_date ?? ""} ${p.end_date ?? ""}`} href={(p) => `/policies/${p.id}`}>
      {#snippet cell(p, key)}
        {#if key === "status"}<Chip tone={stateTone(p)}>{stateText(p)}</Chip>
        {:else if key === "effective"}{day(p.effective_date)}
        {:else if key === "end"}{day(p.end_date)}
        {:else if key === "residual"}<span class:text-muted-foreground={p.residual === null}>{money(p.residual)}</span>
        {:else if key === "plan"}{p.plan_name}{#if p.plan_id === null}<span class="text-muted-foreground block text-sm">Not linked to a plan</span>{/if}
        {:else if key === "carrier"}{p.carrier}{:else}{p.customer_name}{/if}
      {/snippet}
      {#snippet totals(found)}<TotalsCard rows={found} />{/snippet}
      {#snippet empty()}<Empty prop="cape" mood="happy" title="No policies yet" detail="Add the first policy you sold."><Button href="/policies/new">New policy</Button></Empty>{/snippet}
    </DataList>
  {/snippet}
</Section>
