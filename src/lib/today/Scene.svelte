<script lang="ts">
  import type { Snippet } from "svelte";
  import Nura, { type Mood } from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  // Nura's sea, with the day's words on top. The art is decoration only.
  let { mood, children }: { mood: Mood; children: Snippet } = $props();

  const stars = [[470, 36], [520, 92], [556, 28], [610, 62], [640, 120], [752, 104], [770, 34], [584, 128]];
  const corals = [[440, "#f4b8e4", 38], [488, "#a6d189", 56], [744, "#e5c890", 62], [780, "#8caaee", 34]] as const;
  const bubbles = [[560, 200, 6], [606, 178, 4], [330, 214, 5], [700, 190, 7]];
</script>

<section class="scene">
  <svg class="art" viewBox="0 0 800 250" preserveAspectRatio="xMidYMax slice" aria-hidden="true">
    <g class="night">
      {#each stars as [x, y], i (x)}<circle class="star" cx={x} cy={y} r={(i % 3) + 1.4} style:animation-delay="{i % 2}s" />{/each}
      <path transform="translate(690 56)" d="M8-31A32 32 0 1 0 31 10A26 26 0 0 1 8-31Z" fill="#ffe9c9" />
    </g>
    <g class="day"><circle cx="690" cy="58" r="50" fill="#ffd77f" opacity=".3" /><circle cx="690" cy="58" r="36" fill="#ffd77f" /></g>
    <g class="clouds">
      <path d="M470 78q6-24 30-20 14-24 38-8 28-2 28 22 0 16-20 16H486q-18 0-16-10z" />
      <path transform="translate(-330 14) scale(.9)" d="M470 78q6-24 30-20 14-24 38-8 28-2 28 22 0 16-20 16H486q-18 0-16-10z" />
    </g>
    <path class="far" d="M0 176Q120 104 270 166T560 154T800 142V250H0z" />
    <path class="near" d="M0 214Q180 152 370 204T800 186V250H0z" />
    <g fill="none" stroke="#fff" stroke-opacity=".5" stroke-width="2.5">
      {#each bubbles as [x, y, r], i (x)}<circle class="bubble" cx={x} cy={y} {r} style:animation-delay="{-2 * (i % 2)}s" />{/each}
    </g>
    {#each corals as [x, color, tall] (x)}
      <g class="coral" stroke={color} fill="none" stroke-width="5" stroke-linecap="round">
        <path d="M{x} 250q-8-{tall / 2} 0-{tall}M{x} {250 - tall / 2}q13-4 15-15M{x} {250 - tall / 3}q-13-4-14-13" opacity=".75" />
        <g fill={color} stroke="none"><circle cx={x + 16} cy={233 - tall / 2} r="6" /><circle cx={x - 14} cy={236 - tall / 3} r="5" /><circle cx={x} cy={250 - tall} r="9" /></g>
      </g>
    {/each}
  </svg>
  <div class="copy" class:wide={!prefs.show_nura}>{@render children()}</div>
  {#if prefs.show_nura}<div class="nura"><Nura {mood} size={136} /></div>{/if}
  <svg class="sea" viewBox="0 0 800 60" preserveAspectRatio="none" aria-hidden="true">
    <path class="near" d="M-80 26Q-30 4 20 22T120 22T220 22T320 22T420 22T520 22T620 22T720 22T880 22V60H-80z" opacity=".94" />
    <path class="trace" d="M-20 44Q60 32 140 44T300 44T460 44T620 44T820 44" />
  </svg>
</section>

<style>
  .scene { position: relative; min-height: 250px; border-radius: 38px; overflow: hidden; background: linear-gradient(#a9d8fa, #dcecff 55%, #ffe6ef); color: #352d48; }
  .art { position: absolute; inset: 0; width: 100%; height: 100%; }
  .copy { position: relative; z-index: 4; display: grid; justify-items: start; gap: 8px; max-width: 66%; padding: 28px 30px 58px; }
  .nura { position: absolute; z-index: 2; right: 13%; bottom: 10px; }
  .sea { position: absolute; z-index: 3; left: 0; bottom: -1px; width: 100%; height: 58px; pointer-events: none; }
  .night { display: none; fill: #fff; }
  .clouds { fill: #fff; opacity: 0.85; }
  .far { fill: #a9d4f6; }
  .near { fill: #86c3ef; }
  .trace { fill: none; stroke: #fff; stroke-width: 3.5; stroke-linecap: round; stroke-dasharray: 7 13; }
  .coral { transform-box: fill-box; transform-origin: 50% 100%; }
  @container page (width < 740px) { .copy { max-width: 100%; padding-bottom: 170px; } .nura { right: 24px; } .wide { padding-bottom: 58px; } }
  /* Phones: a shorter scene, with a smaller Nura tucked into the corner under the copy. */
  @container page (width < 500px) { .scene { min-height: 0; border-radius: 30px; } .copy { padding: 22px 20px 104px; } .nura { right: 10px; bottom: 4px; scale: 0.72; transform-origin: 100% 100%; } }
  @media (prefers-color-scheme: dark) {
    .scene { background: linear-gradient(#302f61, #5d5796 60%, #7a6aa3); color: #fff; }
    .night { display: block; }
    .day { display: none; }
    .clouds { opacity: 0.14; }
    .far { fill: #5a6cae; }
    .near { fill: #4d6aa6; }
    .trace { stroke: #f4b8e4; }
  }
  @media (prefers-reduced-motion: no-preference) {
    /* The scene comes alive on arrival, then rests. Only Nura keeps moving. */
    .star { animation: twinkle 2.8s 2; }
    .clouds { animation: drift 15s ease-in-out 2 alternate; }
    .coral { animation: sway 4s ease-in-out 2; }
    .bubble { animation: rise 4s ease-in 2; }
    .trace { animation: flow 3.5s linear 2; }
    .nura { animation: bob 4s ease-in-out infinite; }
  }
  @keyframes twinkle { 50% { opacity: 0.25; } }
  @keyframes drift { to { transform: translateX(38px); } }
  @keyframes sway { 0%, 100% { transform: rotate(-4deg); } 50% { transform: rotate(5deg); } }
  @keyframes rise { to { transform: translateY(-70px); opacity: 0; } }
  @keyframes flow { to { stroke-dashoffset: -80; } }
  @keyframes bob { 50% { transform: translateY(-9px) rotate(1.5deg); } }
</style>
