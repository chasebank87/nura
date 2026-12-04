<script lang="ts">
  import { addDays, clock, day, todayText } from "$lib/app/format";
  import { hours, type Listed } from "./api";
  // `month` is YYYY-MM.
  let { events, month, onmonth }: { events: Listed[]; month: string; onmonth: (month: string) => void } = $props();

  const LIMIT = 3;
  let open = $state<string | null>(null);
  const names = Array.from({ length: 7 }, (_, i) => new Date(2023, 0, 1 + i).toLocaleDateString(undefined, { weekday: "short" }));
  const parts = $derived(month.split("-").map(Number));
  const title = $derived(new Date(parts[0], parts[1] - 1, 1).toLocaleDateString(undefined, { month: "long", year: "numeric" }));
  const lead = $derived(new Date(parts[0], parts[1] - 1, 1).getDay());
  const count = $derived(Math.ceil((lead + new Date(parts[0], parts[1], 0).getDate()) / 7));
  const weeks = $derived(Array.from({ length: count }, (_, w) => Array.from({ length: 7 }, (_, d) => addDays(`${month}-01`, w * 7 + d - lead))));
  const byDay = $derived.by(() => {
    const days = new Map<string, Listed[]>();
    for (const e of events) days.set(e.date, [...(days.get(e.date) ?? []), e]);
    return days;
  });
  const clashes = $derived(events.filter((e) => e.date.startsWith(month) && e.overlaps.length > 0));
  const today = todayText();

  function step(by: number) {
    const to = new Date(parts[0], parts[1] - 1 + by, 1);
    open = null;
    onmonth(`${to.getFullYear()}-${String(to.getMonth() + 1).padStart(2, "0")}`);
  }
</script>

<div class="flex flex-wrap items-center gap-2">
  <h2 class="mr-auto" aria-live="polite">{title}</h2>
  <button type="button" class="pill" onclick={() => step(-1)}>Previous month</button>
  <button type="button" class="pill" onclick={() => { open = null; onmonth(today.slice(0, 7)); }}>This month</button>
  <button type="button" class="pill" onclick={() => step(1)}>Next month</button>
</div>

<table aria-label={title}>
  <thead><tr>{#each names as name (name)}<th scope="col">{name}</th>{/each}</tr></thead>
  <tbody>
    {#each weeks as week (week[0])}
      <tr>
        {#each week as date (date)}
          {@const here = byDay.get(date) ?? []}
          {@const shown = open === date ? here : here.slice(0, LIMIT)}
          <td class:out={!date.startsWith(month)} class:today={date === today} aria-current={date === today ? "date" : undefined}>
            <span class="number"><span class="sr-only">{day(date)}</span><span aria-hidden="true">{Number(date.slice(8))}</span>{#if date === today}<small>today</small>{/if}</span>
            {#each shown as e (e.id)}
              <a class="event" class:cancelled={e.status === "cancelled"} href="/events/{e.id}" title={e.name}>
                {e.start_time ? `${clock(e.start_time)} ` : ""}{e.name}{#if e.status === "cancelled"}, cancelled{/if}{#if e.overlaps.length}, overlaps{/if}
              </a>
            {/each}
            {#if here.length > shown.length}
              <button type="button" class="more" onclick={() => (open = date)}>{here.length - shown.length} more<span class="sr-only"> on {day(date)}</span></button>
            {/if}
          </td>
        {/each}
      </tr>
    {/each}
  </tbody>
</table>

{#if clashes.length}
  <section class="note">
    <h2>Overlapping events this month</h2>
    <ul class="mt-1 grid gap-1">
      {#each clashes as e (e.id)}<li><a class="font-bold underline" href="/events/{e.id}">{e.name}</a>, {day(e.date)}, {hours(e)}, overlaps {e.overlaps.map((o) => o.name).join(" and ")}</li>{/each}
    </ul>
  </section>
{/if}

<style>
  table { width: 100%; table-layout: fixed; border-collapse: separate; border-spacing: 6px; }
  th { font-size: 13px; color: var(--muted-foreground); }
  td { height: 92px; padding: 8px; vertical-align: top; border-radius: 22px; background: var(--card); }
  .out { background: color-mix(in srgb, var(--card) 45%, transparent); color: var(--muted-foreground); }
  .today { outline: 2px solid var(--section); }
  .number { display: flex; justify-content: space-between; font-size: 13px; font-weight: 700; }
  small { color: var(--section); }
  .event, .more { display: block; width: 100%; margin-top: 5px; padding: 3px 9px; border-radius: 99px; font-size: 12px; font-weight: 700; text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .event { background: var(--section); color: var(--primary-foreground); }
  .cancelled { background: var(--secondary); color: var(--secondary-foreground); text-decoration: line-through; }
  .more { color: var(--muted-foreground); }
</style>
