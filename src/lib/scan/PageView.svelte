<script lang="ts">
  import { prefs } from "$lib/settings/prefs.svelte";
  import type { Detail, Page, Spot } from "./api";
  // The page with the record marked on it.
  let { page, url, detail, focused = "", onfield }: { page: Page; url: string | undefined; detail: Detail; focused?: string; onfield: (field: string) => void } = $props();

  let box = $state<HTMLDivElement>();
  let zoom = $state(1);
  const ratio = $derived((page.height ?? 1) / (page.width ?? 1));
  const place = (s: Spot | { x: number; y: number; w: number; h: number }, grow = 0) =>
    `left:${(s.x - grow) * 100}%;top:${((s.y - grow) / ratio) * 100}%;width:${(s.w + grow * 2) * 100}%;height:${((s.h + grow * 2) / ratio) * 100}%`;
  const spots = $derived(detail.cells.flatMap((c) => c.spots).filter((s) => s.page === page.id));
  const band = $derived.by(() => {
    if (!spots.length) return null;
    const [x, y] = [Math.min(...spots.map((s) => s.x)), Math.min(...spots.map((s) => s.y))];
    return { x, y, w: Math.max(...spots.map((s) => s.x + s.w)) - x, h: Math.max(...spots.map((s) => s.y + s.h)) - y };
  });
  const marks = $derived(detail.reads.flatMap((r) => r.spots.filter((s) => s.page === page.id).map((spot) => ({ spot, field: r.field, open: r.marks.length > 0 && !r.settled }))));

  // A narrow column starts bigger, so small print can be read.
  $effect(() => { if (box) zoom = box.clientWidth < 460 ? 2 : box.clientWidth < 600 ? 1.5 : 1; });

  // Brings the record, or the value that is being checked, into view.
  $effect(() => {
    const target = marks.find((m) => m.field === focused)?.spot ?? band;
    if (!box || !target || !url) return;
    const width = box.clientWidth * zoom;
    const calm = !prefs.motion || matchMedia("(prefers-reduced-motion: reduce)").matches;
    box.scrollTo({ top: Math.max(0, (target.y + target.h / 2) * width - box.clientHeight * 0.42), left: Math.max(0, (target.x + target.w / 2) * width - box.clientWidth / 2), behavior: calm ? "auto" : "smooth" });
  });
</script>

<div class="frame">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -- it scrolls, so the keyboard has to reach it -->
  <div class="view" bind:this={box} tabindex="0" role="region" aria-label="Picture of {page.name}, with the record marked">
    {#if url}
      <div class="sheet" style="width:{zoom * 100}%;aspect-ratio:{1 / ratio}">
        <img src={url} alt="" draggable="false" />
        {#if band}<i class="band" style={place(band, 0.012)}></i>{/if}
        {#each marks as m, i (i)}
          <button type="button" tabindex="-1" aria-hidden="true" class="spot" class:open={m.open} class:now={m.field === focused} style={place(m.spot, 0.004)} onclick={() => onfield(m.field)}></button>
        {/each}
        {#each page.hidden as [x, y, w, h], i (i)}<i class="cover" style={place({ x, y, w, h }, 0.003)}></i>{/each}
      </div>
    {:else}
      <p class="p-6 text-sm" role="status">{url === "" ? "This page picture can't be shown. The values that were read are still here." : "Loading the page"}</p>
    {/if}
  </div>
  <div class="tools" role="group" aria-label="Page size">
    <button type="button" aria-label="Smaller" disabled={zoom <= 1} onclick={() => (zoom = Math.max(1, zoom - 0.5))}>−</button>
    <button type="button" aria-label="Bigger" disabled={zoom >= 4} onclick={() => (zoom = Math.min(4, zoom + 0.5))}>+</button>
  </div>
</div>

<style>
  .frame { position: relative; min-width: 0; }
  .view { max-height: clamp(300px, calc(100dvh - 210px), 1000px); overflow: auto; border-radius: 24px; background: var(--muted); }
  .sheet { position: relative; background: #fff; }
  img { display: block; width: 100%; height: 100%; user-select: none; }
  .band { position: absolute; border-radius: 10px; background: #c14d9b1f; box-shadow: 0 0 0 3px #a53782; transition: all 0.25s cubic-bezier(0.2, 1.1, 0.4, 1); }
  .spot { position: absolute; border-radius: 6px; border: 2px solid transparent; }
  @media (hover: hover) { .spot:hover { border-color: #a53782; } }
  /* The page is white in both themes, so these colors don't follow the theme. */
  .spot.open { border-color: #9a5b00; background: #ffb30033; border-style: dashed; }
  .spot.now { border-color: #9a5b00; background: #ffb3004d; box-shadow: 0 0 0 3px #9a5b0055; border-style: solid; }
  .cover { position: absolute; border-radius: 5px; background: #352d48; }
  .tools { position: absolute; right: 22px; bottom: 14px; display: flex; gap: 6px; }
  .tools button { width: 34px; height: 34px; border-radius: var(--pebble-1); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); background: var(--card); color: var(--foreground); font-size: 19px; font-weight: 800; box-shadow: 0 2px 10px rgb(0 0 0 / 0.25); }
  .tools button:nth-child(even) { border-radius: var(--pebble-3); }
  @media (hover: hover) { .tools button:hover:not(:disabled) { border-radius: var(--pebble-2); } }
  .tools button:disabled { color: var(--muted-foreground); }
  @media (prefers-reduced-motion: reduce) { .band { transition: none; } }
</style>
