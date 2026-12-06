<script lang="ts">
  // One record token, filled in on the device by `ai_render_token`. The value goes into a plain text node: never parsed, never scanned again.
  // A set token opens the local list instead, since the model never saw who is in it.
  import { call } from "$lib/app/call";
  import { setButton } from "./copy";

  type Rendered = { kind: "value"; text: string } | { kind: "figure"; figure: { text: string } } | { kind: "source"; chip: { label: string } } | { kind: "in_trash" | "missing" | "refused"; text: string };
  let { conversation, token, bold = false, onset }: { conversation: string; token: string; bold?: boolean; onset: (handle: string) => void } = $props();

  const set = $derived(token.startsWith("s_") ? token.split(/[.#]/)[0] : "");
  let shown = $state.raw<Rendered | null>(null);
  $effect(() => {
    if (set) return;
    const asked = token;
    shown = null;
    call<Rendered>("ai_render_token", { conversation, token: asked }).then(
      (r) => { if (asked === token) shown = r; },
      () => { if (asked === token) shown = { kind: "refused", text: "Nura can't show that" }; },
    );
  });
  const text = $derived(!shown ? "" : shown.kind === "value" ? shown.text : shown.kind === "figure" ? shown.figure.text : shown.kind === "source" ? shown.chip.label : shown.text);
</script>

{#if set}
  <button type="button" class="see" onclick={() => onset(set)}>{setButton(null)}</button>
{:else if !shown}
  <span class="text-muted-foreground">…</span>
{:else if shown.kind === "value" || shown.kind === "figure"}
  <span class:font-bold={bold}>{text}</span>
{:else}
  <span class="text-muted-foreground italic">{text}</span>
{/if}

<style>
  .see { display: inline-flex; align-items: center; min-height: 32px; padding: 2px 12px; border-radius: var(--pebble-3); background: var(--section-soft); color: var(--foreground); font-weight: 700; }
  @media (pointer: coarse) { .see { min-height: 44px; } }
</style>
