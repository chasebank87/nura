<script lang="ts">
  import { asset } from "$app/paths";
  import { prefs } from "$lib/settings/prefs.svelte";
  import type { Mood, Prop } from "./Nura.svelte";
  // The 3D Nura: pre-rendered layers from scripts/nura3d/render.ts, so no WebGL runs in the app.
  // Same props as Nura.svelte. Decoration only; callers always show the same state as text.
  let { mood = "happy", prop = null, size = 120 }: { mood?: Mood; prop?: Prop; size?: number } = $props();

  // The layers are framed 14 units past Nura.svelte's 120-unit box on every side, for the spout, tail and props.
  const full = $derived((size * 148) / 120);
  const offset = $derived((-size * 14) / 120);
  const still = $derived(size <= 64);
  const src = (name: string) => asset(`/nura/3d/${name}.webp`);
</script>

{#if prefs.show_nura}
  <span class="nura3d" class:still style:width="{size}px" style:height="{size}px" style:--edge="{Math.max(1, size / 70)}px" aria-hidden="true">
    <span class="stack" style:width="{full}px" style:height="{full}px" style:left="{offset}px" style:top="{offset}px">
      {#if prop === "cape"}<img src={src("cape")} alt="" draggable="false" />{/if}
      <img src={src(mood)} alt="" draggable="false" />
      {#if prop && prop !== "cape"}<img src={src(prop)} alt="" draggable="false" />{/if}
    </span>
  </span>
{/if}

<style>
  .nura3d { position: relative; display: block; flex: none; }
  .stack { position: absolute; }
  .stack img { position: absolute; inset: 0; width: 100%; height: 100%; user-select: none; -webkit-user-drag: none; }
  /* On a light page her pale skin needs an edge, like the 2D Nura's, but softer because the shading already shows her shape. */
  @media (prefers-color-scheme: light) {
    .nura3d { --ink: rgb(76 62 112 / 0.45); filter: drop-shadow(var(--edge) 0 0 var(--ink)) drop-shadow(calc(var(--edge) * -1) 0 0 var(--ink)) drop-shadow(0 var(--edge) 0 var(--ink)) drop-shadow(0 calc(var(--edge) * -1) 0 var(--ink)); }
  }
  @media (prefers-reduced-motion: no-preference) {
    .stack { animation: breathe 4s ease-in-out infinite; transform-origin: 50% 86%; }
  }
  .still .stack { animation: none; }
  @keyframes breathe { 50% { transform: scale(1.02, 0.98); } }
</style>
