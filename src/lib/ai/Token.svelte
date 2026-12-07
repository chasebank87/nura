<script lang="ts">
  // One token, filled in on the device by `ai_render_token`. Each value goes into a plain text node: never parsed, never scanned again.
  // A value carries where it came from, so copying it marks the pasteboard (tools.md §3.4 rule 6). A bare set handle opens the local list.
  import { call } from "$lib/app/call";
  import Comparison from "./Comparison.svelte";
  import { setButton } from "./copy";
  import { leave } from "./leave";
  import { attrs, type Provenance } from "./provenance";

  type Piece = { text: string; source: Provenance | null };
  type Rendered =
    | { kind: "value"; text: string; source: Provenance | null }
    | { kind: "masked"; text: string; reveal: string; href: string }
    | { kind: "list"; items: Piece[]; more: string | null; set: string }
    | { kind: "set_link"; text: string; set: string }
    | { kind: "tap"; text: string }
    | { kind: "figure"; figure: { text: string } }
    | { kind: "source"; chip: { label: string } }
    | { kind: "review"; text: string; href: string }
    | { kind: "comparison"; id: string }
    | { kind: "in_trash" | "missing" | "elsewhere" | "refused"; text: string };
  let { conversation, token, bold = false, onset }: { conversation: string; token: string; bold?: boolean; onset: (handle: string) => void } = $props();

  const bare = $derived(/^s_[a-z2-7]{6}$/.test(token) ? token : "");
  let shown = $state.raw<Rendered | null>(null);
  let reveal = $state(false);

  $effect(() => {
    if (bare) return;
    const asked = token;
    const tapped = reveal;
    shown = null;
    call<Rendered>("ai_render_token", { conversation, token: asked, reveal: tapped }).then(
      (r) => { if (asked === token) shown = r; },
      () => { if (asked === token) shown = { kind: "refused", text: "Nura can't show that" }; },
    );
  });
</script>

{#if bare}
  <button type="button" class="see" onclick={() => onset(bare)}>{setButton(null)}</button>
{:else if !shown}
  <span class="text-muted-foreground">…</span>
{:else if shown.kind === "value"}
  <span class="filled" class:font-bold={bold} {...attrs(shown.source)}>{shown.text}</span>
{:else if shown.kind === "figure"}
  <span class:font-bold={bold}>{shown.figure.text}</span>
{:else if shown.kind === "masked"}
  {@const href = shown.href}
  <span class:font-bold={bold}>{shown.text}</span>
  <button type="button" class="link" onclick={() => leave(href)}>{shown.reveal}</button>
{:else if shown.kind === "list"}
  {@const set = shown.set}
  {#each shown.items as item, i (i)}{#if i > 0}<span>, </span>{/if}<span class="filled" class:font-bold={bold} {...attrs(item.source)}>{item.text}</span>{/each}
  {#if shown.more}<span> </span><button type="button" class="link" onclick={() => onset(set)}>{shown.more}</button>{/if}
{:else if shown.kind === "set_link"}
  {@const set = shown.set}
  <button type="button" class="link" onclick={() => onset(set)}>{shown.text}</button>
{:else if shown.kind === "tap"}
  <button type="button" class="tap" onclick={() => (reveal = true)}>{shown.text}</button>
{:else if shown.kind === "source"}
  <span>{shown.chip.label}</span>
{:else if shown.kind === "review"}
  {@const href = shown.href}
  <button type="button" class="see" onclick={() => leave(href)}>{shown.text}</button>
{:else if shown.kind === "comparison"}
  <Comparison id={shown.id} />
{:else}
  <span class="text-muted-foreground italic">{shown.text}</span>
{/if}

<style>
  .filled { border-bottom: 1px dotted color-mix(in oklab, var(--foreground) 35%, transparent); }
  .see { display: inline-flex; align-items: center; min-height: 32px; padding: 2px 12px; border-radius: var(--pebble-3); background: var(--section-soft); color: var(--foreground); font-weight: 700; }
  .link { min-height: 28px; text-decoration: underline; font-weight: 700; }
  .tap { display: inline-flex; align-items: center; min-height: 28px; padding: 0 10px; border-radius: var(--pebble-2); background: var(--muted); font-weight: 700; font-size: 13px; }
  @media (pointer: coarse) { .see, .link, .tap { min-height: 44px; } }
</style>
