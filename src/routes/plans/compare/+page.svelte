<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { tick } from "svelte";
  import { X } from "@lucide/svelte";
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { here, ios } from "$lib/app/device";
  import { parseMoney, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { counties, countyText, customers } from "$lib/customers/api";
  import { cmsDownload, comparison, dataAge, salesYear } from "$lib/plans/api";
  import {
    MOST, addPlan, ageNotice, cellNote, keyOf, keyText, premiumOf, removePlan, replacePlan, shownGroups, snpName, sourceText,
    type Cell, type Filters, type Key, type Sort,
  } from "$lib/plans/compare";

  const people = new Loaded(customers.list);
  // iPhone and iPad keep plan data for some states only (owner decision 8).
  let kept = $state<string[] | null>(null);
  if (ios) void cmsDownload.status().then((d) => (kept = d.states)).catch(() => {});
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
  // The agent opens and closes More filters. Svelte keeps it open while they type in it.
  let moreOpen = $state(false);
  const moreActive = $derived([carrier, maxPremium.trim(), maxMoop.trim(), minStars].filter(Boolean).length + (showSnp ? 1 : 0));

  // Each load remembers the place it was asked for. Until the answer for the current place arrives, the list is stale.
  const listKey = $derived(`${year}|${customer}|${county}`);
  const list = new Loaded(async () => {
    const key = listKey;
    return { key, ...(await comparison.list(year, customer || null, county || null, $state.snapshot(filters))) };
  });
  const listStale = $derived(list.data !== undefined && list.data.key !== listKey);
  $effect(() => {
    void [year, customer, county, filters];
    const timer = setTimeout(() => void list.reload(), 150);
    return () => clearTimeout(timer);
  });

  // The plans side by side, in the order they were picked.
  let chosen = $state<Key[]>([]);
  const gridKey = $derived(`${year}|${chosen.map(keyText).join(",")}`);
  const grid = new Loaded(async () => {
    const key = gridKey;
    return { key, grid: chosen.length ? await comparison.grid(year, $state.snapshot(chosen) as Key[]) : null };
  });
  const gridBusy = $derived(grid.data !== undefined && grid.data.key !== gridKey);
  $effect(() => {
    void [chosen, year];
    void grid.reload();
  });
  // Another place sells other plans, so the comparison starts over.
  let place = "";
  $effect(() => {
    const now = `${year}|${list.data?.county ?? ""}`;
    if (place && now !== place) {
      chosen = [];
      pane = "plans";
    }
    place = now;
  });
  let hideSame = $state(false);
  $effect(() => {
    if (chosen.length < 2) hideSame = false;
  });
  // A new county or year may not offer the chosen carrier or plan type, so those filters reset.
  $effect(() => {
    const l = list.data;
    if (!l || listStale) return;
    if (carrier && !l.carriers.includes(carrier)) carrier = "";
    if (planType && !l.types.includes(planType)) planType = "";
  });
  let sources = $state(false);
  // In the stacked layout one pane shows at a time.
  let pane = $state<"plans" | "compare">("plans");
  // True while plan columns are hidden to the right, so the frame shows a fade.
  let edgeMore = $state(false);
  // On a phone the comparison shows one plan at a time. `showing` is the plan in view.
  let frameEl = $state<HTMLElement>();
  let showing = $state(0);
  const planWidth = (frame: HTMLElement) => frame.querySelector<HTMLElement>("thead th.plan")?.offsetWidth || 1;
  function showPlan(i: number) {
    frameEl?.scrollTo({ left: i * planWidth(frameEl), behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  }
  function watchEdge(frame: HTMLElement) {
    frameEl = frame;
    const look = () => {
      edgeMore = frame.scrollWidth - frame.clientWidth - frame.scrollLeft > 4;
      showing = Math.round(frame.scrollLeft / planWidth(frame));
    };
    const watcher = new ResizeObserver(look);
    watcher.observe(frame);
    const table = frame.querySelector("table");
    if (table) watcher.observe(table);
    frame.addEventListener("scroll", look, { passive: true });
    // Scroll padding alone doesn't always reveal a focused button in older WebKit, so measure it against the sticky column.
    const reveal = (event: FocusEvent) => {
      const target = event.target as HTMLElement;
      if (target === frame) return;
      const stuck = frame.querySelector<HTMLElement>("thead .corner")?.offsetWidth ?? 0;
      const box = frame.getBoundingClientRect();
      const at = target.getBoundingClientRect();
      if (at.left < box.left + stuck) frame.scrollLeft -= box.left + stuck - at.left + 8;
      else if (at.right > box.right) frame.scrollLeft += at.right - box.right + 8;
    };
    frame.addEventListener("focusin", reveal);
    look();
    return () => {
      if (frameEl === frame) frameEl = undefined;
      watcher.disconnect();
      frame.removeEventListener("scroll", look);
      frame.removeEventListener("focusin", reveal);
    };
  }
  async function showCompare() {
    pane = "compare";
    await tick();
    const title = document.getElementById("matrix-title");
    title?.focus({ preventScroll: true });
    title?.scrollIntoView({ block: "nearest" });
  }

  const isPicked = (k: Key) => chosen.some((c) => keyText(c) === keyText(k));
  /** A picked plan's name, from the list or the grid. */
  const nameOf = (k: Key) =>
    list.data?.plans.find((p) => keyText(keyOf(p)) === keyText(k))?.name ?? grid.data?.grid?.plans.find((p) => keyText(keyOf(p)) === keyText(k))?.name ?? keyText(k);

  let waiting = $state<Key>();
  let replacing = $state(false);
  let replaced = $state("");
  function toggle(k: Key) {
    if (isPicked(k)) return void (chosen = removePlan(chosen, k));
    if (listStale) return;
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
  // Choosing saves the list's county with the comparison, so both must answer the context on screen.
  const settled = $derived(!listStale && !gridBusy && list.data !== undefined);
  async function choose(k: Key) {
    if (!settled) return;
    if (!customer) {
      target = k;
      who = "";
      asking = true;
      return;
    }
    await finish(k, customer);
  }
  async function finish(k: Key, id: string) {
    if (!settled) return false;
    const done = await act(() => comparison.choose(year, id, list.data?.county ?? null, k, $state.snapshot(chosen) as Key[]), "Comparison saved to the customer's timeline.", "Choose plan from comparison");
    if (done) await goto(`/policies/new?customer=${id}&plan=${done.id}&year=${year}`);
    return done !== null;
  }

  const stars = ["1", "1.5", "2", "2.5", "3", "3.5", "4", "4.5", "5"];
  const sorts: [Sort, string][] = [["premium", "Total premium"], ["moop", "In-network max"], ["stars", "Star rating"]];
  const shown = (cell: Cell) => (cell.kind === "unknown" ? "Unknown" : cell.text);
</script>

<Hero title="Compare plans" trail={[{ label: "Plans", href: "/plans" }, { label: "Compare plans" }]} detail="Pick a county, then tick up to {MOST} plans to compare. Uses the CMS data on {here}.">
  {#snippet actions()}
    {#if customer}<Button variant="secondary" href="/customers/{customer}">Back to customer</Button>{/if}
    <Button variant="secondary" href="/plans">Back to plans</Button>
  {/snippet}
</Hero>

<div class="grid gap-2">
  <section class="card context flex flex-wrap items-end gap-3">
    <label class="grid w-28 gap-1.5 font-semibold">Plan year
      <Pick bind:value={() => String(year), (v) => (year = Number(v))} options={years.map((y) => [String(y), String(y)] as const)} />
    </label>
    <label class="grid w-64 max-w-full gap-1.5 font-semibold">Customer
      <Pick bind:value={customer} onchange={() => (county = state_ = "")} disabled={!people.data} options={[["", "None, pick a county"], ...(people.data ?? []).map((p) => [p.id, p.name] as const)]} />
    </label>
    {#if person?.county_fips}
      <div class="grid gap-1.5">
        <span class="font-semibold">County</span>
        <span class="flex h-8 items-center">{(!listStale && list.data?.county_name) || countyText(places.data, person.county_fips)}</span>
      </div>
    {:else}
      <label class="grid w-44 gap-1.5 font-semibold">State
        <Pick bind:value={state_} onchange={() => (county = "")} disabled={!places.data} options={[["", "Choose a state"], ...(places.data ?? []).map((s) => [s.fips, s.name] as const)]} />
      </label>
      <label class="grid w-56 max-w-full gap-1.5 font-semibold">County
        <Pick bind:value={county} disabled={!state_} options={[["", "Choose a county"], ...(places.data?.find((s) => s.fips === state_)?.counties ?? [])]} />
      </label>
    {/if}
  </section>
  {#if list.data?.dataset}
    {@const d = list.data.dataset}
    <p class="text-muted-foreground px-5 text-sm">
      {dataAge(d)}{d.release ? `, release ${d.release}` : ""}.{d.origin === "csv" ? " It was imported from a CSV file, so it has only name, carrier and premium." : !d.pbp ? " It has no PBP benefit files, so benefit figures are unknown." : ""}
    </p>
    {#if ageNotice(d)}<p class="old px-5 text-sm font-semibold" role="status">{ageNotice(d)}</p>{/if}
  {/if}
</div>

<Section from={list}>
  {#snippet children(l)}
    {#if listStale && (l.needs_county || !l.dataset)}
      <!-- The last answer was for another customer or place, so its prompts would point at the wrong counties. -->
      <!-- If that load failed, Section's error note above says so, with Try again. -->
      {#if !list.problem}<section class="card" role="status"><p class="text-muted-foreground">Loading plans{person ? ` for ${person.name}` : ""}.</p></section>{/if}
    {:else if l.needs_county}
      <section class="card">
        {#if person && l.candidates.length > 0}
          <Empty mood="happy" title="Which county?" detail="{person.name}'s ZIP covers {plural(l.candidates.length, 'county', 'counties')}. Which one do they live in?">
            <div class="flex flex-wrap justify-center gap-2">
              {#each l.candidates as code (code)}<Button variant="secondary" onclick={() => { county = code; state_ = code.slice(0, 2); }}>{countyText(places.data, code)}</Button>{/each}
            </div>
          </Empty>
        {:else if person}
          <Empty mood="happy" title="Which county?" detail="{person.name}'s record has no county, and their ZIP doesn't match one. Choose a county above or add it to their record."><Button variant="secondary" href="/customers/{customer}/edit">Edit customer</Button></Empty>
        {:else}
          <Empty mood="happy" title="Pick a customer or a county" detail="The list shows the plans sold in that county." />
        {/if}
      </section>
    {:else if !l.dataset && ios}
      <section class="card">
        <Empty mood="happy" title="No plan data on {here} for {year}" detail="Nura can download the {year} plans from cms.gov for the states where your customers live.">
          <Button href={(l.county ?? county) ? `/settings/plan-data?add=${(l.county ?? county).slice(0, 2)}` : "/settings/plan-data"}>Get plan data</Button>
        </Empty>
      </section>
    {:else if !l.dataset}
      <section class="card">
        <Empty mood="happy" title="No CMS data for {year}" detail="Import the CMS Landscape and PBP files for {year} to compare plans.">
          <Button href="/settings/plan-data">{l.download ? "Download or import CMS data" : "Import CMS data"}</Button>
        </Empty>
      </section>
    {:else if l.total === 0 && kept && l.county && !kept.includes(l.county.slice(0, 2))}
      {@const code = l.county.slice(0, 2)}
      {@const state = places.data?.find((s) => s.fips === code)?.name ?? "this state"}
      <section class="card">
        <Empty mood="happy" title="No {state} plans on {here}" detail="{here[0].toUpperCase()}{here.slice(1)} keeps plan data only for the states where your customers live.">
          <Button href="/settings/plan-data?add={code}">Get {state} plans</Button>
        </Empty>
      </section>
    {:else if l.total === 0}
      <section class="card">
        <Empty mood="happy" title="No plans in {l.county_name}" detail="The {year} CMS data lists none here. {dataAge(l.dataset)}." />
      </section>
    {:else}
      <div class="compare">
        <div class="work" data-active={pane}>
          <div class="switch segment" role="group" aria-label="View">
            <button type="button" class="pill" aria-pressed={pane === "plans"} onclick={() => (pane = "plans")}>Plans {l.plans.length}</button>
            <button type="button" class="pill" aria-pressed={pane === "compare"} onclick={() => (pane = "compare")}>Compare {chosen.length} of {MOST}</button>
          </div>

          <section class="card pane picker" aria-labelledby="picker-title">
            <h2 id="picker-title">Plans in {l.county_name}</h2>
            <div class="fields mt-3">
              <label class="grid content-start gap-1.5 text-sm font-semibold">Plan type
                <Pick bind:value={planType} options={[["", "Any"], ...l.types.map((t) => [t, t] as const)]} />
              </label>
              <label class="grid content-start gap-1.5 text-sm font-semibold">Drug coverage
                <Pick bind:value={drugs} options={[["", "Any"], ["yes", "Covers drugs"], ["no", "No drug coverage"]]} />
              </label>
              <label class="wide grid content-start gap-1.5 text-sm font-semibold">Sort by
                <Pick bind:value={() => sort, (v) => (sort = v as Sort)} options={sorts} />
              </label>
            </div>
            <details class="more mt-3" bind:open={moreOpen}>
              <summary class="text-sm font-semibold">More filters{#if moreActive > 0}<span class="count">{moreActive}<span class="sr-only"> on</span></span>{/if}</summary>
              <div class="fields mt-3">
                <label class="grid content-start gap-1.5 text-sm font-semibold">Carrier
                  <Pick bind:value={carrier} options={[["", "Any"], ...l.carriers.map((c) => [c, c] as const)]} />
                </label>
                <label class="grid content-start gap-1.5 text-sm font-semibold">Premium, at most
                  <Input inputmode="decimal" placeholder="Any" bind:value={maxPremium} aria-invalid={Number.isNaN(premiumCents)} />
                  {#if Number.isNaN(premiumCents)}<span class="text-destructive text-sm font-normal">Type an amount such as 50 or 49.90.</span>{/if}
                </label>
                <label class="grid content-start gap-1.5 text-sm font-semibold">In-network max, at most
                  <Input inputmode="decimal" placeholder="Any" bind:value={maxMoop} aria-invalid={Number.isNaN(moopCents)} />
                  {#if Number.isNaN(moopCents)}<span class="text-destructive text-sm font-normal">Type an amount such as 5000.</span>{/if}
                </label>
                <label class="grid content-start gap-1.5 text-sm font-semibold">Min stars
                  <Pick bind:value={minStars} options={[["", "Any"], ...stars.map((s) => [String(Number(s) * 10), `${s} stars`] as const)]} />
                </label>
              </div>
              <label class="mt-3 flex items-center gap-2 text-sm font-semibold"><input type="checkbox" class="tick" bind:checked={showSnp} />Show Special Needs Plans</label>
            </details>

            <p class="text-muted-foreground mt-3 text-sm" role="status">
              {plural(l.plans.length, "plan")}{l.plans.length < l.total ? ` out of ${l.total}` : ""}.
              {#if l.hidden_snp > 0}{plural(l.hidden_snp, "Special Needs Plan is", "Special Needs Plans are")} hidden.{/if}
              Unknown values sort last.
            </p>
            {#if l.plans.length === 0}
              <Empty mood="happy" title="No plans match" detail="Try fewer filters." />
            {:else}
              <ul class="rows mt-2" class:stale={listStale} aria-busy={listStale}>
                {#each l.plans as p (`${p.contract}${p.plan}${p.segment}`)}
                  {@const k = keyOf(p)}
                  {@const picked = isPicked(k)}
                  <li>
                    <label class="row" class:picked>
                      <input type="checkbox" class="tick mt-0.5" checked={picked} disabled={listStale && !picked} aria-label="Compare {p.name}"
                        onchange={(e) => { toggle(k); e.currentTarget.checked = isPicked(k); }} />
                      <span class="min-w-0">
                        <b class="block break-words">{p.name}</b>
                        <span class="text-muted-foreground block text-sm">{p.carrier} · {keyText(k)} · {p.plan_type ?? (p.kind === "drug" ? "Drug plan" : "Medicare Advantage")}</span>
                        {#if p.snp_type || p.catalog_id}
                          <span class="mt-1 flex flex-wrap gap-1.5">
                            {#if p.snp_type}<Chip tone="info"><span title={snpName(p.snp_type)}>{p.snp_type}</span></Chip>{/if}
                            {#if p.catalog_id}<Chip tone="good">In your catalog</Chip>{/if}
                          </span>
                        {/if}
                      </span>
                      <span class="figs">
                        <span title={cellNote(p.premium)} class:unknown={p.premium.kind === "unknown"}><span class="lbl">Premium</span> {shown(p.premium)}</span>
                        <span title={cellNote(p.moop)} class:unknown={p.moop.kind === "unknown"}><span class="lbl">In-network max</span> {shown(p.moop)}</span>
                        <span title={cellNote(p.stars)} class:unknown={p.stars.kind === "unknown"}><span class="lbl">Rating</span> {shown(p.stars)}</span>
                      </span>
                    </label>
                  </li>
                {/each}
              </ul>
            {/if}

            {#if chosen.length > 0}
              <div class="tray" aria-label="Picked plans" role="group">
                <ul class="flex min-w-0 flex-1 flex-wrap gap-1.5">
                  {#each chosen as k (keyText(k))}
                    {@const name = nameOf(k)}
                    <li class="picked-chip">
                      <span class="truncate" title={name}>{name}</span>
                      <button type="button" class="drop reach" aria-label="Remove {name}" onclick={() => (chosen = removePlan(chosen, k))}><X class="size-3.5" /></button>
                    </li>
                  {/each}
                </ul>
                <Button size="sm" class="rounded-full" onclick={showCompare}>Compare {chosen.length}</Button>
              </div>
            {/if}
          </section>

          <section class="card pane matrix" aria-labelledby="matrix-title">
            <div class="flex flex-wrap items-center gap-x-4 gap-y-2">
              <h2 id="matrix-title" class="flex-1" tabindex="-1">{chosen.length ? `Comparing ${plural(chosen.length, "plan")}` : "Comparison"}</h2>
              <label class="flex items-center gap-2 text-sm font-semibold"><input type="checkbox" class="tick" bind:checked={hideSame} disabled={chosen.length < 2} />Only show differences</label>
              <label class="flex items-center gap-2 text-sm font-semibold"><input type="checkbox" class="tick" bind:checked={sources} />Show sources</label>
            </div>
            <p class="text-muted-foreground mt-2 text-sm">Lowest appears only when every plan gives a comparable amount. Turn on Show sources to see where each value comes from.</p>
            {#if hideSame && grid.data?.grid && grid.data.grid.same > 0}
              <p class="text-muted-foreground text-sm" role="status">{plural(grid.data.grid.same, "row is", "rows are")} the same for every plan and hidden.</p>
            {/if}

            {#if chosen.length === 0}
              <div class="blank mt-3">
                <div class="ghosts" aria-hidden="true"><i></i><i></i><i></i></div>
                <p class="prompt">Tick up to {MOST} plans to compare them here.</p>
              </div>
            {:else}
              <Section from={grid}>
                {#snippet children({ grid: g })}
                  {#if g}
                    {@const ghost = g.plans.length === 1}
                    {@const groups = shownGroups(g.groups, hideSame && g.plans.length > 1)}
                    {#if g.plans.length > 1}
                      <div class="pager mt-3" role="group" aria-label="Plans">
                        {#each g.plans as p, i (keyText(keyOf(p)))}
                          <button type="button" class="dot reach" aria-label="Show {p.name}" aria-current={showing === i ? "true" : undefined} onclick={() => showPlan(i)}></button>
                        {/each}
                        <span class="text-muted-foreground ml-1 text-sm" aria-live="polite">Plan {Math.min(showing, g.plans.length - 1) + 1} of {g.plans.length}</span>
                      </div>
                    {/if}
                    <div class="edge mt-3" class:more={edgeMore}>
                    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                    <div class="frame" class:busy={gridBusy} tabindex="0" role="region" aria-label="Plan comparison" aria-busy={gridBusy} {@attach watchEdge}>
                      <table style:--n={g.plans.length + (ghost ? 1 : 0)}>
                        <colgroup>
                          <col class="label-col" />
                          {#each g.plans as p (keyText(keyOf(p)))}<col class="plan-col" />{/each}
                          {#if ghost}<col class="plan-col" />{/if}
                        </colgroup>
                        <thead>
                          <tr>
                            <th scope="col" class="corner"><span class="sr-only">Figure</span></th>
                            {#each g.plans as p (keyText(keyOf(p)))}
                              <th scope="col" class="plan">
                                <span class="flex items-start gap-1">
                                  <span class="line-clamp-2 flex-1 font-extrabold" title={p.name}>{p.name}</span>
                                  <Button size="icon-xs" variant="ghost" aria-label="Remove {p.name}" onclick={() => (chosen = removePlan(chosen, keyOf(p)))}><X /></Button>
                                </span>
                                <span class="text-muted-foreground block text-xs font-normal">{p.carrier} · {keyText(keyOf(p))}</span>
                                {#if p.snp_type}<span class="mt-1 block"><Chip tone="info"><span title={snpName(p.snp_type)}>{p.snp_type}</span></Chip></span>{/if}
                                <Button size="sm" class="mt-2" aria-label={person ? `Choose ${p.name} for ${person.name}` : undefined} disabled={!settled} onclick={() => choose(keyOf(p))}>Choose</Button>
                              </th>
                            {/each}
                            {#if ghost}<td class="ghost-head"><span>Add another plan to compare</span></td>{/if}
                          </tr>
                        </thead>
                        {#if groups.length === 0}
                          <tbody><tr><td class="all-same" colspan={g.plans.length + (ghost ? 2 : 1)}>Every row is the same for these plans.</td></tr></tbody>
                        {/if}
                        {#each groups as group (group.key)}
                          <tbody>
                            <tr class="band"><th scope="colgroup" colspan={g.plans.length + (ghost ? 2 : 1)}><span>{group.label}</span></th></tr>
                            {#each group.rows as r (r.figure)}
                              <tr class:differs={g.plans.length > 1 && !r.same} class:same={g.plans.length > 1 && r.same}>
                                <th scope="row">{r.label}</th>
                                {#each r.cells as c, i (i)}
                                  {@const note = c.kind === "unknown" ? cellNote(c) : sourceText(c)}
                                  <td title={cellNote(c)} class:unknown={c.kind === "unknown"} class:lowest={r.lowest.includes(i)}>
                                    {shown(c)}
                                    {#if r.lowest.includes(i)}<span class="low">Lowest</span>{/if}
                                    {#if sources}<span class="src">{note}</span>{/if}
                                  </td>
                                {/each}
                                {#if ghost}<td class="ghost"></td>{/if}
                              </tr>
                            {/each}
                          </tbody>
                        {/each}
                      </table>
                    </div>
                    </div>
                  {:else}
                    <div class="blank busy mt-3" aria-busy="true">
                      <div class="ghosts" aria-hidden="true"><i></i><i></i><i></i></div>
                    </div>
                  {/if}
                {/snippet}
              </Section>
            {/if}
          </section>
        </div>
      </div>
    {/if}
  {/snippet}
</Section>

<Ask bind:open={replacing} title="Replace which plan?" detail="You can compare {MOST} plans at a time. Pick one to swap out." action="Replace" disabled={!replaced} onconfirm={replace}>
  <ul class="grid gap-2">
    <!-- From the picked plans, so a grid that is still loading can't leave one out. -->
    {#each chosen as k (keyText(k))}
      {@const g = grid.data?.grid}
      {@const i = g ? g.plans.findIndex((p) => keyText(keyOf(p)) === keyText(k)) : -1}
      {@const premium = g && i >= 0 ? premiumOf(g, i) : null}
      <li>
        <label class="flex items-center gap-2">
          <input type="radio" name="replaced" value={keyText(k)} bind:group={replaced} />
          <span class="flex-1">{nameOf(k)}</span>
          {#if premium}<span class="text-muted-foreground text-sm tabular-nums" title={cellNote(premium)}>{shown(premium)}</span>{/if}
        </label>
      </li>
    {/each}
  </ul>
</Ask>

<Ask bind:open={asking} title="Who is this policy for?" detail="Nura saves the comparison to their timeline, adds the plan to your catalog if needed, and opens a new policy with it." action="Choose" disabled={!who || !settled} onconfirm={() => (target ? finish(target, who) : false)}>
  <label class="grid gap-1.5 font-semibold">Customer
    <Pick bind:value={who} options={[["", "Choose a customer"], ...(people.data ?? []).map((p) => [p.id, p.name] as const)]} />
  </label>
</Ask>

<style>
  /* Phones: every picker takes the full row, so they line up. */
  @container page (width < 500px) { .context > :global(label), .context > :global(div) { width: 100%; } }
  .old { color: var(--warn); }

  /* The picker and the comparison: side by side when there is room, one at a time when there isn't. */
  .compare { container: compare / inline-size; }
  .work { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; align-items: start; }
  .switch { justify-self: start; }
  .pane { min-width: 0; }
  @container compare (width >= 65rem) {
    .work { grid-template-columns: minmax(300px, 380px) minmax(0, 1fr); }
    .switch, .tray { display: none; }
    /* The list scrolls with the page. The comparison pins once the header has scrolled away, and fits the window. */
    .matrix { position: sticky; top: 16px; display: flex; flex-direction: column; max-height: calc(100dvh - 32px); overflow: hidden; }
    .picker .fields { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .picker .fields > .wide { grid-column: 1 / -1; }
    .matrix .edge { flex: 1 1 auto; min-height: 0; }
    .matrix .frame { flex: 1 1 auto; min-height: 0; max-height: none; }
  }
  @container compare (width < 65rem) {
    .work[data-active="plans"] .matrix, .work[data-active="compare"] .picker { display: none; }
  }

  /* Filters */
  .fields { display: grid; grid-template-columns: repeat(auto-fill, minmax(10rem, 1fr)); gap: 12px; }
  .more summary { cursor: pointer; width: fit-content; }
  .more .count { display: inline-grid; place-items: center; min-width: 1.4rem; height: 1.4rem; margin-left: 6px; padding: 0 6px; border-radius: 99px; background: var(--section-soft); font-size: 12px; font-weight: 800; }

  /* The list */
  .rows { container: rows / inline-size; display: grid; gap: 2px; transition: opacity 0.2s; }
  .rows.stale, .busy { opacity: 0.6; }
  /* The name gets the whole width. Its figures sit on a line below it, or beside it when the list is wide. */
  .row { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 4px 10px; align-items: start; padding: 10px 12px; border-radius: 1rem; cursor: pointer; }
  .row b { text-wrap: balance; }
  @media (hover: hover) { .row:hover { background: color-mix(in srgb, var(--section-soft) 50%, transparent); } }
  .row.picked { background: var(--section-soft); }
  .row:has(.tick:disabled) { cursor: default; }
  /* Three small figures under the name, each with its label above it. */
  .figs { grid-column: 2; display: grid; grid-template-columns: repeat(3, auto); justify-content: start; gap: 0 18px; margin-top: 4px; font-size: 0.875rem; font-weight: 700; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .figs .lbl { display: block; }
  @container rows (width >= 36rem) {
    .row { grid-template-columns: auto minmax(0, 1fr) auto; }
    .figs { grid-column: auto; grid-template-columns: auto; justify-items: end; margin-top: 0; }
    .figs .lbl { display: inline; }
  }
  .figs .lbl { color: var(--muted-foreground); font-weight: 500; font-size: 0.75rem; }
  .figs .unknown { color: var(--muted-foreground); font-weight: 500; }

  /* Plans picked in the stacked layout stay in reach at the bottom. */
  .tray { position: sticky; bottom: 0; z-index: 2; display: flex; align-items: center; gap: 10px; margin-top: 12px; padding: 8px 8px 8px 12px; border-radius: 99px; background: var(--card); box-shadow: var(--shadow-float); }
  .picked-chip { display: inline-flex; align-items: center; gap: 2px; max-width: 14rem; padding: 2px 4px 2px 10px; border-radius: 99px; background: var(--section-soft); font-size: 12.5px; font-weight: 700; }
  .drop { display: grid; place-items: center; width: 22px; height: 22px; flex: none; border-radius: 99px; color: var(--muted-foreground); }
  @media (hover: hover) { .drop:hover { background: var(--card); color: var(--foreground); } }

  /* Empty matrix */
  .blank { display: grid; }
  .blank > * { grid-area: 1 / 1; }
  .ghosts { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; height: 14rem; }
  .ghosts i { border: 2px dashed color-mix(in srgb, var(--muted-foreground) 30%, transparent); border-radius: 1.2rem; }
  .prompt { place-self: center; padding: 8px 16px; border-radius: 99px; background: var(--card); color: var(--muted-foreground); font-weight: 600; text-align: center; }

  /* The comparison table */
  .edge { position: relative; min-height: 0; display: flex; flex-direction: column; }
  .edge.more::after { content: ""; position: absolute; inset: 0 12px 12px auto; width: 44px; border-radius: 0 1rem 1rem 0; background: linear-gradient(to right, transparent, var(--card)); pointer-events: none; }
  /* Keyboard focus scrolls clear of the sticky label column. */
  .frame { scroll-padding-inline-start: 10rem; overflow: auto; max-height: calc(100dvh - 220px); border-radius: 1rem; transition: opacity 0.2s; }
  /* Plan columns share the room: at least 11rem each, at most 18rem, scrolling sideways when there is less. */
  table { table-layout: fixed; width: max(calc(10rem + var(--n) * 11rem), min(100%, calc(10rem + var(--n) * 18rem))); border-collapse: separate; border-spacing: 0; font-size: 0.875rem; }
  .label-col { width: 10rem; }
  th, td { padding: 10px 12px; border-top: 1px solid var(--secondary); text-align: left; vertical-align: top; font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
  thead th, thead td { position: sticky; top: 0; z-index: 2; background: var(--card); border-top: 0; }
  thead .corner { left: 0; z-index: 3; }
  th[scope="row"] { position: sticky; left: 0; z-index: 1; background: var(--card); font-weight: 400; }
  .band th { padding-top: 8px; padding-bottom: 8px; background: var(--section-soft); font-weight: 800; }
  .band span { position: sticky; left: 12px; }
  tr.differs th[scope="row"] { box-shadow: inset 3px 0 0 var(--section); }
  tr.same :is(th, td), td.unknown { color: var(--muted-foreground); }
  td.lowest { background: color-mix(in srgb, var(--good) 12%, var(--card)); }
  .low { display: block; font-size: 0.75rem; font-weight: 700; color: var(--good); }
  .src { display: block; margin-top: 2px; font-size: 0.75rem; color: var(--muted-foreground); }
  .ghost-head span { display: grid; place-items: center; min-height: 6rem; padding: 8px; border: 2px dashed color-mix(in srgb, var(--muted-foreground) 30%, transparent); border-radius: 1rem; color: var(--muted-foreground); font-weight: 600; text-align: center; }
  td.ghost { border-left: 2px dashed color-mix(in srgb, var(--muted-foreground) 20%, transparent); }
  .all-same { color: var(--muted-foreground); text-align: center; padding: 24px 12px; }

  /* Phones: one plan fills the room beside a narrow label column, and a swipe moves to the next plan. */
  .pager { display: none; }
  @container compare (width < 500px) {
    .pager { display: flex; align-items: center; gap: 10px; }
    .dot { width: 9px; height: 9px; border-radius: var(--pebble-1); background: color-mix(in srgb, var(--muted-foreground) 35%, transparent); transition: background-color 0.2s, scale 0.3s var(--ease-blubber); }
    .dot:nth-child(2n) { border-radius: var(--pebble-3); }
    .dot[aria-current] { background: var(--section); scale: 1.3; }
    .edge { container: matrix / inline-size; }
    /* The dots say what is to the right, so the fade would only hide part of the plan in view. */
    .edge.more::after { display: none; }
    .frame { scroll-snap-type: x mandatory; scroll-padding-inline-start: 6.5rem; overscroll-behavior-x: contain; }
    .label-col { width: 6.5rem; }
    .plan-col { width: calc(100cqw - 6.5rem); }
    table { width: calc(6.5rem + var(--n) * (100cqw - 6.5rem)); }
    thead :is(th.plan, td.ghost-head) { scroll-snap-align: start; }
    th, td { padding: 10px; }
    .band span { left: 10px; }
  }
</style>
