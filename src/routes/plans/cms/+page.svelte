<script lang="ts">
  import { page } from "$app/state";
  import Ask from "$lib/app/Ask.svelte";
  import { act, asError, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { here } from "$lib/app/device";
  import { money, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { keyAction, pick, rowSelects, set, type Mods } from "$lib/app/picks";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import SelectBar from "$lib/app/SelectBar.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { counties, countyText, customers } from "$lib/customers/api";
  import { cms, dataAge, salesYear, type CmsId, type CmsPlan, type Comparison } from "$lib/plans/api";

  const setup = new Loaded(async () => {
    const [sets, people] = await Promise.all([cms.datasets(), customers.list()]);
    return { sets, people };
  });
  const places = new Loaded(counties);
  let year = $state(Number(page.url.searchParams.get("year")) || salesYear(todayText()));
  let customer = $state(page.url.searchParams.get("customer") ?? "");
  let text = $state("");
  const person = $derived(setup.data?.people.find((p) => p.id === customer));
  const noCounty = $derived(!!person && !person.county_fips);
  const found = new Loaded(async () => (noCounty ? [] : cms.find(year, customer || null, text)));
  $effect(() => {
    void [year, customer, text, noCounty];
    const timer = setTimeout(() => void found.reload(), 120);
    return () => clearTimeout(timer);
  });
  const current = $derived(setup.data?.sets.find((s) => s.plan_year === year));

  let comparing = $state(false);
  let seen = $state.raw<Comparison>();
  let chosen = $state<string[]>([]);
  let problem = $state("");
  const id = (p: CmsPlan): CmsId => [p.contract, p.plan, p.segment];
  const fieldName = { name: "Name", carrier: "Carrier", premium: "Premium" };
  const shown = (field: string, value: string | number | null) => (field === "premium" ? money(value as number | null) : String(value ?? "Not set"));

  async function compare(p: CmsPlan) {
    problem = "";
    try {
      seen = await cms.compare(p.plan_year, id(p));
      chosen = [];
      comparing = true;
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function apply() {
    const c = seen;
    if (!c?.existing) return;
    const own = c.existing;
    return (await act(() => cms.apply(own.id, c.cms.plan_year, id(c.cms), chosen, own.version), "Plan updated")) !== null;
  }

  // Several plans at once, such as every plan a carrier sells in one county. Plans already in the catalog
  // can't be added again, so they have no box. The year is in the key, so another year's plans never match.
  let picks = $state<string[]>([]);
  let anchor = $state<string | null>(null);
  const keyOf = (p: CmsPlan) => `${p.plan_year}:${id(p).join("-")}`;
  const addable = (rows: CmsPlan[]) => rows.filter((p) => !p.catalog_id).map(keyOf);
  const clear = () => { picks = []; anchor = null; };
  const click = (rows: CmsPlan[], key: string, mods: Mods) => ({ selected: picks, anchor } = pick(picks, key, addable(rows), anchor, mods));
  const every = (rows: CmsPlan[], on: boolean) => { picks = on ? set(picks, addable(rows), true) : []; anchor = null; };
  function rowClick(e: MouseEvent, rows: CmsPlan[], p: CmsPlan) {
    // A click on the box itself is the box's to handle, or it would count twice.
    if (p.catalog_id || !rowSelects(e)) return;
    e.preventDefault();
    click(rows, keyOf(p), { shiftKey: e.shiftKey });
  }
  // Shift-clicking a row would also select its text.
  const noText = (e: MouseEvent) => e.shiftKey && e.preventDefault();
  function keys(e: KeyboardEvent, rows: CmsPlan[]) {
    const action = keyAction(e);
    if (action === "clear" && picks.length) { clear(); e.preventDefault(); }
    else if (action === "all" && addable(rows).length) { every(rows, true); e.preventDefault(); }
  }
  async function addAll(plans: CmsPlan[]) {
    const ids = plans.map(id);
    // Plans that reached the catalog some other way meanwhile are skipped, so the message gives no count.
    if (await act(() => cms.addMany(plans[0].plan_year, ids), "Plans added to your catalog. Their commission is unknown.")) clear();
  }
</script>

<Hero title="Add from CMS data" trail={[{ label: "Plans", href: "/plans" }, { label: "Add from CMS data" }]} detail="Search the CMS data you imported and add plans from it. The search runs on {here}." >
  {#snippet actions()}<Button variant="secondary" href="/plans/compare?year={year}{customer ? `&customer=${customer}` : ""}">Compare plans</Button><Button variant="secondary" href="/plans">Back to plans</Button>{/snippet}
</Hero>
{#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
<Section from={setup}>
  {#snippet children({ sets, people })}
    {#if sets.length === 0}
      <section class="card"><Empty mood="happy" title="No CMS data yet" detail="Import a plan file and a service area file first."><Button href="/settings/plan-data">Import CMS data</Button></Empty></section>
    {:else}
      <section class="card grid gap-4 sm:grid-cols-3">
        <label class="grid gap-1.5 font-semibold">Plan year
          <Pick bind:value={() => String(year), (v) => (year = Number(v))}
            options={[...(current ? [] : [[String(year), `${year}, no data`] as const]), ...sets.map((s) => [String(s.plan_year), String(s.plan_year)] as const)]} />
        </label>
        <label class="grid gap-1.5 font-semibold">Sold in the county of
          <Pick bind:value={customer} options={[["", "Any county"], ...people.map((p) => [p.id, p.name] as const)]} />
        </label>
        <label class="grid gap-1.5 font-semibold">Find<Input type="search" placeholder="Name, carrier or ID" bind:value={text} /></label>
      </section>
      {#if current}<p class="note">{dataAge(current.dataset)}.{current.dataset.old ? " It may be out of date." : ""}</p>
      {:else}<p class="note">There is no CMS data for {year}. <a class="underline" href="/settings/plan-data">Import CMS data</a></p>{/if}
      {#if person?.county_fips}<p class="text-muted-foreground text-sm">{person.name} lives in {countyText(places.data, person.county_fips)}.</p>{/if}
      {#if noCounty}<p class="note">{person?.name} has no county, so a match is unknown. <a class="underline" href="/customers/{customer}/edit">Edit customer</a></p>{/if}
      <Section from={found}>
        {#snippet children(rows)}
          {@const open = addable(rows)}
          {@const chosen = rows.filter((p) => !p.catalog_id && picks.includes(keyOf(p)))}
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <section class="card" aria-label="Plans found" onkeydown={(e) => keys(e, rows)}>
            {#if rows.length === 0}<Empty mood="happy" title="No plans found" detail="Try another word, year or county." />{:else}
              <div class="flex flex-wrap items-center gap-x-5 gap-y-2">
                <p class="text-muted-foreground mr-auto text-sm" role="status">{rows.length === 300 ? "The first 300 plans. Type to narrow the list." : plural(rows.length, "plan")}</p>
                {#if open.length > 1}
                  <label class="flex items-center gap-2 text-sm font-semibold"><input type="checkbox" class="tick" checked={chosen.length === open.length} indeterminate={chosen.length > 0 && chosen.length < open.length}
                    onchange={(e) => every(rows, e.currentTarget.checked)} />Select all {plural(open.length, "plan")} not in your catalog</label>
                {/if}
              </div>
              <ul class={["mt-2 grid gap-3", chosen.length && "mb-3"]}>
                {#each rows as p (keyOf(p))}
                  <!-- ⌘, Ctrl and Shift clicks select. The box is the way in for the keyboard and VoiceOver. -->
                  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
                  <li class="flex flex-wrap items-center gap-2" onclickcapture={(e) => rowClick(e, rows, p)} onmousedown={noText}>
                    <!-- A plan in the catalog keeps the space, so names line up. -->
                    {#if p.catalog_id}<span class="size-6 flex-none" aria-hidden="true"></span>
                    {:else}<input type="checkbox" class="tick" aria-label="Select {p.name}, {id(p).join('-')}" checked={picks.includes(keyOf(p))} onclick={(e) => click(rows, keyOf(p), e)} />{/if}
                    <span class="min-w-56 flex-1"><b class="break-words">{p.name}</b><span class="text-muted-foreground block text-sm">{p.carrier}, {p.contract}-{p.plan}-{p.segment}, {p.kind === "drug" ? "drug plan" : "Medicare Advantage"}, {p.premium === null ? "premium unknown" : `${money(p.premium)} premium`}</span></span>
                    {#if p.catalog_id}<Chip tone="good">In your catalog</Chip><Button variant="secondary" onclick={() => compare(p)}>Compare</Button>
                    {:else}<Button variant="secondary" onclick={() => act(() => cms.add(p.plan_year, id(p)), "Plan added. Its commission is unknown.")}>Add</Button>{/if}
                  </li>
                {/each}
              </ul>
              <SelectBar count={chosen.length} onclear={clear}><Button size="sm" onclick={() => addAll(chosen)}>Add {plural(chosen.length, "plan")}</Button></SelectBar>
            {/if}
          </section>
        {/snippet}
      </Section>
    {/if}
  {/snippet}
</Section>
<Ask bind:open={comparing} title="Compare with your plan" detail={seen?.differences.length ? "Choose what to take from CMS data. Everything else stays." : "Name, carrier and premium are the same."} action="Use chosen values" disabled={chosen.length === 0} onconfirm={apply}>
  {#if seen}
    <ul class="grid gap-2">
      {#each seen.differences as d (d.field)}
        <li><label class="flex items-start gap-2"><input class="mt-1.5" type="checkbox" value={d.field} bind:group={chosen} /><span><b>{fieldName[d.field]}</b><br />Yours: {shown(d.field, d.own)}<br />CMS: {shown(d.field, d.cms)}</span></label></li>
      {/each}
    </ul>
  {/if}
</Ask>
