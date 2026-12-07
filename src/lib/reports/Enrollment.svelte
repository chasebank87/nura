<script lang="ts">
  import Empty from "$lib/app/Empty.svelte";
  import { day } from "$lib/app/format";
  import { href, percent, type Figure, type Request } from "./api";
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
  const marks: Record<string, string> = { pending: "var(--warn)", scheduled: "var(--info)", active: "var(--good)", cancelled: "var(--muted-foreground)", ended: "var(--muted-foreground)" };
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

  <section class="card" aria-labelledby="standing">
    <div class="flex flex-wrap items-center gap-2">
      <div class="flex-1"><h2 id="standing">Where they stand today</h2><p class="text-muted-foreground text-sm">{day(today, "long")}. Scheduled policies are active and start later.</p></div>
      {#if of("Where they stand today")[0]}<button type="button" class="pill bg-secondary!" onclick={() => ondetails(of("Where they stand today")[0])}>How it's calculated</button>{/if}
    </div>
    <ul class="states">
      {#each of("Where they stand today") as f (f.key)}
        <li>
          <span class="mark" style:background={marks[f.group]} aria-hidden="true"></span>
          <a class="reach block text-2xl font-extrabold hover:underline" href={href(request, f)} aria-label="{f.label}: {f.value}. Open the list">{f.value?.toLocaleString()}</a>
          <span class="text-muted-foreground block text-sm">{f.label}, {percent(f.percent)}</span>
        </li>
      {/each}
    </ul>
  </section>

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
  .states { display: grid; grid-template-columns: repeat(auto-fill, minmax(130px, 1fr)); gap: 14px; margin-top: 10px; }
  .mark { display: block; width: 14px; height: 14px; margin-bottom: 6px; border-radius: var(--pebble-2); }
  li:nth-child(2n) > .mark { border-radius: var(--pebble-3); }
  li:nth-child(3n) > .mark { border-radius: var(--pebble-4); }
</style>
