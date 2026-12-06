<script lang="ts">
  // One message in the panel. An answer has its text with tokens filled in locally, its charts and lists, "How I got this",
  // what was sent with a View of the exact JSON, the cost and the footer.
  import { call } from "$lib/app/call";
  import * as Dialog from "$lib/components/ui/dialog";
  import ChartBox from "./ChartBox.svelte";
  import { CAPTION, FOOTER, OTHER_DEVICE, setButton, toolName, type Said } from "./copy";
  import { costText, sentLine, type Answer } from "./sent";
  import ShowBox from "./ShowBox.svelte";
  import Spans from "./Spans.svelte";

  let { conversation, said, last, onset }: { conversation: string; said: Said; last: boolean; onset: (handle: string) => void } = $props();

  let answer = $state.raw<Answer | null>(null);
  let viewing = $state(false);
  let bodies = $state.raw<string[]>([]);
  let source = $state.raw<{ label: string; url: string | null } | null>(null);
  $effect(() => {
    if (!last || said.role !== "assistant" || !said.turn) return;
    void call<Answer>("ai_sent_answer", { turn: said.turn }).then((a) => (answer = a), () => (answer = null));
  });
  const here = $derived(answer?.requests.filter((r) => !r.other_device) ?? []);

  async function view() {
    viewing = true;
    const all = await Promise.all(here.map((r) => call<string | null>("ai_sent_body", { id: r.id }).catch(() => null)));
    bodies = all.map((b) => {
      if (!b) return "This request had no body. Nothing was sent.";
      try {
        return JSON.stringify(JSON.parse(b), null, 2);
      } catch {
        return b;
      }
    });
  }
</script>

<article class="said {said.role}">
  {#each said.blocks as b, i (i)}
    {#if b.kind === "paragraph"}<p><Spans {conversation} spans={b.spans} {onset} onsource={(c) => (source = c)} /></p>
    {:else if b.kind === "list"}
      <svelte:element this={b.ordered ? "ol" : "ul"} class={b.ordered ? "list-decimal pl-5" : "list-disc pl-5"}>
        {#each b.items as item, j (j)}<li><Spans {conversation} spans={item} {onset} onsource={(c) => (source = c)} /></li>{/each}
      </svelte:element>
    {:else}
      <div class="overflow-x-auto"><table class="text-sm">
        <tbody>{#each b.rows as row, j (j)}<tr>{#each row as cell, k (k)}<td><Spans {conversation} spans={cell} {onset} onsource={(c) => (source = c)} /></td>{/each}</tr>{/each}</tbody>
      </table></div>
    {/if}
  {/each}
  {#if said.notice}<p class="note bad" role="alert">{said.notice.copy}</p>{/if}
  {#each said.charts as ch (ch)}<ChartBox {conversation} handle={ch} />{/each}
  {#each said.shows ?? [] as call (call)}<ShowBox {conversation} {call} />{/each}
  {#if said.sets.length}
    <div class="flex flex-wrap gap-2">{#each said.sets as s (s)}<button type="button" class="see" onclick={() => onset(s)}>{setButton(null)}</button>{/each}</div>
  {/if}
  {#if said.tools.length}
    <details class="how">
      <summary>How I got this</summary>
      <ul class="text-muted-foreground list-disc pl-5 text-sm">{#each said.tools as t, i (i)}<li>{toolName(t)}</li>{/each}</ul>
      {#if said.charts.length}<p class="text-muted-foreground text-sm">{CAPTION}</p>{/if}
    </details>
  {/if}
  {#if last && said.role === "assistant" && answer}
    <div class="meta text-muted-foreground text-xs">
      {#if here.length}
        <span>{sentLine(here.reduce((n, r) => n + r.bytes, 0))} · <button type="button" class="link" onclick={view}>View</button></span>
        <span>{costText(answer.cost)}</span>
      {:else}
        <span>{OTHER_DEVICE}</span>
      {/if}
    </div>
    <p class="footer text-muted-foreground text-xs">{FOOTER}</p>
  {/if}
</article>

<Dialog.Root bind:open={viewing}>
  <Dialog.Content class="sm:max-w-2xl">
    <Dialog.Header><Dialog.Title>Sent to OpenRouter</Dialog.Title><Dialog.Description>The exact requests for this answer, as they left this device.</Dialog.Description></Dialog.Header>
    {#each bodies as body, i (i)}<pre class="body">{body}</pre>{/each}
  </Dialog.Content>
</Dialog.Root>

<Dialog.Root bind:open={() => source !== null, (open) => { if (!open) source = null; }}>
  <Dialog.Content>
    <Dialog.Header><Dialog.Title>{source?.label}</Dialog.Title><Dialog.Description>Where this came from.</Dialog.Description></Dialog.Header>
    {#if source?.url}<p class="break-all text-sm select-all">{source.url}</p>{:else}<p class="text-sm">From your own data on this device.</p>{/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  .said { display: grid; gap: 8px; line-height: 1.5; }
  .user { justify-self: end; max-width: 85%; padding: 10px 14px; border-radius: 22px 22px 6px 22px; background: var(--section-soft); }
  .how summary { font-size: 13px; font-weight: 700; color: var(--muted-foreground); }
  .meta { display: flex; flex-wrap: wrap; gap: 4px 12px; align-items: center; }
  .link { min-height: 32px; text-decoration: underline; font-weight: 700; color: var(--foreground); }
  .see { min-height: 36px; padding: 0 14px; border-radius: var(--pebble-3); background: var(--section-soft); font-weight: 700; font-size: 14px; }
  .body { max-height: 50vh; overflow: auto; padding: 12px; border-radius: 16px; background: var(--muted); font-size: 12px; white-space: pre-wrap; word-break: break-word; }
  td { padding: 4px 8px; vertical-align: top; }
  @media (pointer: coarse) { .link, .see { min-height: 44px; } }
</style>
