<script lang="ts">
  import { records, type Figure } from "./api";
  let { figure, color = "var(--section)" }: { figure: Figure; color?: string } = $props();
  const ROUND = 2 * Math.PI * 48;
  const part = $derived(figure.base?.length ? (ROUND * figure.ids.length) / figure.base.length : 0);
</script>

<svg width="128" height="128" viewBox="0 0 120 120" role="img" aria-label={figure.value === null ? `${figure.label}: not available` : `${figure.label}: ${figure.ids.length} of ${records(figure.kind, figure.base?.length ?? 0)}`}>
  <circle cx="60" cy="60" r="48" class="track" />
  {#if part > 0}<circle cx="60" cy="60" r="48" class="fill" stroke={color} stroke-dasharray="{part} {ROUND}" style:--size={part} transform="rotate(-90 60 60)" />{/if}
  {#if figure.value === null}<text x="60" y="64" font-size="13">None yet</text>
  {:else}<text x="60" y="61" font-size="27" font-weight="800">{figure.ids.length.toLocaleString()}</text><text x="60" y="79" font-size="13">of {figure.base?.length.toLocaleString()}</text>{/if}
</svg>

<style>
  svg { flex: none; }
  circle { fill: none; stroke-width: 15; stroke-linecap: round; }
  .track { stroke: var(--secondary); }
  .fill { animation: turn 0.5s ease-out backwards; }
  text { text-anchor: middle; fill: var(--foreground); }
  @keyframes turn { from { stroke-dashoffset: var(--size); } }
  @media (prefers-reduced-motion: reduce) { .fill { animation: none; } }
</style>
