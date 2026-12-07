<script lang="ts">
  import type { Snippet } from "svelte";
  import Nura, { type Mood, type Prop } from "$lib/nura/Nura.svelte";
  import Crumbs, { type Crumb } from "./Crumbs.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";

  // `mood` shows Nura. Use it on the main page of a section. `trail` is where a page below a section sits,
  // from the section down to this page, as breadcrumbs above the title.
  let { title, detail = "", mood, prop = null, trail, start, below, actions }: {
    title: string; detail?: string; mood?: Mood; prop?: Prop; trail?: (Crumb | null | undefined | false)[]; start?: Snippet; below?: Snippet; actions?: Snippet;
  } = $props();
</script>

<header class="hero" class:lead={mood && prefs.show_nura}>
  <svg class="art" viewBox="0 0 330 130" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">
    <path d="M20 112Q90 112 98 76T170 42T330 20" /><path class="trace" d="M70 130Q150 130 158 96T236 72T330 66" />
    <path d="M190 130Q246 128 250 108T330 102" /><circle cx="250" cy="108" r="7" /><circle cx="20" cy="112" r="9" /><circle cx="170" cy="42" r="8" /><circle cx="236" cy="72" r="10" />
  </svg>
  <svg class="wave" viewBox="0 0 600 40" preserveAspectRatio="none" aria-hidden="true">
    <path d="M0 22Q75-6 150 18T300 20T450 16T600 20V40H0z" />
  </svg>
  {#if start}<div class="start">{@render start()}</div>{/if}
  <div class="text">{#if trail}<Crumbs {trail} />{/if}<h1>{title}</h1>{#if detail}<p>{detail}</p>{/if}{@render below?.()}</div>
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
  {#if mood && prefs.show_nura}<div class="peek"><Nura {mood} {prop} size={112} /></div>{/if}
</header>

<style>
  .hero { position: relative; display: flex; flex-wrap: wrap; align-items: center; gap: 12px; min-height: 92px; padding: 20px 24px; border-radius: 32px; overflow: hidden; background: var(--section-soft); }
  .lead { min-height: 128px; padding-right: 152px; }
  .start { position: relative; }
  .text { position: relative; flex: 1 1 180px; min-width: 0; }
  .actions { position: relative; display: flex; flex-wrap: wrap; gap: 8px; }
  /* Solid, so the drawing never shows through a label. */
  .actions :global([data-slot="button"]:is([data-variant="ghost"], [data-variant="secondary"])) { background-color: var(--card); }
  @media (hover: hover) { .actions :global([data-slot="button"]:is([data-variant="ghost"], [data-variant="secondary"]):hover) { background-color: var(--accent); } }
  .actions :global([data-slot="button"]:is(:disabled, [aria-disabled="true"])) { background-color: var(--muted); color: var(--muted-foreground); opacity: 1; }
  .peek { position: absolute; right: 24px; bottom: -6px; }
  .art { position: absolute; right: 0; top: 0; height: 100%; width: 330px; fill: none; stroke: var(--section); stroke-width: 4; stroke-linecap: round; opacity: 0.32; }
  .art circle { fill: var(--section); stroke: none; }
  .trace { stroke-dasharray: 7 13; }
  .wave { position: absolute; left: 0; bottom: -1px; width: 100%; height: 26px; fill: color-mix(in srgb, var(--section) 22%, var(--section-soft)); }
  /* A narrow page gives the title the row and puts the buttons on their own line. */
  @container page (width < 1000px) {
    .actions { flex-basis: 100%; }
    .lead { padding-right: 24px; }
    .peek { display: none; }
  }
</style>
