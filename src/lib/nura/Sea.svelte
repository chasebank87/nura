<script lang="ts">
  import type { Snippet } from "svelte";

  let { children }: { children: Snippet } = $props();

  const stars = [[70, 84], [180, 180], [300, 67], [420, 147], [520, 55], [610, 200], [740, 105], [130, 315], [690, 357]];
</script>

<main class="sea">
  <svg class="art" viewBox="0 0 800 800" preserveAspectRatio="xMidYMax slice" aria-hidden="true">
    <g class="night">
      {#each stars as [x, y], i (i)}<circle class="star" cx={x} cy={y} r={(i % 3) + 1.4} style:animation-delay="{i % 2}s" />{/each}
      <path transform="translate(690 130)" d="M8-31A32 32 0 1 0 31 10A26 26 0 0 1 8-31Z" fill="#ffe9c9" />
    </g>
    <g class="day">
      <circle cx="690" cy="130" r="50" fill="#ffd77f" opacity=".3" /><circle cx="690" cy="130" r="36" fill="#ffd77f" />
    </g>
    <path class="far" d="M0 726Q120 654 270 716T560 704T800 692V800H0z" />
    <path class="near" d="M0 764Q180 702 370 754T800 736V800H0z" />
    <path class="trace" d="M0 786Q160 750 360 778T800 764" />
    {#each [[440, "#f4b8e4"], [488, "#a6d189"], [744, "#e5c890"]] as const as [x, color] (x)}
      <g class="coral" stroke={color} fill="none" stroke-width="5" stroke-linecap="round">
        <path d="M{x} 800q-8-30 0-62M{x} 772q13-4 15-15M{x} 784q-13-4-14-13" opacity=".75" />
        <g fill={color} stroke="none"><circle cx={x + 16} cy="754" r="6" /><circle cx={x - 14} cy="768" r="5" /><circle cx={x} cy="732" r="9" /></g>
      </g>
    {/each}
  </svg>
  <div class="content">{@render children()}</div>
</main>

<style>
  .sea { position: relative; min-height: 100dvh; overflow: hidden; display: grid; grid-template-columns: minmax(0, 1fr); place-items: center; padding: max(40px, env(safe-area-inset-top)) max(16px, env(safe-area-inset-right)) max(140px, env(safe-area-inset-bottom)) max(16px, env(safe-area-inset-left)); background: linear-gradient(#b7dffb, #e7edff 55%, #fde6f1); color: #352d48; }
  .content { position: relative; display: grid; justify-items: center; gap: 16px; width: 100%; min-width: 0; grid-template-columns: minmax(0, 1fr); text-align: center; }
  .art { position: absolute; inset: 0; width: 100%; height: 100%; }
  .night { display: none; fill: #fff; }
  .far { fill: #a9d4f6; }
  .near { fill: #86c3ef; }
  .trace { fill: none; stroke: #fff; stroke-width: 4; stroke-linecap: round; stroke-dasharray: 7 13; }
  .coral { transform-box: fill-box; transform-origin: 50% 100%; }
  @media (prefers-color-scheme: dark) {
    .sea { background: linear-gradient(#23233f, #3d3d70 58%, #5c619a); color: #f3efff; }
    .night { display: block; }
    .day { display: none; }
    .far { fill: #5a6cae; }
    .near { fill: #4d6aa6; }
    .trace { stroke: #f4b8e4; }
  }
  @media (prefers-reduced-motion: no-preference) {
    .star { animation: twinkle 2.8s infinite; }
    .coral { animation: sway 4s ease-in-out infinite; }
    .trace { animation: flow 3.5s linear infinite; }
  }
  @keyframes twinkle { 50% { opacity: 0.25; } }
  @keyframes sway { 0%, 100% { transform: rotate(-4deg); } 50% { transform: rotate(5deg); } }
  @keyframes flow { to { stroke-dashoffset: -80; } }
</style>
