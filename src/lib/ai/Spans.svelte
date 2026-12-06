<script lang="ts">
  // One line of an answer: text, bold, tokens, figures, source chips, and numbers the model wrote bare with a dotted underline.
  import type { Inline } from "./copy";
  import Token from "./Token.svelte";

  let { conversation, spans, onset, onsource }: {
    conversation: string; spans: Inline[]; onset: (handle: string) => void; onsource: (chip: { label: string; url: string | null }) => void;
  } = $props();
</script>

{#each spans as s, i (i)}
  {#if s.kind === "text"}<span class:font-bold={s.bold}>{s.text}</span>
  {:else if s.kind === "token"}<Token {conversation} token={s.token} bold={s.bold} {onset} />
  {:else if s.kind === "figure"}<span class:font-bold={s.bold} title={s.figure.period}>{s.figure.text}</span>
  {:else if s.kind === "source"}<button type="button" class="source" onclick={() => onsource(s.chip)}>{s.chip.label}</button>
  {:else}
    {@const label = s.label}
    <span class="unchecked" class:font-bold={s.bold} title={label}>{s.text}<span class="sr-only"> ({label})</span></span>
  {/if}
{/each}

<style>
  .unchecked { text-decoration: underline dotted; text-underline-offset: 3px; text-decoration-thickness: 1.5px; cursor: help; }
  .source { display: inline-flex; align-items: center; margin: 0 2px; padding: 0 10px; min-height: 26px; border-radius: 99px; background: var(--secondary); font-size: 12.5px; font-weight: 700; vertical-align: baseline; }
  @media (pointer: coarse) { .source { min-height: 36px; } }
</style>
