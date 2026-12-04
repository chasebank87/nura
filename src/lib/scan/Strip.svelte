<script lang="ts">
  import { prefs } from "$lib/settings/prefs.svelte";
  import type { Page, Spot } from "./api";
  // One printed line as it is on paper. It moves closer to the value that is being checked.
  let { page, url, spots, focus, marks = [], label }: { page: Page; url: string | undefined; spots: Spot[]; focus?: Spot; marks?: Spot[]; label: string } = $props();

  let width = $state(0);
  const ratio = $derived((page.height ?? 1) / (page.width ?? 1));
  const here = $derived(spots.filter((s) => s.page === page.id && s.w > 0));
  const band = $derived.by(() => {
    const [left, right] = [Math.min(...here.map((s) => s.x)), Math.max(...here.map((s) => s.x + s.w))];
    const [top, bottom] = [Math.min(...here.map((s) => s.y)), Math.max(...here.map((s) => s.y + s.h))];
    const pad = 0.005;
    return { left: left - pad, top: top - pad, w: right - left + pad * 2, h: bottom - top + pad * 2 };
  });
  const height = $derived(Math.max(26, Math.min(64, (band.h / band.w) * width)));
  // Near a value the print is as big as it was on paper, or bigger.
  const scale = $derived(focus ? Math.max(width / band.w, Math.min(height / (focus.h * 1.7), 2600)) : width / band.w);
  const x = $derived(focus ? Math.min(Math.max(focus.x + focus.w / 2 - width / scale / 2, band.left), Math.max(band.left, band.left + band.w - width / scale)) : band.left);
  const y = $derived(focus ? focus.y + focus.h / 2 - height / scale / 2 : band.top + band.h / 2 - height / scale / 2);
  const place = (s: Spot) => `left:${(s.x - 0.0015) * scale}px;top:${(s.y - 0.0015) * scale}px;width:${(s.w + 0.003) * scale}px;height:${(s.h + 0.003) * scale}px`;
</script>

{#if here.length}
  <div class="strip" bind:clientWidth={width} style="height:{height}px" role="img" aria-label={label}>
    {#if url && width}
      <div class="move" class:calm={!prefs.motion} style="width:{scale}px;height:{ratio * scale}px;transform:translate({-x * scale}px,{-y * scale}px)">
        <img src={url} alt="" draggable="false" />
        {#each marks.filter((s) => s.page === page.id) as s, i (i)}<i class="mark" style={place(s)}></i>{/each}
        {#if focus && focus.page === page.id}<i class="mark now" style={place(focus)}></i>{/if}
        {#each page.hidden as [hx, hy, w, h], i (i)}<i class="cover" style={place({ page: page.id, x: hx, y: hy, w, h })}></i>{/each}
      </div>
    {:else if url === ""}<span class="px-3 text-sm">This picture can't be shown.</span>{/if}
  </div>
{/if}

<style>
  .strip { position: relative; overflow: hidden; border-radius: 12px; background: #fff; color: #352d48; }
  .move { position: absolute; left: 0; top: 0; transform-origin: 0 0; transition: transform 0.22s cubic-bezier(0.2, 0.9, 0.3, 1); }
  .move.calm { transition: none; }
  img { display: block; width: 100%; height: 100%; max-width: none; user-select: none; }
  .mark { position: absolute; border-radius: 4px; border: 1.5px dashed #9a5b00; background: #ffb3002e; }
  .mark.now { border: 2px solid #9a5b00; background: #ffb30026; }
  .cover { position: absolute; border-radius: 4px; background: #352d48; }
  @media (prefers-reduced-motion: reduce) { .move { transition: none; } }
</style>
