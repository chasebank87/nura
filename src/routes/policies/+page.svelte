<script lang="ts">
  import { goto } from "$app/navigation";
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { age, day, money, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { keep, recall } from "$lib/app/kept";
  import MoreFilters from "$lib/app/MoreFilters.svelte";
  import { refine, tidy, type Chosen, type Field } from "$lib/app/refine";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { counties, countyText, stateText as stateName } from "$lib/customers/api";
  import { policies, stateText, stateTone, type ListedPolicy } from "$lib/policies/api";
  import LinkPlanAsk from "$lib/policies/LinkPlanAsk.svelte";
  import TotalsCard from "$lib/policies/TotalsCard.svelte";

  const list = new Loaded(() => policies.list());
  const places = new Loaded(counties);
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
  const today = todayText();
  const more = $derived<Field<ListedPolicy>[]>([
    { key: "state", label: "State", kind: "select", value: (p) => p.customer_county_fips?.slice(0, 2), name: (v) => stateName(places.data, v), none: "No county" },
    { key: "county", label: "County", kind: "select", value: (p) => p.customer_county_fips, name: (v) => countyText(places.data, v), none: "No county" },
    { key: "zip", label: "ZIP", kind: "text-prefix", value: (p) => p.customer_zip },
    { key: "age", label: "Customer age", kind: "number-range", value: (p) => age(p.customer_birth_date, today) },
    { key: "carrier", label: "Carrier", kind: "select", value: (p) => p.carrier },
    { key: "plan", label: "Plan", kind: "select", value: (p) => p.plan_name },
    { key: "type", label: "Plan type", kind: "select", value: (p) => p.plan_type },
    { key: "year", label: "Plan year", kind: "select", value: (p) => p.plan_year, none: "No year" },
    { key: "linked", label: "Linked to a plan", kind: "yes-no", value: (p) => p.plan_id !== null },
    { key: "effective", label: "Effective", kind: "date-range", value: (p) => p.effective_date },
    { key: "sold", label: "Sold", kind: "date-range", value: (p) => p.sale_date },
  ]);
  let limits = $state<Chosen>(recall<Chosen>("policies:more") ?? {});
  const extra = $derived(tidy(more, limits));
  $effect(() => keep("policies:more", extra));
  let selected = $state<string[]>([]);
  // The dialog keeps the exact policies it was opened for.
  let acting = $state.raw<ListedPolicy[]>([]);
  let linking = $state(false);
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
    {#if rows.length}<MoreFilters fields={more} {rows} bind:chosen={limits} />{/if}
    <DataList name="policies" rows={refine(rows, more, limits)} {extra} onextra={(e) => (limits = e)} {columns} {filters} find={(p) => `${p.customer_name} ${p.plan_name} ${p.plan_type} ${p.carrier} ${p.policy_number ?? ""} ${day(p.effective_date)} ${p.effective_date ?? ""} ${p.end_date ?? ""}`} href={(p) => `/policies/${p.id}`} bind:selected>
      {#snippet cell(p, key)}
        {#if key === "status"}<Chip tone={stateTone(p)}>{stateText(p)}</Chip>
        {:else if key === "effective"}{day(p.effective_date)}
        {:else if key === "end"}{day(p.end_date)}
        {:else if key === "residual"}<span class:text-muted-foreground={p.residual === null}>{money(p.residual)}</span>
        {:else if key === "plan"}{p.plan_name}{#if p.plan_id === null}<span class="text-muted-foreground block text-sm">Not linked to a plan</span>{/if}
        {:else if key === "carrier"}{p.carrier}{:else}{p.customer_name}{/if}
      {/snippet}
      {#snippet phoneCard(p)}
        <a href="/policies/{p.id}" class="card lift grid content-start gap-2">
          <span class="flex items-start gap-2"><b class="min-w-0 flex-1 break-words">{p.customer_name}</b><Chip tone={stateTone(p)}>{stateText(p)}</Chip></span>
          <span class="text-muted-foreground text-sm">{p.plan_name}, {p.carrier}</span>
          <span class="text-sm">{p.effective_date ? `Effective ${day(p.effective_date)}` : "No effective date"}{p.end_date ? `, last day ${day(p.end_date)}` : ""}</span>
          {#if p.residual !== null}<span class="text-sm font-semibold">{money(p.residual)} a month</span>{/if}
        </a>
      {/snippet}
      {#snippet selection(chosen)}
        {@const people = [...new Set(chosen.map((p) => p.customer_id))]}
        <Button size="sm" onclick={() => { acting = chosen; linking = true; }}>Link to a plan</Button><Button size="sm" variant="secondary" onclick={() => goto("/tasks/group", { state: { customers: people } })}>Add tasks for {plural(people.length, "customer")}</Button>
      {/snippet}
      {#snippet totals(found)}<TotalsCard rows={found} />{/snippet}
      {#snippet empty()}
        {#if rows.length}<Empty mood="happy" title="Nothing matches" detail="Try other filters."><Button variant="secondary" onclick={() => (limits = {})}>Clear filters</Button></Empty>
        {:else}<Empty prop="cape" mood="happy" title="No policies yet" detail="Add the first policy you sold."><Button href="/policies/new">New policy</Button></Empty>{/if}
      {/snippet}
    </DataList>
  {/snippet}
</Section>
<LinkPlanAsk bind:open={linking} policies={acting} ondone={() => (selected = [])} />
