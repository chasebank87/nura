<script lang="ts" module>
  export type Mood = "happy" | "wave" | "joy" | "sleep" | "worry" | "think";
  export type Prop = "key" | "cape" | "box" | "book" | "calendar" | "glass" | "wrench" | null;
</script>

<script lang="ts">
  import { prefs } from "$lib/settings/prefs.svelte";
  // Decoration only. Callers always show the same state as text.
  let { mood = "happy", prop = null, size = 120 }: { mood?: Mood; prop?: Prop; size?: number } =
    $props();

  const id = $props.id();
  const up = $derived(mood === "wave" || mood === "joy");
  const mouths: Record<Mood, string> = {
    happy: "M45 79Q60 92 75 79",
    wave: "M45 79Q60 92 75 79",
    joy: "M46 79Q60 83 74 79Q71 94 60 94T46 79z",
    sleep: "M54 82q6 4 12 0",
    worry: "M51 87q9-7 18 0",
    think: "M52 83q8 5 15-2",
  };

  // Small Nuras sit in the app's chrome, so only the big one on a page looks around and moves.
  const still = $derived(size <= 64);
  const watching = $derived(size >= 100);

  let svg = $state<SVGSVGElement>();
  let look = $state({ x: 0, y: 0 });

  function follow(event: PointerEvent) {
    if (!svg || !watching || !prefs.motion || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const box = svg.getBoundingClientRect();
    const x = event.clientX - box.x - box.width / 2;
    const y = event.clientY - box.y - box.height / 2;
    const distance = Math.hypot(x, y) || 1;
    look = { x: (x / distance) * 2.6, y: (y / distance) * 2 };
  }
</script>

<svelte:document onpointermove={follow} />

{#if prefs.show_nura}
<svg bind:this={svg} class="nura" class:still style:--edge="{Math.max(1.5, size / 52)}px" width={size} height={size} viewBox="0 0 120 120" aria-hidden="true">
  <defs>
    <radialGradient id="{id}-skin" cx=".4" cy=".2" r=".95">
      <stop stop-color="#fffdfa" />
      <stop offset=".5" stop-color="#f4ecfb" />
      <stop offset="1" stop-color="#c9c3ec" />
    </radialGradient>
  </defs>
  {#if prop === "cape"}
    <path d="M26 46Q-2 82 8 116Q36 106 60 108Q86 106 112 116Q122 82 94 46z" fill="#f4b8e4" />
  {/if}
  <g class="body">
    <g class="tail">
      <path d="M78 102Q108 108 111 76" fill="none" stroke="#c3bbe6" stroke-width="15" stroke-linecap="round" />
      <path d="M111 79C96 76 91 64 95 55C104 55 110 60 112 67C114 59 121 54 130 55C132 66 125 77 111 79Z" fill="#d6cff1" />
    </g>
    <path
      d="M60 6C87 6 102 22 102 42C102 47 101 50 102 54C105 62 106 71 104 80C100 102 83 113 60 113C37 113 20 102 16 80C14 71 15 62 18 54C19 50 18 47 18 42C18 22 33 6 60 6Z"
      fill="url(#{id}-skin)"
    />
    <ellipse cx="46" cy="24" rx="17" ry="9" transform="rotate(-24 46 24)" fill="#fff" opacity=".8" />
    <ellipse cx="60" cy="81" rx="29" ry="18" fill="#fff" opacity=".72" />
    <ellipse cx="28" cy="77" rx="7.5" ry="4.8" fill="#f6a9d0" opacity=".75" />
    <ellipse cx="92" cy="77" rx="7.5" ry="4.8" fill="#f6a9d0" opacity=".75" />
    <path d="M19 84C8 84 2 94 4 103C13 106 23 100 25 92Z" fill="#d8d0f2" />
    <path
      class={{ wave: mood === "wave" }}
      d={up
        ? "M99 82C110 82 119 73 118 62C108 59 97 68 95 77Z"
        : "M101 84C112 84 118 94 116 103C107 106 97 100 95 92Z"}
      fill="#d8d0f2"
    />
    {#if mood === "sleep"}
      <path d="M33 64q6 5 12 0M75 64q6 5 12 0" class="line" />
    {:else if mood === "joy"}
      <path d="M33 66q6-9 12 0M75 66q6-9 12 0" class="line" />
    {:else}
      <g class="blink">
        <g transform="translate({look.x} {look.y})">
          <circle cx="39" cy="63" r="5.8" fill="#2b2438" /><circle cx="81" cy="63" r="5.8" fill="#2b2438" />
          <circle cx="41" cy="61" r="2" fill="#fff" /><circle cx="83" cy="61" r="2" fill="#fff" />
        </g>
      </g>
    {/if}
    {#if mood === "worry"}<path d="M32 52l10-4M88 52l-10-4" class="line" />{/if}
    <path d={mouths[mood]} class="line" style:fill={mood === "joy" ? "#a4476e" : "none"} />
    <!-- The blowhole spout is part of who she is, in every mood. -->
    <path d="M60 3V-9M55 1Q50-9 42-7M65 1Q70-9 78-7" class="spout" />
  </g>
  {#if prop === "key"}
    <g transform="translate(96 70)" stroke="#8a5a12" stroke-width="2" fill="#f6cf7d">
      <path d="M6 13h5v17H6zM11 22h6v4h-6z" /><circle cx="8" cy="6" r="8" /><circle cx="8" cy="6" r="2.6" fill="#8a5a12" />
    </g>
  {:else if prop === "glass"}
    <g transform="translate(90 66)" fill="none" stroke="#5c4a86" stroke-width="5" stroke-linecap="round"><circle cx="10" cy="8" r="11" fill="#d7f1ff" fill-opacity=".7" /><path d="M18 17l10 11" /></g>
  {:else if prop === "book"}
    <g transform="translate(37 94)" stroke="#4d65a8" stroke-width="2"><path d="M0 4q12-6 23 1q11-7 23-1v19q-12-6-23 1q-11-7-23-1z" fill="#8caaee" /><path d="M23 5v19" /></g>
  {:else if prop === "box"}
    <g transform="translate(34 92)" stroke="#a8682f" stroke-width="2"><rect width="52" height="30" rx="6" fill="#efb37f" /><path d="M0 10h52M26 0v10" /></g>
  {:else if prop === "calendar"}
    <g transform="translate(86 72)"><rect width="30" height="30" rx="8" fill="#fff" stroke="#8a66b3" stroke-width="2" /><path d="M1 9h28" stroke="#8a66b3" stroke-width="5" /><circle cx="15" cy="20" r="4.5" fill="#f4b8e4" /></g>
  {:else if prop === "wrench"}
    <g transform="translate(94 68) rotate(20)" fill="#b5bfe2" stroke="#626880" stroke-width="2"><path d="M4 0v9h8V0q7 3 6 11-1 6-6 8v16H4V19q-6-2-6-8 0-8 6-11z" /></g>
  {/if}
  {#if mood === "sleep"}
    <g class="dream" fill="#e7c8ff" font-weight="800">
      <text x="98" y="26" font-size="20">z</text><text x="111" y="10" font-size="14">z</text>
    </g>
  {/if}
</svg>
{/if}

<style>
  .nura { display: block; flex: none; overflow: visible; }
  /* On a light page her white skin needs an edge. Four tight shadows trace one outline round the whole shape, props and spout included. */
  @media (prefers-color-scheme: light) {
    .nura { --ink: rgb(76 62 112 / 0.7); filter: drop-shadow(var(--edge) 0 0 var(--ink)) drop-shadow(calc(var(--edge) * -1) 0 0 var(--ink)) drop-shadow(0 var(--edge) 0 var(--ink)) drop-shadow(0 calc(var(--edge) * -1) 0 var(--ink)); }
  }
  .line { fill: none; stroke: #2b2438; stroke-width: 3.5; stroke-linecap: round; stroke-linejoin: round; }
  .spout { fill: none; stroke: #8fcfe8; stroke-width: 4; stroke-linecap: round; transform-origin: 60px 4px; }
  @media (prefers-reduced-motion: no-preference) {
    .body { animation: breathe 4s ease-in-out infinite; transform-origin: 60px 108px; }
    .tail { animation: swish 3s ease-in-out infinite; transform-origin: 82px 104px; }
    .blink { animation: blink 5.5s infinite; transform-origin: 60px 63px; }
    .wave { animation: wave 0.8s ease-in-out 3; transform-origin: 97px 80px; }
    .spout { animation: spout 1.8s ease-in-out infinite; }
    .dream { animation: dream 3s infinite; }
  }
  .still .body, .still .tail, .still .spout, .still .dream { animation: none; }
  @keyframes breathe { 50% { transform: scale(1.02, 0.98); } }
  @keyframes swish { 50% { transform: rotate(-7deg); } }
  @keyframes blink { 0%, 95%, 100% { transform: scaleY(1); } 97% { transform: scaleY(0.1); } }
  @keyframes wave { 50% { transform: rotate(-20deg); } }
  @keyframes spout { 50% { transform: scaleY(0.6); opacity: 0.5; } }
  @keyframes dream { 0% { opacity: 0; } 40% { opacity: 1; } 100% { opacity: 0; transform: translateY(-8px); } }
</style>
