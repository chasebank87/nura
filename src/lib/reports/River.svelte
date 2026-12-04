<script lang="ts">
  import { href, records, type Figure, type Request } from "./api";
  // Entries to each status. The bands are separate counts, so a later one can be wider than an earlier one.
  let { steps, request }: { steps: Figure[]; request: Request } = $props();
  const MID = 110, MAX = 91;
  const most = $derived(Math.max(1, ...steps.map((s) => s.value ?? 0)));
  const half = (i: number) => Math.max(4, (MAX * (steps[i].value ?? 0)) / most);
  const colors = ["var(--info)", "var(--section)", "var(--good)"];
  const bands = $derived(steps.map((s, i) => {
    const [x0, x1] = [12 + i * 192, 12 + (i + 1) * 192];
    const [a, b] = [half(i), i + 1 < steps.length ? half(i + 1) : half(i) * 0.82];
    const m = (x0 + x1) / 2;
    const first = i === 0 ? `M${x0} ${MID - a + 8}Q${x0} ${MID - a} ${x0 + 10} ${MID - a}` : `M${x0} ${MID - a}`;
    const last = i === 0 ? `Q${x0} ${MID + a} ${x0} ${MID + a - 8}Z` : "Z";
    const d = `${first}C${m} ${MID - a} ${m} ${MID - b} ${x1} ${MID - b}V${MID + b}C${m} ${MID + b} ${m} ${MID + a} ${x0 + (i === 0 ? 10 : 0)} ${MID + a}${last}`;
    return { s, i, d, x: m, inside: Math.min(a, b) > 34, up: MID - Math.max(a, b) - 10 };
  }));
</script>

<svg class="river" viewBox="0 0 600 220" width="100%" aria-label="Customers who entered each status. The table has the same values">
  {#each bands as { s, i, d, x, inside, up } (s.key)}
    <a href={href(request, s)} aria-label="{s.label}: {records('customer', s.value ?? 0)}. Open the list">
      <path {d} fill={colors[i]} /><title>{s.label}: {s.value}</title>
      <text class:inside {x} y={inside ? MID - 12 : up - 14} font-size="26">{s.value?.toLocaleString()}</text>
      <text class:inside {x} y={inside ? MID + 26 : up + 2} font-size="14">{s.label.replace("Entered ", "")}</text>
    </a>
  {/each}
  <path class="trace" d="M20 {MID}H580" />
</svg>

<style>
  .river { overflow: visible; }
  path { transition: opacity 0.2s; }
  a:hover path, a:focus-visible path { opacity: 0.82; }
  a:focus-visible { outline: 3px solid var(--ring); outline-offset: 2px; border-radius: 20px; }
  text { text-anchor: middle; font-weight: 800; fill: var(--foreground); pointer-events: none; }
  .inside { fill: var(--primary-foreground); }
  .trace { fill: none; stroke: var(--primary-foreground); stroke-width: 3; stroke-linecap: round; stroke-dasharray: 7 13; opacity: 0.35; pointer-events: none; }
  @media (prefers-reduced-motion: no-preference) { .trace { animation: flow 3.5s linear infinite; } }
  @keyframes flow { to { stroke-dashoffset: -80; } }
</style>
