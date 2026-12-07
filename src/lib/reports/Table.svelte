<script lang="ts">
  import { href, percent, show, type Figure, type Request } from "./api";
  // The same values as a chart. Each one opens its records.
  // `columns` names a column for this table only, such as a year.
  let { figures, request, heading, name, columns = {} }: { figures: Figure[]; request: Request; heading: string; name: string; columns?: Record<string, string> } = $props();
  const named: Record<string, string> = {
    started: "Started", ended: "Ended", in_force: "In force", commission: "Expected commission", residual: "Expected residual",
    event_cost: "Cost", event_policies: "Policies", event_commission: "Expected commission", event_residual: "Expected monthly residual", event_ratio: "Commission per $1 of cost",
    sold: "Policies sold", sold_commission: "Expected commission", first_residual: "Monthly residual at start",
  };
  const titles = $derived({ ...named, ...columns });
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
          {#each measures as m (m)}{@const f = of(row, m)}<td class="num" data-label={titles[m] ?? "Count"}>{#if f}<a class="hover:underline" href={href(request, f)} aria-label="{f.label}: {show(f)}. Open the list">{show(f)}</a>{/if}</td>{/each}
          {#if share}<td class="num" data-label="Share">{percent(first.percent)}</td>{/if}
          {#if some}<td class="num" data-label="Records left out">{left(row).toLocaleString()}</td>{/if}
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
  /* Phones: each row becomes a small block, its name on top and each value under its own label. */
  @container page (width < 500px) {
    thead { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
    tbody tr { display: grid; grid-template-columns: repeat(auto-fill, minmax(6.5rem, 1fr)); gap: 6px 12px; padding: 10px 0; }
    tbody th { grid-column: 1 / -1; padding: 0; }
    tbody td.num { display: flex; flex-direction: column; justify-content: flex-end; padding: 0; text-align: left; }
    tbody td::before { content: attr(data-label); color: var(--muted-foreground); font-size: 12px; font-weight: 600; line-height: 1.25; }
  }
</style>
