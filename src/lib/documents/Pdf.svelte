<script lang="ts">
  import { onMount } from "svelte";
  import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist";
  import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
  import { Button } from "$lib/components/ui/button";

  let { data, name, onfail }: { data: ArrayBuffer; name: string; onfail: (why: string) => void } = $props();

  let canvas = $state<HTMLCanvasElement>();
  let width = $state(0);
  let zoom = $state(1);
  let number = $state(1);
  let pages = $state(0);
  let words = $state("");
  let pdf = $state.raw<PDFDocumentProxy>();
  let drawing: RenderTask | undefined;
  let turn = 0;

  onMount(() => {
    let stop = () => {};
    let gone = false;
    void (async () => {
      const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
      if (gone) return;
      // The worker and decoders come from the app itself. Pages are only painted, so scripts, forms and links
      // in the file do nothing.
      const port = new Worker(workerUrl, { type: "module" });
      const worker = pdfjs.PDFWorker.create({ port });
      const here = `${location.origin}/pdfjs/`;
      const task = pdfjs.getDocument({
        data: new Uint8Array(data.slice(0)), worker, useWasm: false, enableXfa: false, useWorkerFetch: false,
        wasmUrl: `${here}decoders/`, cMapUrl: `${here}cmaps/`, cMapPacked: true, useSystemFonts: true,
      });
      stop = () => {
        void task.destroy().catch(() => {});
        worker.destroy();
        port.terminate();
      };
      try {
        const opened = await task.promise;
        if (gone) return;
        pages = opened.numPages;
        pdf = opened;
      } catch (error) {
        if (!gone) onfail((error as Error)?.name === "PasswordException" ? "This PDF has its own password, so it can't be shown here." : "This PDF can't be shown. It may be incomplete.");
      }
    })();
    return () => {
      gone = true;
      drawing?.cancel();
      stop();
    };
  });

  $effect(() => {
    const [file, at, target, space, scale] = [pdf, number, canvas, width, zoom];
    if (!file || !target || !space) return;
    const mine = ++turn;
    void (async () => {
      drawing?.cancel();
      try {
        const page = await file.getPage(at);
        const base = page.getViewport({ scale: 1 });
        let wanted = ((space / base.width) * scale) * devicePixelRatio;
        // A huge page must not ask for a huge canvas.
        wanted = Math.min(wanted, Math.sqrt(16_000_000 / (base.width * base.height)));
        if (mine !== turn) return;
        const viewport = page.getViewport({ scale: wanted });
        target.width = Math.max(1, Math.floor(viewport.width));
        target.height = Math.max(1, Math.floor(viewport.height));
        drawing = page.render({ canvas: target, viewport });
        await drawing.promise;
        const content = await page.getTextContent();
        if (mine === turn) words = content.items.map((i) => ("str" in i ? i.str : "")).join(" ");
      } catch (error) {
        if (mine === turn && (error as Error)?.name !== "RenderingCancelledException") words = "This page can't be shown.";
      }
    })();
  });

  function keys(event: KeyboardEvent) {
    if (event.key === "PageDown" || event.key === "ArrowRight") number = Math.min(pages, number + 1);
    else if (event.key === "PageUp" || event.key === "ArrowLeft") number = Math.max(1, number - 1);
    else return;
    event.preventDefault();
  }
</script>

<div class="mb-3 flex flex-wrap items-center gap-2">
  <Button variant="secondary" disabled={number <= 1} onclick={() => number--}>Previous page</Button>
  <span role="status">{pages ? `Page ${number} of ${pages.toLocaleString()}` : "Opening"}</span>
  <Button variant="secondary" disabled={number >= pages} onclick={() => number++}>Next page</Button>
  <span class="ml-auto flex gap-1">
    <Button variant="ghost" disabled={zoom <= 0.5} onclick={() => (zoom -= 0.25)}>Zoom out</Button>
    <Button variant="ghost" disabled={zoom >= 3} onclick={() => (zoom += 0.25)}>Zoom in</Button>
  </span>
</div>
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div class="page" bind:clientWidth={width} role="region" aria-label="{name}, page {number}" tabindex="0" onkeydown={keys}>
  <canvas bind:this={canvas} style:width="{zoom * 100}%" aria-hidden="true"></canvas>
  <p class="sr-only">{words}</p>
</div>

<style>
  .page { max-height: 70vh; overflow: auto; border-radius: 18px; background: #fff; }
  canvas { display: block; }
</style>
