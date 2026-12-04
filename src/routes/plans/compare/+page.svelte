<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { parseMoney, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { counties, countyText, customers } from "$lib/customers/api";
  import { comparison, dataAge, salesYear } from "$lib/plans/api";
  import { addPlan, ageNotice, cellNote, keyOf, keyText, removePlan, replacePlan, snpName, sourceText, type Cell, type Filters, type Key, type Sort } from "$lib/plans/compare";

  const people = new Loaded(customers.list);
  const places = new Loaded(counties);
  let year = $state(Number(page.url.searchParams.get("year")) || salesYear(todayText()));
  let customer = $state(page.url.searchParams.get("customer") ?? "");
  const given = page.url.searchParams.get("county") ?? "";
  let county = $state(given);
  let state_ = $state(given.slice(0, 2));
  const person = $derived(people.data?.find((p) => p.id === customer));
  const years = $derived([...new Set([year, ...[-1, 0, 1].map((n) => Number(todayText().slice(0, 4)) + n)])].sort((a, b) => b - a));

  // Filters. Money is typed in dollars and sent in cents.
  let planType = $state("");
  let drugs = $state("");
  let carrier = $state("");
  let maxPremium = $state("");
  let maxMoop = $state("");
  let minStars = $state("");
  let showSnp = $state(false);
  let sort = $state<Sort>("premium");
  const premiumCents = $derived(parseMoney(maxPremium));
  const moopCents = $derived(parseMoney(maxMoop));
  const filters = $derived<Filters>({
    plan_type: planType || null, drugs: drugs === "" ? null : drugs === "yes", carrier: carrier || null,
    max_premium: Number.isNaN(premiumCents) ? null : premiumCents, max_moop: Number.isNaN(moopCents) ? null : moopCents,
    min_stars: minStars ? Number(minStars) : null, show_snp: showSnp, sort,
  });

  const list = new Loaded(() => comparison.list(year, customer || null, county || null, $state.snapshot(filters)));
  $effect(() => {
    void [year, customer, county, filters];
    const timer = setTimeout(() => void list.reload(), 150);
    return () => clearTimeout(timer);
  });

  // The plans side by side, in the order they were picked.
  let chosen = $state<Key[]>([]);
  const grid = new Loaded(async () => (chosen.length ? comparison.grid(year, $state.snapshot(chosen) as Key[]) : null));
  $effect(() => {
    void [chosen, year];
    void grid.reload();
  });
  // Another place sells other plans, so the comparison starts over.
  let place = "";
  $effect(() => {
    const now = `${year}|${list.data?.county ?? ""}`;
    if (place && now !== place) chosen = [];
    place = now;
  });
  let hideSame = $state(false);
  let sources = $state(false);

  let waiting = $state<Key>();
  let replacing = $state(false);
  let replaced = $state("");
  function toggle(k: Key) {
    if (chosen.some((c) => keyText(c) === keyText(k))) return void (chosen = removePlan(chosen, k));
    const next = addPlan(chosen, k);
    if (!next.full) return void (chosen = next.chosen);
    waiting = k;
    replaced = "";
    replacing = true;
  }
  function replace() {
    const old = chosen.find((c) => keyText(c) === replaced);
    if (!old || !waiting) return false;
    chosen = replacePlan(chosen, old, waiting);
  }

  let asking = $state(false);
  let target = $state<Key>();
  let who = $state("");
  async function choose(k: Key) {
    if (!customer) {
      target = k;
      who = "";
      asking = true;
      return;
    }
    await finish(k, customer);
  }
  async function finish(k: Key, id: string) {
    const done = await act(() => comparison.choose(year, id, list.data?.county ?? null, k, $state.snapshot(chosen) as Key[]), "Plan chosen. The comparison is on the customer's timeline.", "Choose plan from comparison");
    if (done) await goto(`/policies/new?customer=${id}&plan=${done.id}&year=${year}`);
    return done !== null;
  }

  const stars = ["1", "1.5", "2", "2.5", "3", "3.5", "4", "4.5", "5"];
  const sorts: [Sort, string][] = [["premium", "Total premium"], ["moop", "Out-of-pocket maximum"], ["stars", "Star rating"]];
  const shown = (cell: Cell) => (cell.kind === "unknown" ? "Unknown" : cell.text);
</script>

<Hero title="Compare plans" detail="Plans sold in one county, side by side. Everything is read from CMS data on this Mac.">
  {#snippet actions()}
    {#if customer}<Button variant="secondary" href="/customers/{customer}">Back to customer</Button>{/if}
    <Button variant="secondary" href="/plans">Back to plans</Button>
  {/snippet}
</Hero>

<section class="card grid gap-4 sm:grid-cols-3">
  <label class="grid gap-1.5 font-semibold">Plan year
    <select class="select" bind:value={year}>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select>
  </label>
  <label class="grid gap-1.5 font-semibold">Customer
    <select class="select" bind:value={customer} onchange={() => (county = state_ = "")} disabled={!people.data}>
      <option value="">None, pick a county</option>
      {#each people.data ?? [] as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
    </select>
  </label>
  {#if !person?.county_fips}
    <div class="grid gap-1.5">
      <span class="font-semibold">County</span>
      <div class="flex gap-2">
        <select class="select" aria-label="State" bind:value={state_} onchange={() => (county = "")} disabled={!places.data}>
          <option value="">State</option>
          {#each places.data ?? [] as s (s.fips)}<option value={s.fips}>{s.name}</option>{/each}
        </select>
        <select class="select" aria-label="County" bind:value={county} disabled={!state_}>
          <option value="">County</option>
          {#each places.data?.find((s) => s.fips === state_)?.counties ?? [] as [code, name] (code)}<option value={code}>{name}</option>{/each}
        </select>
      </div>
    </div>
  {/if}
</section>

<Section from={list}>
  {#snippet children(l)}
    {#if l.needs_county}
      <section class="card">
        {#if person && l.candidates.length > 0}
          <Empty mood="happy" title="Which county?" detail="{person.name} has no county. Their ZIP can be in {plural(l.candidates.length, 'county', 'counties')}. Pick one, or choose another above.">
            <div class="flex flex-wrap justify-center gap-2">
              {#each l.candidates as code (code)}<Button variant="secondary" onclick={() => { county = code; state_ = code.slice(0, 2); }}>{countyText(places.data, code)}</Button>{/each}
            </div>
          </Empty>
        {:else if person}
          <Empty mood="happy" title="Which county?" detail="{person.name} has no county, and no county is known for their ZIP. Choose the state and county above."><Button variant="secondary" href="/customers/{customer}/edit">Edit customer</Button></Empty>
        {:else}
          <Empty mood="happy" title="Pick a customer or a county" detail="The list shows the plans sold in that county." />
        {/if}
      </section>
    {:else if !l.dataset}
      <section class="card">
        <Empty mood="happy" title="No CMS data for {year}" detail="Import the CMS Landscape and PBP files for {year} to compare plans.">
          <Button href="/settings/plan-data">{l.download ? "Download or import CMS data" : "Import CMS data"}</Button>
        </Empty>
      </section>
    {:else}
      <p class="note">{dataAge(l.dataset)}{l.dataset.release ? `, release ${l.dataset.release}` : ""}.{l.dataset.old ? " It may be out of date." : ""}{l.dataset.origin === "csv" ? " It came from Nura's own CSV layout, so only name, carrier and premium are known." : !l.dataset.pbp ? " It has no PBP benefit files, so benefit figures are unknown." : ""}</p>
      <section class="card grid gap-4 sm:grid-cols-4">
        <label class="grid gap-1.5 font-semibold">Plan type
          <select class="select" bind:value={planType}><option value="">Any</option>{#each l.types as t (t)}<option value={t}>{t}</option>{/each}</select>
        </label>
        <label class="grid gap-1.5 font-semibold">Drug coverage
          <select class="select" bind:value={drugs}><option value="">Any</option><option value="yes">Covers drugs</option><option value="no">No drug coverage</option></select>
        </label>
        <label class="grid gap-1.5 font-semibold">Carrier
          <select class="select" bind:value={carrier}><option value="">Any</option>{#each l.carriers as c (c)}<option value={c}>{c}</option>{/each}</select>
        </label>
        <label class="grid gap-1.5 font-semibold">Sort by
          <select class="select" bind:value={sort}>{#each sorts as [value, name] (value)}<option {value}>{name}</option>{/each}</select>
        </label>
        <label class="grid gap-1.5 font-semibold">Highest monthly premium
          <Input inputmode="decimal" placeholder="Any" bind:value={maxPremium} aria-invalid={Number.isNaN(premiumCents)} />
          {#if Number.isNaN(premiumCents)}<span class="text-destructive text-sm font-normal">Type an amount such as 50 or 49.90.</span>{/if}
        </label>
        <label class="grid gap-1.5 font-semibold">Highest out-of-pocket maximum
          <Input inputmode="decimal" placeholder="Any" bind:value={maxMoop} aria-invalid={Number.isNaN(moopCents)} />
          {#if Number.isNaN(moopCents)}<span class="text-destructive text-sm font-normal">Type an amount such as 5000.</span>{/if}
        </label>
        <label class="grid gap-1.5 font-semibold">Lowest star rating
          <select class="select" bind:value={minStars}><option value="">Any</option>{#each stars as s (s)}<option value={String(Number(s) * 10)}>{s} stars</option>{/each}</select>
        </label>
        <label class="flex items-center gap-2 self-end font-semibold"><input type="checkbox" bind:checked={showSnp} />Show Special Needs Plans</label>
      </section>
      <section class="card">
        {#if l.total === 0}
          <Empty mood="happy" title="No plans found" detail="No plans were found for {l.county_name} in {year}. {dataAge(l.dataset)}." />
        {:else}
          <p class="text-muted-foreground text-sm" role="status">
            {plural(l.plans.length, "plan")} in {l.county_name}{l.plans.length < l.total ? ` out of ${l.total}` : ""}.
            {#if l.hidden_snp > 0}{plural(l.hidden_snp, "Special Needs Plan is", "Special Needs Plans are")} hidden.{/if}
            Plans with an unknown value stay in the list and sort last.
          </p>
          {#if l.plans.length === 0}
            <Empty mood="happy" title="No plans match" detail="Try fewer filters." />
          {:else}
            <ul class="mt-3 grid gap-3">
              {#each l.plans as p (`${p.contract}${p.plan}${p.segment}`)}
                {@const k = keyOf(p)}
                {@const picked = chosen.some((c) => keyText(c) === keyText(k))}
                <li class="flex flex-wrap items-center gap-2">
                  <span class="min-w-56 flex-1">
                    <b class="break-words">{p.name}</b>
                    <span class="text-muted-foreground block text-sm">{p.carrier}, {keyText(k)}, {p.plan_type ?? (p.kind === "drug" ? "drug plan" : "Medicare Advantage")}</span>
                    <span class="block text-sm">
                      <span title={cellNote(p.premium)}>Premium {shown(p.premium)}</span>,
                      <span title={cellNote(p.moop)}>out-of-pocket maximum {shown(p.moop)}</span>,
                      <span title={cellNote(p.stars)}>rating {shown(p.stars)}</span>
                    </span>
                  </span>
                  {#if p.snp_type}<Chip tone="info"><span title={snpName(p.snp_type)}>{p.snp_type}</span></Chip>{/if}
                  {#if p.catalog_id}<Chip tone="good">In your catalog</Chip>{/if}
                  <Button variant={picked ? "default" : "secondary"} aria-pressed={picked} onclick={() => toggle(k)}>{picked ? "Comparing" : "Compare"}</Button>
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </section>
    {/if}
  {/snippet}
</Section>

{#if chosen.length > 0}
  <Section from={grid}>
    {#snippet children(g)}
      {#if g}
        <section class="card grid gap-3">
          <div class="flex flex-wrap items-center gap-3">
            <h2 class="flex-1">Side by side</h2>
            <label class="flex items-center gap-2 text-sm font-semibold"><input type="checkbox" bind:checked={hideSame} />Hide rows that are the same</label>
            <label class="flex items-center gap-2 text-sm font-semibold"><input type="checkbox" bind:checked={sources} />Show sources</label>
          </div>
          {#if ageNotice(g.dataset)}<p class="note warn" role="status">{ageNotice(g.dataset)}</p>{/if}
          {#if hideSame && g.same > 0}<p class="text-muted-foreground text-sm" role="status">{plural(g.same, "row is", "rows are")} the same for every plan and hidden.</p>{/if}
          <p class="text-muted-foreground text-sm">The lowest cost in a row is marked only when every plan has a single known value of the same kind, such as all dollar amounts for the same period. Hover a value to see its source.</p>
          <div class="overflow-x-auto">
            <table>
              <thead>
                <tr>
                  <th scope="col"><span class="sr-only">Figure</span></th>
                  {#each g.plans as p (`${p.contract}${p.plan}${p.segment}`)}
                    <th scope="col" class="align-top">
                      <b class="break-words">{p.name}</b>
                      <span class="text-muted-foreground block text-sm font-normal">{p.carrier}, {keyText(keyOf(p))}</span>
                      {#if p.snp_type}<span class="block"><Chip tone="info">{p.snp_type}</Chip></span>{/if}
                      <span class="mt-2 flex flex-wrap gap-2">
                        <Button size="sm" onclick={() => choose(keyOf(p))}>{person ? `Choose for ${person.name}` : "Choose"}</Button>
                        <Button size="sm" variant="ghost" onclick={() => (chosen = removePlan(chosen, keyOf(p)))}>Remove</Button>
                      </span>
                    </th>
                  {/each}
                </tr>
              </thead>
              {#each g.groups as group (group.key)}
                <tbody>
                  <tr><th scope="colgroup" colspan={g.plans.length + 1} class="pt-4 text-left">{group.label}</th></tr>
                  {#each group.rows.filter((r) => !(hideSame && r.same)) as r (r.figure)}
                    <tr>
                      <th scope="row" class="text-left font-normal">{r.label}</th>
                      {#each r.cells as c, i (i)}
                        <td title={cellNote(c)} class:text-muted-foreground={c.kind === "unknown"}>
                          {shown(c)}
                          {#if r.lowest.includes(i)} <Chip tone="good">Lowest</Chip>{/if}
                          {#if sources}<span class="text-muted-foreground block text-xs break-all">{c.kind === "unknown" ? cellNote(c) : sourceText(c)}</span>{/if}
                        </td>
                      {/each}
                    </tr>
                  {/each}
                </tbody>
              {/each}
            </table>
          </div>
        </section>
      {/if}
    {/snippet}
  </Section>
{/if}

<Ask bind:open={replacing} title="Replace which plan?" detail="Up to four plans fit side by side." action="Replace" disabled={!replaced} onconfirm={replace}>
  <ul class="grid gap-2">
    {#each grid.data?.plans ?? [] as p (`${p.contract}${p.plan}${p.segment}`)}
      <li><label class="flex items-center gap-2"><input type="radio" name="replaced" value={keyText(keyOf(p))} bind:group={replaced} />{p.name}</label></li>
    {/each}
  </ul>
</Ask>

<Ask bind:open={asking} title="Choose for which customer?" detail="The plan is added to your catalog if needed, the comparison goes on the customer's timeline, and the sale form opens." action="Choose" disabled={!who} onconfirm={() => (target ? finish(target, who) : false)}>
  <label class="grid gap-1.5 font-semibold">Customer
    <select class="select" bind:value={who}>
      <option value="">Choose a customer</option>
      {#each people.data ?? [] as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
    </select>
  </label>
</Ask>
