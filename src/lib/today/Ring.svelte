<script lang="ts">
  let { done, total }: { done: number; total: number } = $props();
  const length = 2 * Math.PI * 48;
</script>

<svg width="78" height="78" viewBox="0 0 120 120" role="img" aria-label="{done} of {total} done today">
  <circle cx="60" cy="60" r="48" class="track" />
  <circle cx="60" cy="60" r="48" class="fill" transform="rotate(-90 60 60)" stroke-dasharray="{(length * done) / total} {length}" opacity={done ? 1 : 0} />
  <text x="60" y="59" font-size="32" font-weight="800" fill="var(--foreground)">{done}</text>
  <text x="60" y="80" font-size="18" fill="var(--muted-foreground)">of {total}</text>
</svg>

<style>
  svg { flex: none; }
  circle { fill: none; stroke-width: 15; stroke-linecap: round; }
  .track { stroke: var(--secondary); }
  .fill { stroke: var(--good); transition: stroke-dasharray 0.4s; }
  text { text-anchor: middle; }
  @media (prefers-reduced-motion: reduce) { .fill { transition: none; } }
</style>
