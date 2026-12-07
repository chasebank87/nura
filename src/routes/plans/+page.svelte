<script lang="ts">
  import { goto } from "$app/navigation";
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { money, plural, todayText } from "$lib/app/format";
  import { keep, recall } from "$lib/app/kept";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { cmsId, isRetired, plans, planTypes, yearName, type Plan } from "$lib/plans/api";
  import PlanCard from "$lib/plans/PlanCard.svelte";

  const list = new Loaded(async () => {
    const [all, types] = await Promise.all([plans.list(), planTypes.list()]);
    return { all, types };
  });
  const today = todayText();
  let year = $state(recall<string>("plans:year") ?? "all");
  $effect(() => keep("plans:year", year));
  const columns: Column<Plan>[] = [
    { key: "name", label: "Plan", value: (p) => p.name },
    { key: "carrier", label: "Carrier", value: (p) => p.carrier },
    { key: "type", label: "Type", value: (p) => p.type_name },
    { key: "year", label: "Year", value: (p) => p.plan_year },
    { key: "cms", label: "CMS ID", value: (p) => cmsId(p) },
    { key: "premium", label: "Premium", value: (p) => p.premium, numeric: true },
    { key: "state", label: "State", value: (p) => (isRetired(p, today) ? "Retired" : "Offered") },
  ];
  const years = (all: Plan[]) => [...new Set(all.map((p) => p.plan_year))].sort((a, b) => (b ?? 0) - (a ?? 0));
  const filters = (all: Plan[], types: { id: string; name: string }[]) => [
    ...types.filter((t) => all.some((p) => p.plan_type_id === t.id)).map((t) => ({ key: t.id, label: ["all", "retired"].includes(t.name.toLowerCase()) ? `${t.name} (type)` : t.name, match: (p: Plan) => p.plan_type_id === t.id && !isRetired(p, today) })),
    { label: "Retired", match: (p: Plan) => isRetired(p, today) },
  ];
  // Copying works from one plan year at a time.
  const yearOf = (chosen: Plan[]) => (new Set(chosen.map((p) => p.plan_year)).size === 1 ? chosen[0].plan_year : undefined);
</script>

<Hero title="Plans" detail={list.data ? plural(list.data.all.length, "plan") : ""} mood="happy" prop="box">
  {#snippet actions()}
    <Button variant="secondary" href="/policies/link">Link policies</Button>
    <Button variant="secondary" href={/^\d{4}$/.test(year) ? `/plans/compare?year=${year}` : "/plans/compare"}>Compare plans</Button>
    <Button variant="secondary" href="/plans/cms">Add from CMS data</Button>
    <Button variant="secondary" href="/plans/copy">Copy to a new year</Button>
    <Button href="/plans/new">New plan</Button>
  {/snippet}
</Hero>
<Section from={list}>
  {#snippet children({ all, types })}
    <div class="flex flex-wrap items-center gap-3">
      <label class="flex items-center gap-2 text-sm font-semibold">Plan year
        <Pick class="w-auto" bind:value={year} options={[["all", "All years"], ...years(all).map((y) => [yearName(y), yearName(y)] as const)]} />
      </label>
      <a class="reach text-sm underline" href="/settings/plan-types">Plan types</a>
      <a class="reach text-sm underline" href="/settings/plan-data">CMS plan data</a>
    </div>
    <DataList name="plans" extra={{ year }} onextra={(e) => (year = e.year ?? "all")} rows={all.filter((p) => year === "all" || yearName(p.plan_year) === year)} {columns} filters={filters(all, types)}
      find={(p) => `${p.name} ${p.carrier} ${p.type_name} ${cmsId(p) ?? ""}`} href={(p) => `/plans/${p.id}`}>
      {#snippet card(p)}<PlanCard plan={p} />{/snippet}
      {#snippet cell(p, key)}
        {#if key === "premium"}{money(p.premium)}
        {:else if key === "year"}{yearName(p.plan_year)}
        {:else if key === "cms"}{cmsId(p) ?? "Not set"}
        {:else if key === "state"}{#if isRetired(p, today)}<Chip tone="bad">Retired</Chip>{:else}<Chip tone="good">Offered</Chip>{/if}
        {:else if key === "type"}{p.type_name}
        {:else if key === "carrier"}{p.carrier}{:else}{p.name}{/if}
      {/snippet}
      {#snippet selection(chosen)}
        {@const from = yearOf(chosen)}
        {#if from !== undefined}<Button size="sm" variant="secondary" onclick={() => goto("/plans/copy", { state: { plans: { ids: chosen.map((p) => p.id), year: from } } })}>Copy to a new year</Button>
        {:else}<span class="text-muted-foreground text-sm">To copy plans, pick them from one year.</span>{/if}
      {/snippet}
      {#snippet empty()}<Empty title="No plans here yet" detail="Add the plans you sell, or find them in CMS data."><Button href="/plans/new">New plan</Button></Empty>{/snippet}
    </DataList>
  {/snippet}
</Section>
