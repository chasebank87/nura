<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { pick, type Mods } from "$lib/app/picks";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { plans, salesYear, yearName, type Candidate } from "$lib/plans/api";

  // Plans ticked on the list come ticked here, from their own year, until another year is chosen.
  const given = page.state.plans;
  const sales = salesYear(todayText());
  let to = $state(given && given.year !== null && given.year >= sales ? Math.min(given.year + 1, Number(todayText().slice(0, 4)) + 2) : sales);
  // svelte-ignore state_referenced_locally
  let from = $state<number | null>(given ? given.year : to - 1);
  let ticked = given?.ids ?? [];
  const years = new Loaded(async () => [...new Set((await plans.list()).map((p) => p.plan_year))].sort((a, b) => (b ?? 0) - (a ?? 0)));
  const list = new Loaded(() => plans.copyCandidates(from, to));
  let chosen = $state<string[]>([]);
  $effect(() => {
    void [from, to];
    chosen = ticked;
    ticked = [];
    void list.reload();
  });
  const note = (c: Candidate) => (c.exists ? ["Already in the new year", "plain"] : c.cms === "county_not_listed" || c.cms === "no_area" ? [`Found in ${to} CMS data`, "good"]
    : c.cms === "id_absent" ? [`Not in ${to} CMS data`, "warn"] : c.cms === "no_dataset" ? [`No ${to} CMS data`, "plain"] : ["Can't be checked", "plain"]) as [string, "plain"];
  // Shift-click ticks every plan from the last one clicked, as on the lists. Plans already copied are skipped.
  let anchor: string | null = null;
  const click = (rows: Candidate[], id: string, mods: Mods) => {
    const open = rows.filter((c) => !c.exists).map((c) => c.id);
    ({ selected: chosen, anchor } = pick(chosen, id, open, anchor, mods));
  };
  const selected = $derived(chosen.filter((id) => list.data?.some((c) => c.id === id && !c.exists)));

  async function copy() {
    if (await act(() => plans.copy(selected, to), `Copied ${plural(selected.length, "plan")} to ${to}`)) await goto("/plans");
  }
</script>

<Hero title="Copy to a new year" trail={[{ label: "Plans", href: "/plans" }, { label: "Copy to a new year" }]} detail="Review each copy before you use it. The original plans and their policies stay as they are.">
  {#snippet actions()}
    <Button variant="secondary" href="/plans">Cancel</Button>
    <Button disabled={selected.length === 0 || from === to} onclick={copy}>Copy {plural(selected.length, "plan")}</Button>
  {/snippet}
</Hero>
<section class="card two">
  <label class="grid gap-1.5 font-semibold">From
    <!-- A plan with no year is null here and "" in the control. -->
    <Pick bind:value={() => (from === null ? "" : String(from)), (v) => (from = v === "" ? null : Number(v))}
      options={[...(years.data && !years.data.includes(from) ? [from] : []), ...(years.data ?? [])].map((y) => [y === null ? "" : String(y), yearName(y)] as const)} />
  </label>
  <label class="grid gap-1.5 font-semibold">To
    <Pick bind:value={() => String(to), (v) => (to = Number(v))} options={[-1, 0, 1, 2].map((n) => String(Number(todayText().slice(0, 4)) + n)).map((y) => [y, y] as const)} />
  </label>
</section>
<Section from={list}>
  {#snippet children(rows)}
    <section class="card">
      {#if from === to}<Empty mood="happy" title="Choose two different years" />
      {:else if rows.length === 0}<Empty mood="happy" title="No plans in {yearName(from)}" detail="Retired plans are left out. Choose another year." />
      {:else}
        <ul class="grid gap-2">
          {#each rows as c (c.id)}
            <li class="flex flex-wrap items-center gap-2">
              <label class="flex min-w-48 flex-1 items-center gap-2 font-semibold"><input type="checkbox" checked={chosen.includes(c.id)} onclick={(e) => click(rows, c.id, e)} disabled={c.exists} />{c.name}</label>
              <span class="text-muted-foreground text-sm">{c.carrier}</span><Chip tone={note(c)[1]}>{note(c)[0]}</Chip>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {/snippet}
</Section>
