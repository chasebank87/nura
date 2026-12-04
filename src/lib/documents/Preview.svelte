<script lang="ts">
  import { onDestroy } from "svelte";
  import { asError } from "$lib/app/call";
  import Empty from "$lib/app/Empty.svelte";
  import { Button } from "$lib/components/ui/button";
  import { documents, group, size, why, type Version } from "./api";
  import Pdf from "./Pdf.svelte";
  import { json, markdown } from "./render";

  // Everything stays in memory. Nothing here opens a link, runs a script or loads from outside the app.
  let { version, name, onexport }: { version: Version; name: string; onexport: () => void } = $props();

  let problem = $state("");
  let damaged = $state(false);
  let url = $state("");
  let pdf = $state.raw<ArrayBuffer>();
  let text = $state<string>();
  let html = $state("");
  let note = $state("");
  let turn = 0;

  function clear() {
    if (url) URL.revokeObjectURL(url);
    [url, pdf, text, html, note, problem, damaged] = ["", undefined, undefined, "", "", "", false];
  }
  onDestroy(() => {
    turn++;
    clear();
  });

  async function load({ id, mime }: Version) {
    const mine = ++turn;
    clear();
    if (group(mime) === "Other") return void (problem = "There is no preview for this kind of file.");
    let data: ArrayBuffer;
    try {
      data = await documents.read(id);
    } catch (error) {
      if (mine !== turn) return;
      const { code } = asError(error);
      damaged = code === "damaged";
      problem = code === "invalid" ? "This file is too big to show here." : why(error);
      return;
    }
    if (mine !== turn) return;
    if (mime === "application/pdf") pdf = data;
    else if (mime.startsWith("image/")) url = URL.createObjectURL(new Blob([data], { type: mime }));
    else {
      const source = new TextDecoder().decode(data);
      if (mime === "text/markdown") html = markdown(source) || "<p></p>";
      else if (mime === "application/json") {
        const pretty = json(source);
        text = pretty ?? source;
        if (pretty === null) note = "This isn't valid JSON, so it is shown as plain text.";
      } else text = source;
    }
  }
  const key = $derived(version.id);
  $effect(() => {
    void key;
    void load({ ...version });
  });
</script>

<section class="card" aria-label="Preview">
  {#if problem}
    <div role={damaged ? "alert" : undefined}>
      <Empty mood={damaged ? "worry" : "happy"} title={damaged ? "This file is damaged" : "No preview"} detail="{problem}{damaged ? ' A backup may still have a good copy.' : ` ${size(version.size)}.`}">
        {#if !damaged}<Button onclick={onexport}>Export a copy</Button>{/if}
      </Empty>
    </div>
  {:else if pdf}
    {#key pdf}<Pdf data={pdf} {name} onfail={(reason) => { pdf = undefined; problem = reason; }} />{/key}
  {:else if url}
    <img src={url} alt={name} onerror={() => { clear(); problem = "This image can't be shown."; }} />
  {:else if html}
    <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitized in render.ts -->
    <div class="reading">{@html html}</div>
  {:else if text !== undefined}
    {#if note}<p class="text-muted-foreground mb-2 text-sm">{note}</p>{/if}
    {#if text === ""}<p class="text-muted-foreground">This file is empty.</p>{/if}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <pre tabindex="0" aria-label={name}>{text}</pre>
  {:else}<p role="status">Opening</p>{/if}
</section>

<style>
  img { display: block; max-width: 100%; max-height: 72vh; margin: 0 auto; border-radius: 14px; }
  pre { max-height: 70vh; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; font: 13.5px/1.55 ui-monospace, monospace; user-select: text; }
  .reading { max-height: 70vh; overflow: auto; overflow-wrap: anywhere; line-height: 1.6; user-select: text; }
  .reading :global(:is(h1, h2, h3, h4, h5, h6)) { margin: 14px 0 6px; font-weight: 800; }
  .reading :global(h1) { font-size: 24px; }
  .reading :global(:is(p, ul, ol, pre, table, blockquote)) { margin: 8px 0; }
  .reading :global(ul) { list-style: disc; padding-left: 22px; }
  .reading :global(ol) { list-style: decimal; padding-left: 22px; }
  .reading :global(blockquote) { padding-left: 14px; border-left: 4px solid var(--section); }
  .reading :global(:is(td, th)) { padding: 4px 10px; border: 1px solid var(--border); text-align: left; }
</style>
