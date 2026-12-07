<script lang="ts">
  import { href, percent, type Figure, type Request } from "./api";
  // Counts that share one formula, such as customers by status. One explanation serves them all.
  let { id, title, detail = "", figures, request, colors, ondetails }: {
    id: string; title: string; detail?: string; figures: Figure[]; request: Request; colors: Record<string, string>; ondetails: (f: Figure) => void;
  } = $props();
  const key = (f: Figure) => f.group || f.key.split(":").pop() || "";
</script>

<section class="card grid gap-3" aria-labelledby={id}>
  <div class="flex flex-wrap items-start gap-2">
    <div class="min-w-0 flex-1"><h2 {id}>{title}</h2>{#if detail}<p class="text-muted-foreground text-sm">{detail}</p>{/if}</div>
    {#if figures[0]}<button type="button" class="pill bg-secondary!" onclick={() => ondetails(figures[0])} aria-label="How {title.toLowerCase()} is calculated">How it's calculated</button>{/if}
  </div>
  <ul class="tiles">
    {#each figures as f, i (f.key)}
      <li>
        <a class="tile" href={href(request, f)} aria-label="{f.label}: {f.value?.toLocaleString() ?? 'Not available'}. Open the list">
          <span class="mark" style:background={colors[key(f)] ?? "var(--muted-foreground)"} style:border-radius="var(--pebble-{(i % 4) + 1})" aria-hidden="true"></span>
          <span class="value">{f.value?.toLocaleString() ?? "Not available"}</span>
          <span class="label">{f.label}{#if f.percent !== null}<span class="share">{percent(f.percent)}</span>{/if}</span>
        </a>
      </li>
    {/each}
  </ul>
  {#each figures.filter((f) => f.left_out.length) as f (f.key)}
    <p class="text-sm font-semibold text-[var(--warn)]">{f.label} leaves out {#each f.left_out as l, i (l.reason)}{i ? ", " : ""}<a class="underline" href={href(request, f, l.reason)}>{l.ids.length.toLocaleString()} {l.label}</a>{/each}.</p>
  {/each}
</section>

<style>
  .tiles { display: grid; grid-template-columns: repeat(auto-fill, minmax(132px, 1fr)); gap: 10px; }
  .tile { display: grid; align-content: start; gap: 2px; height: 100%; padding: 14px 16px; border-radius: 22px; background: var(--secondary); transition: background-color 0.2s; }
  @media (hover: hover) { .tile:hover { background: var(--accent); } }
  .tile:focus-visible { outline: 2px solid var(--section); outline-offset: 2px; }
  .mark { width: 12px; height: 12px; margin-bottom: 8px; }
  .value { font-size: 28px; font-weight: 800; line-height: 1.1; font-variant-numeric: tabular-nums; }
  .label { display: flex; flex-wrap: wrap; gap: 0 6px; color: var(--muted-foreground); font-size: 14px; font-weight: 600; }
  .share { font-weight: 500; }
</style>
