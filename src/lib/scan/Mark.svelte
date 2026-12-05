<script lang="ts">
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { explainScan, scan, type Line, type Manual, type Page } from "./api";
  import { Pictures } from "./pictures.svelte";
  // The user shows where columns end and which lines start a record.
  let { page, number, onclose, ondone }: { page: Page; number: number; onclose: () => void; ondone: () => void } = $props();

  const pictures = new Pictures(2);
  let lines = $state.raw<Line[]>([]);
  let dividers = $state<number[]>([]);
  let starts = $state<number[]>([]);
  let heading = $state<number | null>(null);
  let problem = $state("");
  let busy = $state(false);
  let had = $state(false);
  let sheet = $state<HTMLDivElement>();
  let held = $state<number | null>(null);
  const url = $derived(pictures.get(page));
  const ratio = $derived((page.height ?? 1) / (page.width ?? 1));
  $effect(() => void pictures.want(page));

  $effect(() => {
    void scan.lines(page.id).then(([found, before]) => {
      lines = found;
      had = !!before;
      if (before) { dividers = before.dividers; starts = before.starts; heading = before.heading; return; }
      // A first idea: lines that begin at the left start a record.
      const left = Math.min(...found.map((l) => l.words[0]?.x ?? 1));
      starts = found.flatMap((l, i) => ((l.words[0]?.x ?? 1) - left < 0.03 ? [i] : []));
    }, (error) => (problem = explainScan(error)));
  });

  const clamp = (n: number) => Math.min(0.99, Math.max(0.01, n));
  const at = (event: PointerEvent | MouseEvent) => { const box = sheet!.getBoundingClientRect(); return clamp((event.clientX - box.x) / box.width); };
  function move(i: number, by: number) { dividers[i] = clamp(dividers[i] + by); }
  function keys(event: KeyboardEvent, i: number) {
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") { event.preventDefault(); move(i, (event.key === "ArrowLeft" ? -1 : 1) * (event.shiftKey ? 0.02 : 0.004)); }
    if (event.key === "Delete" || event.key === "Backspace") { event.preventDefault(); dividers = dividers.filter((_, n) => n !== i); }
  }
  /** In the middle of the widest space that no column line divides yet. */
  function addLine() {
    const edges = [0, ...dividers.toSorted((a, b) => a - b), 1];
    const widest = edges.slice(1).reduce((best, e, i) => (e - edges[i] > edges[best + 1] - edges[best] ? i : best), 0);
    dividers = [...dividers, (edges[widest] + edges[widest + 1]) / 2];
  }
  const toggle = (i: number, on: boolean) => (starts = on ? [...starts, i] : starts.filter((s) => s !== i));

  async function save(manual: Manual | null) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      await scan.mark(page.id, manual);
      ondone();
    } catch (error) {
      problem = explainScan(error);
    } finally {
      busy = false;
    }
  }
</script>

<section class="card grid gap-4">
  <div class="flex flex-wrap items-center gap-2">
    <h2 class="mr-auto">Mark page {number} by hand</h2>
    <Button variant="ghost" onclick={onclose}>Cancel</Button>
    {#if had}<Button variant="secondary" disabled={busy} onclick={() => save(null)}>Let Nura look again</Button>{/if}
    <Button disabled={busy || starts.length === 0} onclick={() => save({ dividers, starts, heading })}>Use {plural(starts.length, "record")}</Button>
  </div>
  {#if problem}<p class="problem text-destructive" role="alert">{problem}</p>{/if}
  <div class="both">
    <div class="grid gap-2">
      <div class="flex flex-wrap items-center gap-2"><Button variant="secondary" size="sm" onclick={addLine}>Add a column line</Button><span class="text-muted-foreground text-sm">Click the page to add one there. Drag a line, or use the arrow keys. Delete removes it.</span></div>
      <div class="scroll">
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -- the button above does the same -->
        <div class="sheet" bind:this={sheet} style="aspect-ratio:{1 / ratio}" onclick={(e) => { if (e.target instanceof HTMLImageElement) dividers = [...dividers, at(e)]; }}
          onpointermove={(e) => { if (held !== null) dividers[held] = at(e); }} onpointerup={() => (held = null)}>
          {#if url}<img src={url} alt="Page {number}" draggable="false" />{/if}
          {#each lines as l, i (i)}{#if starts.includes(i)}<i class="start" style="top:{((l.y - 0.012) / ratio) * 100}%;height:{(0.024 / ratio) * 100}%"></i>{/if}{/each}
          {#each page.hidden as [x, y, w, h], i (i)}<i class="cover" style="left:{x * 100}%;top:{(y / ratio) * 100}%;width:{w * 100}%;height:{(h / ratio) * 100}%"></i>{/each}
          {#each dividers as d, i (i)}
            <button type="button" class="divider" role="slider" aria-label="Column line {i + 1}" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(d * 100)} style="left:{d * 100}%"
              onpointerdown={(e) => { e.preventDefault(); (e.currentTarget as HTMLElement).focus(); held = i; }} onkeydown={(e) => keys(e, i)}></button>
          {/each}
        </div>
      </div>
    </div>
    <div class="grid content-start gap-2">
      <h2>Which lines start a record?</h2>
      <p class="text-muted-foreground text-sm">A line without a tick joins the record above it.</p>
      <div class="flex gap-2"><button type="button" class="pill" onclick={() => (starts = lines.map((_, i) => i))}>Tick all</button><button type="button" class="pill" onclick={() => (starts = [])}>Untick all</button></div>
      <ul class="grid max-h-[50vh] gap-1 overflow-auto p-1">{#each lines as l, i (i)}<li><label class="flex items-center gap-3 text-sm"><input type="checkbox" class="tick" checked={starts.includes(i)} disabled={heading === i} onchange={(e) => toggle(i, e.currentTarget.checked)} /><span class="truncate">{l.text}</span></label></li>{/each}</ul>
      <label class="grid gap-1 text-sm font-semibold">Line with the column names
        <select class="select" value={heading === null ? "" : String(heading)} onchange={(e) => { heading = e.currentTarget.value === "" ? null : Number(e.currentTarget.value); starts = starts.filter((s) => s !== heading); }}>
          <option value="">There is none</option>{#each lines as l, i (i)}<option value={String(i)}>{l.text.slice(0, 60)}</option>{/each}
        </select></label>
    </div>
  </div>
</section>

<style>
  .both { display: grid; grid-template-columns: minmax(0, 1.5fr) minmax(0, 1fr); gap: 18px; align-items: start; }
  .scroll { max-height: calc(100dvh - 300px); overflow: auto; border-radius: 20px; background: var(--muted); }
  .sheet { position: relative; background: #fff; cursor: copy; touch-action: none; }
  img { display: block; width: 100%; height: 100%; }
  .start { position: absolute; left: 0; width: 100%; background: #c14d9b24; border-left: 5px solid #a53782; pointer-events: none; }
  .cover { position: absolute; background: #352d48; border-radius: 4px; pointer-events: none; }
  .divider { position: absolute; top: 0; bottom: 0; width: 14px; margin-left: -7px; cursor: col-resize; background: linear-gradient(#a53782, #a53782) center / 3px 100% no-repeat; }
  .divider:focus-visible { background: linear-gradient(#2f5bc0, #2f5bc0) center / 5px 100% no-repeat; }
  @container page (width < 736px) { .both { grid-template-columns: minmax(0, 1fr); } }
</style>
