<script lang="ts">
  import { page } from "$app/state";
  import { toast } from "svelte-sonner";
  import { asError, changed, explain } from "$lib/app/call";
  import { here } from "$lib/app/device";
  import Empty from "$lib/app/Empty.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Label } from "$lib/components/ui/label";
  import { Switch } from "$lib/components/ui/switch";
  import { insights, type Chart, type Kind, type Week } from "$lib/insights/api";
  import { EMPTY, href, narratedHref, ranked, weekName, type Ranked } from "$lib/insights/card";
  import Narrated from "$lib/insights/Narrated.svelte";
  import SavedInsight from "$lib/insights/SavedInsight.svelte";

  const data = new Loaded(insights.get);
  let busy = $state(false);

  // The finding whose list is open, from the Today card or a button here.
  const open = $derived({ week: page.url.searchParams.get("week") ?? "", finding: page.url.searchParams.get("finding") ?? "" });
  const list = $derived(open.week && open.finding ? insights.members(open.week, open.finding) : null);

  const paths: Record<Kind, string> = { customer: "/customers/", policy: "/policies/", task: "/tasks/", event: "/events/" };

  async function turn(on: boolean) {
    busy = true;
    try {
      await insights.set(on);
      changed.dispatchEvent(new Event("change"));
    } catch (error) {
      toast.error(explain(asError(error)));
    } finally {
      busy = false;
    }
  }

  const charts = (weeks: Week[]) => weeks.flatMap((w) => w.findings.filter((f) => f.chart).map((f) => ({ week: w.week, id: f.id, chart: f.chart as Chart })));
</script>

<Hero title="Insights" detail="What stood out in your book this week. Nura works these out on {here} and sends nothing." mood="think" />

<Section from={data}>
  {#snippet children(d)}
    <section class="card line">
      <div class="min-w-52 flex-1"><Label for="insights-on">Weekly insights</Label><p class="text-muted-foreground text-sm">Shows Nura's week here and on Today, on every device that holds this vault.</p></div>
      <Switch id="insights-on" checked={d.on} disabled={busy} onCheckedChange={(on) => void turn(on)} />
    </section>

    {#if d.on}
      <section class="card" aria-labelledby="this-week">
        <h2 id="this-week" class="mb-3">This week</h2>
        {#if !d.current || d.current.findings.length === 0}
          <p class="text-muted-foreground">{EMPTY}</p>
        {:else}
          {@const current = d.current}
          <ul class="grid gap-2">
            {#each ranked(current) as r (r.finding.id)}{@render finding(current.week, r)}{/each}
          </ul>
        {/if}
      </section>
    {:else}
      <section class="card"><Empty mood="sleep" title="Insights are off" detail="Turn them on to see what stood out in your book each week." /></section>
    {/if}

    {#if d.earlier.length}
      <section class="card" aria-labelledby="earlier">
        <h2 id="earlier" class="mb-3">Earlier weeks</h2>
        <div class="grid gap-2">
          {#each d.earlier as w (w.week)}
            <details class="week">
              <summary>{weekName(w.week)}</summary>
              {#if w.findings.length === 0}<p class="mt-2 text-muted-foreground">{EMPTY}</p>{:else}
                <ul class="mt-2 grid gap-2">{#each ranked(w) as r (r.finding.id)}{@render finding(w.week, r)}{/each}</ul>
              {/if}
            </details>
          {/each}
        </div>
      </section>
    {/if}

    <section class="card" aria-labelledby="saved">
      <h2 id="saved" class="mb-3">Saved insights</h2>
      <div class="grid gap-2">
      {#each d.saved as s (s.id)}
        <SavedInsight saved={s} />
      {:else}
        <p class="text-muted-foreground">No saved insights yet.</p>
      {/each}
      </div>
    </section>

    {@const library = charts([...(d.on && d.current ? [d.current] : []), ...d.earlier])}
    {#if library.length}
      <section class="card" aria-labelledby="charts">
        <h2 id="charts" class="mb-3">Charts</h2>
        <div class="library">{#each library as c (c.week + c.id)}{@render chart(c.chart, weekName(c.week))}{/each}</div>
      </section>
    {/if}
  {/snippet}
</Section>

{#snippet finding(week: string, r: Ranked)}
  {@const f = r.finding}
  {@const n = r.narrated}
  {@const opened = open.week === week && open.finding === f.id}
  {@const to = narratedHref(week, r)}
  <li class="item" id="finding-{f.id}">
    {#if n}
      <p class="font-semibold"><Narrated spans={n.headline} /></p>
      <p class="text-muted-foreground text-sm"><Narrated spans={n.why} /></p>
    {:else}
      <p>{f.text}</p>
    {/if}
    <div class="flex flex-wrap gap-2">
      {#if n}
        {#if n.button && to && n.action === "compare_plans"}
          <Button size="sm" variant="secondary" href={to}>{n.button}</Button>
        {:else if n.button && to}
          <Button size="sm" variant="secondary" href={opened ? "/insights" : to} aria-expanded={opened}>{opened ? "Hide the list" : n.button}</Button>
        {/if}
      {:else if f.actions[0] === "compare_plans" && f.link}
        <Button size="sm" variant="secondary" href={f.link}>{f.button}</Button>
      {:else if f.set}
        <Button size="sm" variant="secondary" href={opened ? "/insights" : href(week, f)} aria-expanded={opened}>{opened ? "Hide the list" : f.button}</Button>
      {/if}
    </div>
    {#if opened && list}
      {#await list}
        <p class="text-muted-foreground text-sm" role="status">Loading the list</p>
      {:then found}
        {#if found.members.length === 0}<p class="text-muted-foreground text-sm">These records are no longer in your vault.</p>{:else}
          <ul class="members">{#each found.members as m (m.id)}<li><a class="underline" href="{paths[found.kind]}{m.id}">{m.label}</a></li>{/each}</ul>
        {/if}
      {:catch error}
        <p class="text-sm" role="alert">Couldn't open this list. {explain(asError(error))}</p>
      {/await}
    {/if}
  </li>
{/snippet}

{#snippet chart(c: Chart, when: string)}
  {@const top = Math.max(1, ...c.bars.map((b) => b.value))}
  <figure class="chart">
    <figcaption><b>{c.title}</b> <span class="text-muted-foreground text-sm">{when}</span></figcaption>
    <table>
      <thead class="sr-only"><tr><th scope="col">Group</th><th scope="col">Count</th></tr></thead>
      <tbody>
        {#each c.bars as b (b.label)}
          <tr><th scope="row">{b.label}</th><td><span class="bar" style:width="{(b.value / top) * 100}%" aria-hidden="true"></span><span class="value">{b.value.toLocaleString()}</span></td></tr>
        {/each}
      </tbody>
    </table>
  </figure>
{/snippet}

<style>
  .line { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; }
  .item { display: grid; justify-items: start; gap: 8px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
  .week summary { cursor: pointer; font-weight: 600; padding: 6px 0; }
  .members { display: grid; gap: 4px; padding-left: 4px; }
  .library { display: grid; gap: 14px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 300px), 1fr)); }
  .chart { display: grid; gap: 8px; min-width: 0; }
  .chart table { width: 100%; border-collapse: collapse; }
  .chart th { text-align: left; font-weight: 500; padding: 4px 8px 4px 0; width: 45%; overflow-wrap: anywhere; }
  .chart td { position: relative; padding: 4px 0; }
  .bar { display: inline-block; height: 12px; min-width: 2px; margin-right: 6px; border-radius: 6px; background: var(--section); vertical-align: middle; max-width: calc(100% - 4em); }
  .value { font-variant-numeric: tabular-nums; }
</style>
