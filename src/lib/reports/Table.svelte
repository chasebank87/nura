<script lang="ts">
  import { href, percent, show, type Figure, type Request } from "./api";
  // The same values as a chart. Each one opens its records.
  let { figures, request, heading, name }: { figures: Figure[]; request: Request; heading: string; name: string } = $props();
  const titles: Record<string, string> = {
    started: "Started", ended: "Ended", in_force: "In force", commission: "Expected commission", residual: "Expected residual",
    event_cost: "Cost", event_policies: "Policies", event_commission: "Expected commission", event_residual: "Expected monthly residual", event_ratio: "Commission per $1 of cost",
  };
  const measures = $derived([...new Set(figures.map((f) => f.measure))]);
  const rows = $derived([...new Map(figures.map((f) => [f.group || f.key, f])).entries()]);
  const of = (row: string, measure: string) => figures.find((f) => (f.group || f.key) === row && f.measure === measure);
  const share = $derived(figures.some((f) => f.base));
  const left = (row: string) => new Set(figures.filter((f) => (f.group || f.key) === row).flatMap((f) => f.left_out.flatMap((l) => l.ids))).size;
  const some = $derived(rows.some(([row]) => left(row) > 0));
</script>

<div class="overflow-x-auto">
  <table>
    <caption class="sr-only">{name}</caption>
    <thead><tr><th scope="col">{heading}</th>{#each measures as m (m)}<th scope="col" class="num">{titles[m] ?? "Count"}</th>{/each}{#if share}<th scope="col" class="num">Share</th>{/if}{#if some}<th scope="col" class="num">Records left out</th>{/if}</tr></thead>
    <tbody>
      {#each rows as [row, first] (row)}
        <tr>
          <th scope="row">{first.group ? first.group_label : first.label}</th>
          {#each measures as m (m)}{@const f = of(row, m)}<td class="num">{#if f}<a class="hover:underline" href={href(request, f)} aria-label="{f.label}: {show(f)}. Open the list">{show(f)}</a>{/if}</td>{/each}
          {#if share}<td class="num">{percent(first.percent)}</td>{/if}
          {#if some}<td class="num">{left(row).toLocaleString()}</td>{/if}
        </tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  table { width: 100%; border-collapse: collapse; }
  th, td { padding: 9px 8px; text-align: left; }
  thead th { font-size: 13px; color: var(--muted-foreground); }
  tbody tr { border-top: 1px solid var(--secondary); }
  .num { text-align: right; font-variant-numeric: tabular-nums; }
</style>
