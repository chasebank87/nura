<script lang="ts">
  import type { Snippet } from "svelte";
  import Nura, { type Mood, type Prop } from "$lib/nura/Nura.svelte";
  let { title, detail = "", mood = "wave", prop = null, heading = "h2", children }: { title: string; detail?: string; mood?: Mood; prop?: Prop; heading?: "h1" | "h2"; children?: Snippet } = $props();
</script>

<div class="grid justify-items-center gap-2 p-8 text-center">
  <Nura {mood} {prop} size={130} />
  <svelte:element this={heading}>{title}</svelte:element>
  {#if detail}<p class="text-muted-foreground">{detail}</p>{/if}
  {#if children}<div class="mt-2 flex flex-wrap justify-center gap-2">{@render children()}</div>{/if}
</div>
