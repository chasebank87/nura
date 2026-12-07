<script lang="ts">
  import Empty from "$lib/app/Empty.svelte";
  import { day, plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { href, period, percent, reports, standings, type Figure, type Request } from "./api";
  import Counts from "./Counts.svelte";
  import Donut from "./Donut.svelte";
  import Enrollment from "./Enrollment.svelte";
  import FigureCard from "./FigureCard.svelte";
  import FigureDetails from "./FigureDetails.svelte";
  import LeftOut from "./LeftOut.svelte";
  import LineChart from "./LineChart.svelte";
  import RingChart from "./RingChart.svelte";
  import River from "./River.svelte";
  import { isSeason } from "./seasons";
  import Table from "./Table.svelte";
  // One report. The page makes a new one when the request changes.
  let { request }: { request: Request } = $props();

  // svelte-ignore state_referenced_locally
  const mine = request;
  const report = new Loaded(() => reports.run(mine));
  // The overview adds the two charts people look at first.
  const trends: Request = { ...mine, report: "trends" };
  const mix: Request = { ...mine, report: "mix" };
  const more = mine.report === "overview" ? { trends: new Loaded(() => reports.run(trends)), mix: new Loaded(() => reports.run(mix)) } : null;

  let details = $state<Figure>();
  let owner = $state<Request>(mine);
  let measure = $state("in_force");
  const measures: [string, string][] = [["in_force", "Policies in force"], ["started", "Started"], ["ended", "Ended"], ["commission", "Expected commission"], ["residual", "Expected residual"]];
  const open = (f: Figure, from: Request = mine) => { owner = from; details = f; };
  const pick = (all: Figure[], key: string) => all.find((f) => f.key === key);
  const people: Record<string, string> = { lead: "var(--section)", prospect: "var(--info)", client: "var(--good)", inactive: "var(--muted-foreground)" };
  const standing = standings.find(([key]) => key === (mine.status ?? "in_force"))?.[1].toLowerCase();
</script>

{#snippet how(f: Figure, from: Request = mine)}<button type="button" class="pill bg-secondary!" onclick={() => open(f, from)} aria-label="How {f.label} is calculated">How it's calculated</button>{/snippet}

{#snippet mixed(figures: Figure[], from: Request)}
  {@const total = pick(figures, "total")}
  {#if total}
    <div class="mb-3 flex flex-wrap items-center gap-2"><div class="flex-1"><h2>Plan mix</h2><p class="text-muted-foreground text-sm">{from.status && from.status !== "in_force" ? `Policies ${standing}` : "Policies in force"}, {period(total)}</p></div>{@render how(total, from)}</div>
    {#if figures.length === 1}<p class="text-muted-foreground">No policies match.</p>
    {:else}<Donut figures={figures.slice(1)} total={total.value ?? 0} request={from} name="Plan mix" />{/if}
    <div class="mt-3"><LeftOut figure={total} request={from} /></div>
  {/if}
{/snippet}

<Section from={report}>
  {#snippet children(r)}
    {#if mine.report === "overview"}
      <h2 class="sr-only">Policies and money</h2>
      <div class="figures">{#each r.figures.filter((f) => f.section === "Policies and money") as figure (figure.key)}<FigureCard {figure} request={mine} ondetails={open} />{/each}</div>
      <section aria-labelledby="not-started" class="grid gap-3">
        <div><h2 id="not-started">Not started yet</h2><p class="text-muted-foreground text-sm">Pending is sold but not yet marked approved. Scheduled is approved and starts on a later date. Neither is in force, so neither is in the figures above.</p></div>
        <div class="figures">{#each r.figures.filter((f) => f.section === "Not started yet") as figure (figure.key)}<FigureCard {figure} request={mine} ondetails={open} />{/each}</div>
      </section>
      <Counts id="by-status" title="Customers by status" detail="Today" figures={r.figures.filter((f) => f.section === "Customers by status")} request={mine} colors={people} ondetails={open} />
      {@const unsure = pick(r.figures, "uncovered_clients")}
      {#if unsure?.value}
        <p class="note flex flex-wrap items-center gap-x-3 gap-y-1">
          <span class="flex-1"><a class="font-semibold underline" href={href(mine, unsure)}>{plural(unsure.value, "Client has", "Clients have")} no policy in force</a>. Their status was set by hand or came from an import, so check it on each customer page.</span>
          {@render how(unsure)}
        </p>
      {/if}
      {#if r.figures.every((f) => !f.change)}<p class="note">No comparison with the same days a year earlier, because no dated policy had started by then.</p>{/if}
      {#if more}
        <div class="split">
          <Section from={more.trends}>
            {#snippet children(t)}
              {@const points = t.figures.filter((f) => f.measure === "in_force")}
              <section class="card" aria-label="Policies in force">
                <h2>Policies in force</h2><p class="text-muted-foreground text-sm">First of each month</p>
                <LineChart {points} name="Policies in force" request={trends} ondetails={(f) => open(f, trends)} />
                <details class="mt-3"><summary>Show as a table</summary><Table figures={points} request={trends} heading="Month" name="Policies in force by month" /></details>
              </section>
            {/snippet}
          </Section>
          <Section from={more.mix}>{#snippet children(m)}<section class="card" aria-label="Plan mix">{@render mixed(m.figures, mix)}</section>{/snippet}</Section>
        </div>
      {/if}
    {:else if mine.report === "trends"}
      {@const points = r.figures.filter((f) => f.measure === measure)}
      <section class="card" aria-label="Monthly trends">
        <div class="flex flex-wrap gap-1.5" role="group" aria-label="Measure">{#each measures as [key, label] (key)}<button type="button" class="pill" aria-pressed={measure === key} onclick={() => (measure = key)}>{label}</button>{/each}</div>
        {#if measure === "in_force"}<p class="text-muted-foreground mt-2 text-sm">First of each month</p>{/if}
        <LineChart {points} name={measures.find(([key]) => key === measure)![1]} request={mine} ondetails={open} />
      </section>
      <section class="card"><h2 class="mb-2">Every month</h2><Table figures={r.figures} request={mine} heading="Month" name="Monthly trends" /></section>
    {:else if mine.report === "mix"}
      <section class="card" aria-label="Plan mix">{@render mixed(r.figures, mine)}</section>
      <section class="card"><h2 class="mb-2">As a table</h2><Table figures={r.figures.slice(1)} request={mine} heading="Group" name="Plan mix" /></section>
    {:else if mine.report === "funnel"}
      {@const steps = ["lead", "prospect", "client"].map((s) => pick(r.figures, `entered:${s}`)).filter((f) => !!f)}
      <section class="card" aria-label="Status funnel">
        <h2>People who entered each status</h2><p class="text-muted-foreground mb-4 text-sm">{period(steps[0])}. Each band is its own count.</p>
        <River {steps} request={mine} />
        <Table figures={r.figures.filter((f) => f.measure === "entered").map((f) => ({ ...f, group: "" }))} request={mine} heading="Status" name="Entered each status" />
      </section>
      <div class="figures">{#each r.figures as figure (figure.key)}<FigureCard {figure} request={mine} ondetails={open} />{/each}</div>
    {:else if mine.report === "retention"}
      <div class="two gap-3.5!">
        {#each r.figures as f, i (f.key)}
          <section class="card" aria-label={f.label}>
            <div class="flex items-center gap-4">
              <RingChart figure={f} color={i ? "var(--good)" : "var(--section)"} />
              <div class="grid gap-1">
                <h2>{f.label}</h2>
                <p class="text-muted-foreground text-sm">{i ? "Any policy on both days" : "Same policy on both days"}. {day(f.from)} and {day(f.to)}.</p>
                {#if f.value === null}<p class="font-semibold">Not available. Nobody was in force on the first day.</p>
                {:else}<p><a class="text-2xl font-extrabold hover:underline" href={href(mine, f)} aria-label="{f.label}: {percent(f.percent)}. Open the list">{percent(f.percent)}</a></p>{/if}
                <LeftOut figure={f} request={mine} />
                <div>{@render how(f)}</div>
              </div>
            </div>
          </section>
        {/each}
      </div>
      <section class="card"><h2 class="mb-2">As a table</h2><Table figures={r.figures.map((f) => ({ ...f, measure: "kept" }))} request={mine} heading="Figure" name="Retention" /></section>
    {:else if isSeason(mine.report)}
      <Enrollment figures={r.figures} request={mine} today={r.today} ondetails={open} />
    {:else if r.figures.length === 0}
      <section class="card"><Empty title="No events in this period" detail="Choose other dates to see more." /></section>
    {:else}
      {@const all = r.figures.filter((f) => f.section === "All events")}
      {@const each = r.figures.filter((f) => f.section === "Each event")}
      <div class="figures">{#each all as figure (figure.key)}<FigureCard {figure} request={mine} ondetails={open} />{/each}</div>
      <section class="card"><h2>Each event</h2><p class="text-muted-foreground mb-2 text-sm">{plural(new Set(each.map((f) => f.group)).size, "event")}. Money counts once, under a policy's main event.</p><Table figures={each} request={mine} heading="Event" name="Event results" /></section>
      {#if each.some((f) => f.measure === "event_cost" && f.value === 0)}<p class="note">A cost ratio is not available for an event that cost $0.</p>{/if}
    {/if}
    <FigureDetails bind:figure={details} request={owner} at={r.calculated_at} />
  {/snippet}
</Section>

<style>
  .figures { display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 14px; }
  summary { cursor: pointer; font-weight: 600; }
</style>
