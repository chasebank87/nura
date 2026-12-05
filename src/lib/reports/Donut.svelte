<script lang="ts">
  import { href, percent, show, type Figure, type Request } from "./api";
  // Colors follow each group's place in the whole book. Groups after the fifth share one quiet color.
  let { figures, total, request, name }: { figures: Figure[]; total: number; request: Request; name: string } = $props();
  const COLORS = 5;
  const ROUND = 2 * Math.PI * 48;
  const color = (f: Figure) => (f.slot !== null && f.slot < COLORS ? `var(--mix-${f.slot})` : "var(--mix-rest)");
  const ordered = $derived([...figures].sort((a, b) => (a.slot ?? 0) - (b.slot ?? 0)));
  const arcs = $derived.by(() => {
    let from = 0;
    return ordered.map((f) => {
      const size = total ? (ROUND * (f.value ?? 0)) / total : 0;
      const arc = { f, size, turn: (360 * from) / ROUND - 90 };
      from += size;
      return arc;
    });
  });
</script>

<div class="mix">
  <svg width="170" height="170" viewBox="0 0 120 120" aria-label="{name}, {total} policies. The list has the same values">
    {#each arcs as { f, size, turn } (f.key)}
      <a href={href(request, f)} aria-label="{f.label}: {show(f)}, {percent(f.percent)}. Open the list">
        <circle cx="60" cy="60" r="48" stroke={color(f)} stroke-dasharray="{Math.max(1, size - (arcs.length > 1 ? 2.5 : 0))} {ROUND}" style:--size={size} transform="rotate({turn} 60 60)"><title>{f.label}: {show(f)}, {percent(f.percent)}</title></circle>
      </a>
    {/each}
    <text x="60" y="64" font-size="26" font-weight="800">{total.toLocaleString()}</text>
    <text x="60" y="78" font-size="10">policies</text>
  </svg>
  <ul>
    {#each figures as f (f.key)}
      <li>
        <a class="flex items-baseline gap-2 hover:underline" href={href(request, f)}><span class="flex-1 break-words">{f.label}</span><b>{show(f)}</b><span class="text-muted-foreground text-sm">{percent(f.percent)}</span></a>
        <div class="bar" aria-hidden="true"><i style:width="{(f.percent ?? 0) / 10}%" style:background={color(f)}></i></div>
      </li>
    {/each}
  </ul>
</div>

<style>
  .mix { --mix-0: #5a52b5; --mix-1: #008a6a; --mix-2: #c25a12; --mix-3: #2f7fd6; --mix-4: #c23b8b; --mix-rest: #83789a; display: grid; justify-items: center; gap: 16px; }
  @media (prefers-color-scheme: dark) { .mix { --mix-0: #9a8cf0; --mix-1: #00a99c; --mix-2: #d97b45; --mix-3: #4f8de0; --mix-4: #d768ad; --mix-rest: #8b91ad; } }
  circle { fill: none; stroke-width: 16; animation: turn 0.5s ease-out backwards; transition: stroke-width 0.2s; }
  a:focus-visible circle { stroke-width: 21; }
  @media (hover: hover) { a:hover circle { stroke-width: 21; } }
  svg a:focus-visible { outline: 3px solid var(--ring); outline-offset: 2px; border-radius: 20px; }
  text { text-anchor: middle; fill: var(--foreground); }
  ul { display: grid; gap: 10px; width: 100%; }
  .bar { height: 10px; margin-top: 3px; border-radius: 99px; background: var(--secondary); overflow: hidden; }
  .bar i { display: block; height: 100%; border-radius: 99px; }
  @keyframes turn { from { stroke-dashoffset: var(--size); } }
  @media (prefers-reduced-motion: reduce) { circle { animation: none; transition: none; } }
</style>
