<script lang="ts">
  import { onMount } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist";
  import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
  import { ChevronLeft, ChevronRight, Maximize2, Minimize2 } from "@lucide/svelte";
  import { Button } from "$lib/components/ui/button";

  let { data, name, onfail }: { data: ArrayBuffer; name: string; onfail: (why: string) => void } = $props();

  const LEAST = 0.5;
  const MOST = 3;
  // Touch screens pinch to zoom, swipe between pages and can fill the screen. The Mac keeps its buttons and keys.
  const touch = new MediaQuery("pointer: coarse");
  let full = $state(false);
  let box = $state<HTMLElement>();
  let canvas = $state<HTMLCanvasElement>();
  let width = $state(0);
  let zoom = $state(1);
  let number = $state(1);
  let pages = $state(0);
  let words = $state("");
  // How far a pinch has gone. The page redraws at the new zoom once the fingers lift.
  let pinch = $state(1);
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
    else if (event.key === "Escape" && full) full = false;
    else return;
    event.preventDefault();
  }

  function turnTo(next: number) {
    if (next < 1 || next > pages || next === number) return;
    number = next;
    // A swiped page starts at its top. The Mac keeps its place, as it always has.
    if (touch.current) box?.scrollTo({ top: 0, left: 0 });
  }

  // Two fingers zoom around the point between them. One quick sideways stroke turns the page while the page fits the width.
  function gestures(page: HTMLElement) {
    let start: { x: number; y: number; at: number } | null = null;
    let spread = 0;
    let last = 1;
    const gap = (t: TouchList) => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
    const down = (event: TouchEvent) => {
      if (event.touches.length === 2) {
        start = null;
        spread = gap(event.touches);
        last = 1;
      } else if (event.touches.length === 1) {
        start = { x: event.touches[0].clientX, y: event.touches[0].clientY, at: performance.now() };
      }
    };
    const move = (event: TouchEvent) => {
      if (event.touches.length !== 2 || !spread) return;
      event.preventDefault();
      const wanted = Math.min(MOST / zoom, Math.max(LEAST / zoom, gap(event.touches) / spread));
      const rect = page.getBoundingClientRect();
      const midX = (event.touches[0].clientX + event.touches[1].clientX) / 2 - rect.left;
      const midY = (event.touches[0].clientY + event.touches[1].clientY) / 2 - rect.top;
      const by = wanted / last;
      last = wanted;
      pinch = wanted;
      // Keep the point between the fingers under them.
      requestAnimationFrame(() => {
        page.scrollLeft = (page.scrollLeft + midX) * by - midX;
        page.scrollTop = (page.scrollTop + midY) * by - midY;
      });
    };
    const up = (event: TouchEvent) => {
      if (spread && event.touches.length < 2) {
        spread = 0;
        zoom = Math.min(MOST, Math.max(LEAST, Math.round(zoom * pinch * 100) / 100));
        pinch = 1;
        return;
      }
      if (!start || event.touches.length) return;
      const lift = event.changedTouches[0];
      const dx = lift.clientX - start.x;
      const dy = lift.clientY - start.y;
      const quick = performance.now() - start.at < 600;
      start = null;
      const fits = page.scrollWidth <= page.clientWidth + 1;
      if (fits && quick && Math.abs(dx) > 50 && Math.abs(dx) > Math.abs(dy) * 1.5) turnTo(number + (dx < 0 ? 1 : -1));
    };
    page.addEventListener("touchstart", down, { passive: true });
    page.addEventListener("touchmove", move, { passive: false });
    page.addEventListener("touchend", up, { passive: true });
    page.addEventListener("touchcancel", up, { passive: true });
    return () => {
      page.removeEventListener("touchstart", down);
      page.removeEventListener("touchmove", move);
      page.removeEventListener("touchend", up);
      page.removeEventListener("touchcancel", up);
    };
  }
</script>

<div class="viewer" class:full>
<div class="bar mb-3 flex flex-wrap items-center gap-2">
  <Button variant="secondary" disabled={number <= 1} onclick={() => turnTo(number - 1)}>{#if touch.current}<ChevronLeft /><span class="sr-only">Previous page</span>{:else}Previous page{/if}</Button>
  <span role="status">{pages ? `Page ${number} of ${pages.toLocaleString()}` : "Opening"}</span>
  <Button variant="secondary" disabled={number >= pages} onclick={() => turnTo(number + 1)}>{#if touch.current}<ChevronRight /><span class="sr-only">Next page</span>{:else}Next page{/if}</Button>
  <span class="ml-auto flex gap-1">
    {#if touch.current}
      <Button variant="ghost" onclick={() => (full = !full)}>{#if full}<Minimize2 /><span class="sr-only">Close full screen</span>{:else}<Maximize2 /><span class="sr-only">Full screen</span>{/if}</Button>
    {:else}
      <Button variant="ghost" disabled={zoom <= LEAST} onclick={() => (zoom -= 0.25)}>Zoom out</Button>
      <Button variant="ghost" disabled={zoom >= MOST} onclick={() => (zoom += 0.25)}>Zoom in</Button>
    {/if}
  </span>
</div>
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div class="page" bind:this={box} bind:clientWidth={width} role="region" aria-label="{name}, page {number}" tabindex="0" onkeydown={keys} {@attach gestures}>
  <canvas bind:this={canvas} style:width="{zoom * pinch * 100}%" aria-hidden="true"></canvas>
  <p class="sr-only">{words}</p>
</div>
{#if touch.current && !full && pages > 1}<p class="text-muted-foreground mt-2 text-sm">Pinch to zoom. Swipe sideways to turn the page.</p>{/if}
</div>

<style>
  .page { max-height: 70vh; overflow: auto; border-radius: 18px; background: #fff; }
  canvas { display: block; }
  @media (pointer: coarse) {
    /* One finger scrolls. Two fingers belong to the pinch above, so the whole app doesn't zoom. */
    .page { touch-action: pan-x pan-y; overscroll-behavior: contain; }
    /* Full screen covers the app, tab bar included, and keeps clear of the notch and the home indicator. */
    .full { position: fixed; inset: 0; z-index: 40; display: flex; flex-direction: column; padding: calc(env(safe-area-inset-top) + 8px) 12px calc(env(safe-area-inset-bottom) + 8px); background: var(--background); }
    .full .page { flex: 1; max-height: none; }
  }
</style>
