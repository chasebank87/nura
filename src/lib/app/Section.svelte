<script lang="ts" generics="T">
  import { page } from "$app/state";
  import type { Snippet } from "svelte";
  import { Button } from "$lib/components/ui/button";
  import Empty from "./Empty.svelte";
  import type { Loaded } from "./load.svelte";
  import { sectionOf } from "./places";
  // One failed section never takes the rest of the page down.
  let { from, children }: { from: Loaded<T>; children: Snippet<[T]> } = $props();

  const gone = $derived(from.code === "not_found");
  // When the whole page failed, this is all there is, so it carries the title and a way back.
  const alone = $derived(!!from.problem && !document.querySelector("main h1"));
  const back = $derived(sectionOf(page.url.pathname));
</script>

{#if from.data !== undefined}
  {#if from.problem}<p class="note bad" role="alert">This part may be out of date. {from.problem}
    {#if gone}<a class="underline" href={back.to}>Back to {back.name}</a>{:else}<button type="button" class="underline" onclick={from.reload}>Try again</button>{/if}</p>{/if}
  {@render children(from.data)}
{:else if from.problem}
  <section class="card" role="alert">
    <Empty mood="worry" title={gone ? "This record no longer exists" : "This part didn't load"} detail={gone ? "It may have been moved to Trash or removed for good." : from.problem} heading={alone ? "h1" : "h2"}>
      {#if !gone}<Button onclick={from.reload}>Try again</Button>{/if}
      {#if alone}<Button variant={gone ? "default" : "secondary"} href={back.to}>Back to {back.name}</Button>{/if}
    </Empty>
  </section>
{:else}
  <div class="loading" role="status"><span class="sr-only">Loading</span><i class="bone h-40"></i><i class="bone h-24 w-2/3"></i></div>
{/if}

<style>
  /* Fast loads never flash this. */
  .loading { display: grid; gap: 14px; opacity: 0; animation: show 0s 0.3s forwards; }
  @keyframes show { to { opacity: 1; } }
</style>
