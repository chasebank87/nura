<script lang="ts">
  import Nura from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import LeftOut from "./LeftOut.svelte";
  import { amount, href, records, type Figure, type Request } from "./api";
  // One measure by month. Nura rides the line. The slider gives the same control to the keyboard.
  let { points, name, request, ondetails }: { points: Figure[]; name: string; request: Request; ondetails: (f: Figure) => void } = $props();

  const uid = $props.id();
  const W = 590, H = 190, LEFT = 46, RIGHT = 566, BASE = 152, TOP = 22;
  let picked = $state<number>();
  const at = $derived(Math.min(picked ?? points.length - 1, points.length - 1));
  const point = $derived(points[at]);
  const top = $derived(nice(Math.max(0, ...points.map((p) => p.value ?? 0))));
  const x = (i: number) => (points.length === 1 ? (LEFT + RIGHT) / 2 : LEFT + ((RIGHT - LEFT) * i) / (points.length - 1));
  const y = (value: number) => BASE - ((BASE - TOP) * value) / top;
  const unit = $derived(points[0]?.unit ?? "count");

  function nice(max: number): number {
    if (max <= 0) return 2;
    const size = 10 ** Math.floor(Math.log10(max));
    const step = [1, 2, 4, 5, 10].find((s) => s * size >= max) ?? 10;
    return Math.max(2, step * size);
  }

  /** Runs of known values. An unknown month leaves a gap, never a zero. */
  const runs = $derived.by(() => {
    const out: number[][] = [];
    points.forEach((p, i) => {
      if (p.value === null) return;
      if (i > 0 && points[i - 1].value !== null && out.length) out.at(-1)!.push(i);
      else out.push([i]);
    });
    return out;
  });
  function curve(run: number[]): string {
    return run.reduce((path, i, n) => {
      const [px, py] = [x(i), y(points[i].value!)];
      if (n === 0) return `M${px} ${py}`;
      const [bx, by] = [x(run[n - 1]), y(points[run[n - 1]].value!)];
      const middle = (bx + px) / 2;
      return `${path}C${middle} ${by} ${middle} ${py} ${px} ${py}`;
    }, "");
  }
  const area = (run: number[]) => `${curve(run)}L${x(run.at(-1)!)} ${BASE}L${x(run[0])} ${BASE}Z`;
  const short = (value: number) => (unit === "cents" ? `$${(value / 100).toLocaleString(undefined, { notation: "compact" })}` : value.toLocaleString(undefined, { notation: "compact" }));
  const month = (f: Figure) => {
    const [yy, mm] = f.group.split("-").map(Number);
    return new Date(yy, mm - 1, 1).toLocaleDateString(undefined, { month: "short", ...(points.length > 12 ? { year: "2-digit" } : {}) });
  };
  const every = $derived(Math.max(1, Math.ceil(points.length / 8)));
  const said = (f: Figure) => `${f.group_label}: ${amount(f.unit, f.value)}`;

  function follow(event: PointerEvent & { currentTarget: HTMLElement }) {
    const box = event.currentTarget.getBoundingClientRect();
    const i = Math.round((((event.clientX - box.x) / box.width) * W - LEFT) / ((RIGHT - LEFT) / Math.max(1, points.length - 1)));
    picked = Math.max(0, Math.min(points.length - 1, i));
  }
</script>

{#if point}
  <figure class="m-0">
    <div class="scrub" role="presentation" onpointermove={follow}>
      <svg viewBox="0 0 {W} {H}" width="100%" role="img" aria-label="{name} by month, {said(points[0])}, {said(points.at(-1)!)}">
        <defs><linearGradient id="{uid}-fill" x1="0" y1="0" x2="0" y2="1"><stop stop-color="var(--section)" stop-opacity=".5" /><stop offset="1" stop-color="var(--section)" stop-opacity="0" /></linearGradient></defs>
        {#each [0, top / 2, top] as tick (tick)}
          <path class="grid" d="M{LEFT} {y(tick)}H{RIGHT}" />
          <text x={LEFT - 8} y={y(tick) + 4} text-anchor="end">{short(tick)}</text>
        {/each}
        {#each runs as run (run[0])}
          <path d={area(run)} fill="url(#{uid}-fill)" />
          <path class="line" d={curve(run)} pathLength="1" />
          {#if run.length === 1}<circle cx={x(run[0])} cy={y(points[run[0]].value!)} r="4" fill="var(--section)" />{/if}
        {/each}
        {#each points as p, i (p.key)}{#if i % every === 0}<text x={x(i)} y={H - 10} text-anchor="middle">{month(p)}</text>{/if}{/each}
        <path class="grid" d="M{x(at)} {TOP - 8}V{BASE}" />
        {#if point.value !== null}<circle class="dot" cx={x(at)} cy={y(point.value)} r="6" />{/if}
      </svg>
      <span class="tip" aria-hidden="true" style:left="{Math.max(14, Math.min(86, (x(at) / W) * 100))}%" style:--at={(x(at) / W) * 100}>{said(point)}</span>
      {#if prefs.show_nura && point.value !== null}<span class="rider" aria-hidden="true" style:left="{(x(at) / W) * 100}%" style:top="{(y(point.value) / H) * 100}%"><Nura mood="joy" size={40} /></span>{/if}
      <input type="range" min="0" max={points.length - 1} step="1" value={at} aria-label="Month shown for {name}" aria-valuetext={said(point)} oninput={(e) => (picked = Number(e.currentTarget.value))} />
    </div>
    <figcaption class="mt-2 text-sm"><b>{said(point)}</b> {#if point.ids.length}<a class="underline" href={href(request, point)}>Open the {records(point.kind, point.ids.length)}</a>{/if}
      <LeftOut figure={point} {request} />
      <button type="button" class="pill mt-2 bg-secondary!" onclick={() => ondetails(point)} aria-label="How {point.label} is calculated">How it's calculated</button>
    </figcaption>
  </figure>
{/if}

<style>
  .scrub { position: relative; margin-top: 34px; border-radius: 22px; touch-action: pan-y; }
  .scrub:has(input:focus-visible) { outline: 3px solid var(--ring); outline-offset: 4px; }
  text { font-size: 12px; fill: var(--muted-foreground); }
  .grid { stroke: var(--secondary); stroke-width: 2; stroke-linecap: round; }
  .line { fill: none; stroke: var(--section); stroke-width: 5; stroke-linecap: round; stroke-dasharray: 1; animation: draw 0.9s ease-out backwards; }
  .dot { fill: var(--section); stroke: var(--card); stroke-width: 3; }
  .tip { position: absolute; top: -32px; transform: translateX(-50%); pointer-events: none; padding: 4px 11px; border-radius: 99px; background: var(--foreground); color: var(--background); font-size: 13px; font-weight: 800; white-space: nowrap; }
  /* Phones: the label is wider than the edge room above, so it slides along the line and its ends stay inside the chart. */
  @container page (width < 500px) { .tip { left: calc(var(--at) * 1%) !important; transform: translateX(calc(var(--at) * -1%)); } }
  .rider { position: absolute; transform: translate(-50%, -92%); pointer-events: none; transition: left 0.14s, top 0.14s; }
  input { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; opacity: 0; cursor: pointer; }
  @keyframes draw { from { stroke-dashoffset: 1; } }
  @media (prefers-reduced-motion: reduce) { .line { animation: none; } .rider { transition: none; } }
</style>
