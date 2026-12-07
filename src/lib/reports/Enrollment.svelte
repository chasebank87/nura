<script lang="ts">
  import Empty from "$lib/app/Empty.svelte";
  import { day } from "$lib/app/format";
  import type { Figure, Request } from "./api";
  import Counts from "./Counts.svelte";
  import FigureCard from "./FigureCard.svelte";
  import Table from "./Table.svelte";
  import { isOpen, seasonHref, seasonName, type Season } from "./seasons";
  // One AEP or OEP: what sold, where it stands, and every other year beside it.
  let { figures, request, today, ondetails }: { figures: Figure[]; request: Request; today: string; ondetails: (f: Figure) => void } = $props();

  const season = $derived(request.report as Season);
  const name = $derived(seasonName(season));
  const year = $derived(Number(request.from.slice(0, 4)));
  const open = $derived(isOpen(season, year, today));
  const of = (section: string) => figures.filter((f) => f.section === section);
  const sold = $derived(figures.find((f) => f.key === "sold"));
  const nothing = $derived(sold?.value === 0 && !sold.left_out.length);
  const years = $derived(of("Every year").filter((f) => f.measure === "sold"));
  const weeks = $derived(of("Week by week"));
  const marks: Record<string, string> = { pending: "var(--warn)", scheduled: "var(--info)", in_force: "var(--good)", cancelled: "var(--muted-foreground)", ended: "var(--muted-foreground)" };
</script>

<nav class="flex flex-wrap gap-1.5" aria-label="{name} years">
  {#each years as f (f.group)}
    {@const y = Number(f.group)}
    <a class="pill" href={seasonHref(season, y)} aria-current={y === year ? "page" : undefined}>{name} {y}{isOpen(season, y, today) ? ", open" : ""}</a>
  {/each}
</nav>

{#if open}
  <p class="note">{name} {year} is open until {day(request.to, "long")}. {season === "aep" ? `Its policies start ${day(`${year + 1}-01-01`, "long")}, so none is in force yet.` : "Policies count by their sale date, whatever their effective date."}</p>
{/if}

{#if nothing}
  <section class="card">
    <Empty title="No policies sold in {name} {year}{open ? ' yet' : ''}" detail={season === "aep" ? "A policy counts here when it was sold October 15 to December 7 and starts January 1." : "A policy counts here when it was sold January 1 to March 31."} />
  </section>
{:else}
  <h2 class="sr-only">Sales</h2>
  <div class="figures">{#each of("Sales") as figure (figure.key)}<FigureCard {figure} {request} {ondetails} />{/each}</div>

  <Counts id="standing" title="Where they stand today" detail="{day(today, 'long')}. Pending is sold but not yet marked approved. Scheduled is approved and starts later. In force is covered today, whatever the status." figures={of("Where they stand today")} {request} colors={marks} {ondetails} />

  {#if weeks.length}
    <section class="card">
      <h2>Week by week</h2>
      <p class="text-muted-foreground mb-2 text-sm">Policies sold each week{weeks.some((f) => f.measure === "week_then") ? `, beside the same week of ${name} ${year - 1}` : ""}.</p>
      <Table figures={weeks} {request} heading="Week" name="Policies sold each week" columns={{ week_now: `${name} ${year}`, week_then: `${name} ${year - 1}` }} />
    </section>
  {/if}

  {#if of("By carrier").length}
    <div class="split">
      <section class="card"><h2 class="mb-2">By carrier</h2><Table figures={of("By carrier")} {request} heading="Carrier" name="{name} {year} by carrier" /></section>
      <section class="card"><h2 class="mb-2">By plan type</h2><Table figures={of("By plan type")} {request} heading="Plan type" name="{name} {year} by plan type" /></section>
    </div>
  {/if}
{/if}

<section class="card">
  <h2>Every {name}</h2>
  <p class="text-muted-foreground mb-2 text-sm">Each year in full, or up to today for one still open.</p>
  <Table figures={of("Every year")} {request} heading="Year" name="Every {name}" />
</section>

<style>
  .figures { display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 14px; }
</style>
