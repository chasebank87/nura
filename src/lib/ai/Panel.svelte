<script lang="ts">
  // Ask Nura: a non-modal drawer on the right, a full-height sheet on a phone. Answers stream in, and VoiceOver hears each
  // one once, when it is complete. Names and figures are filled in on the device; the request never carries them.
  import { listen } from "@tauri-apps/api/event";
  import { History as HistoryIcon, Plus, X } from "@lucide/svelte";
  import { onMount, tick } from "svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import Action from "./Action.svelte";
  import { waits } from "./action";
  import Composer from "./Composer.svelte";
  import Consent from "./Consent.svelte";
  import { ANSWERING, Announcer, IS_OFF, LOCKED, PANEL_WIDTH, PUBLIC_ONLY, panelWidth, plainOf, type Mode, type View } from "./copy";
  import History from "./History.svelte";
  import Message from "./Message.svelte";
  import { panel } from "./chat.svelte";
  import { encode, fromAttrs, MARKER, type Marked } from "./provenance";
  import SetList from "./SetList.svelte";

  type Delta = { conversation: string; turn: string; seq: number; text: string; done: boolean; failure: string | null };
  type Whole = { turn: string; seq: number; text: string; done: boolean };
  let { mode }: { mode: Mode } = $props();
  const uid = $props.id();

  let view = $state.raw<View | null>(null);
  let live = $state("");
  let seq = 0;
  /** When the last delta came, for the fallback read. */
  let heard = 0;
  let announced = $state("");
  let problem = $state("");
  let consenting = $state(false);
  let showing = $state<string | null>(null);
  let scroller = $state<HTMLElement>();
  const announcer = new Announcer();

  /** Copying values Nura filled in puts a marker beside the plain text, so a paste into the composer knows where they came from. */
  function copied(event: ClipboardEvent) {
    const selection = document.getSelection();
    if (!selection || selection.isCollapsed || !event.clipboardData || !scroller) return;
    const marked: Marked[] = [];
    for (const el of scroller.querySelectorAll<HTMLElement>("[data-nura-record]")) {
      if (!selection.containsNode(el, true)) continue;
      const found = fromAttrs((name) => el.getAttribute(name), el.textContent ?? "");
      if (found) marked.push(found);
    }
    if (!marked.length) return;
    event.clipboardData.setData("text/plain", selection.toString());
    event.clipboardData.setData(MARKER, encode(marked));
    event.preventDefault();
  }

  async function load(conversation: string | null) {
    if (!conversation) return void (view = null);
    try {
      const got = await call<View>("ai_messages", { conversation });
      if (panel.conversation === conversation) view = got;
      await tick();
      scroller?.scrollTo({ top: scroller.scrollHeight });
    } catch (error) {
      problem = explain(asError(error));
    }
  }
  $effect(() => void load(panel.conversation));

  function started(conversation: string, at: string) {
    panel.streaming = conversation;
    panel.stopped = null;
    live = "";
    seq = 0;
    panel.turn = at;
    void load(conversation);
    // Deltas from before this point were missed; a turn that already ended sends no more.
    void catchUp(conversation);
  }

  /** Reads the turn so far, for deltas this panel missed: before Send returned, or while it was closed. */
  async function catchUp(conversation: string) {
    const whole = await call<Whole | null>("ai_turn", { conversation }).catch(() => null);
    if (panel.streaming !== conversation) return;
    heard = Date.now();
    // The turn's thread may not have started yet; its deltas will come. The turn before it is not this one.
    if (!whole || !mine(whole.turn)) return;
    if (whole.seq > seq) { seq = whole.seq; live = whole.text; }
    if (whole.done) void finished(conversation);
  }

  /** Whether a delta or a read belongs to the turn this panel shows. Before a turn is known, any does. */
  const mine = (of: string) => !panel.turn || !of || of === panel.turn;

  /** The streamed text stays on screen until the stored answer has replaced it, so an answer never blinks out. */
  async function finished(conversation: string) {
    const turn = panel.turn;
    await load(conversation);
    // The answer is stored before the turn ends. If this read still missed it, read once more.
    if (turn && !view?.messages.some((m) => m.turn === turn && m.role === "assistant")) {
      await new Promise((r) => setTimeout(r, 300));
      await load(conversation);
    }
    if (panel.streaming === conversation && panel.turn === turn) {
      panel.streaming = null;
      live = "";
    }
    // Each stored answer is said once, by its own id: a confirmed action carries on the same turn with a new answer.
    const last = panel.conversation === conversation ? view?.messages.findLast((m) => m.role === "assistant") : undefined;
    const text = last ? announcer.done(last.id, [plainOf(last.blocks), last.notice?.copy ?? ""].filter(Boolean).join(" ")) : null;
    // A changed string is what the live region reads, once.
    if (text) announced = text.replace(/⟦[^⟧]*⟧/g, "");
  }

  onMount(() => {
    const stop = listen<Delta>("nura-ai", async ({ payload }) => {
      if (payload.conversation !== panel.streaming || !mine(payload.turn)) return;
      heard = Date.now();
      if (payload.seq <= seq) return;
      if (payload.seq !== seq + 1) return void catchUp(payload.conversation);
      seq = payload.seq;
      live += payload.text;
      if (payload.done) void finished(payload.conversation);
    });
    // An answer may have streamed on while the panel was closed.
    if (panel.streaming) void catchUp(panel.streaming);
    // A missed or refused event must not leave the answer waiting for a reopen: with nothing heard for a while,
    // the panel reads the turn so far.
    const quiet = setInterval(() => {
      if (panel.streaming && Date.now() - heard > 1500) void catchUp(panel.streaming);
    }, 1000);
    return () => { clearInterval(quiet); void stop.then((off) => off(), () => {}); };
  });

  async function again() {
    const conversation = panel.stopped;
    panel.stopped = null;
    if (!conversation) return;
    panel.conversation = conversation;
    await load(conversation);
    const asked = view?.messages.findLast((m) => m.role === "user");
    if (!asked) return;
    try {
      const done = await call<{ outcome: string; conversation?: string; turn?: string; copy?: string }>("ai_send", { message: { conversation, text: plainOf(asked.blocks), picks: [], confirm: true, public_only: false } });
      if (done.outcome === "started" && done.conversation && done.turn) started(done.conversation, done.turn);
      else if (done.copy) problem = done.copy;
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  /** An action waits for the user: its dialog opens, with the effect and the names read here. */
  const asking = $derived(!panel.streaming && waits(view?.messages.at(-1)?.notice));
  const failed = $derived(!!problem || (!!view?.messages.at(-1)?.notice && !asking));
  const mood = $derived(panel.streaming ? "think" : failed ? "worry" : "happy");
  const status = $derived(panel.streaming ? ANSWERING : failed ? "Nura hit a problem" : "Nura is ready");
  const shownText = $derived(live.replace(/⟦[^⟧]*⟧?/g, "…"));

  // The drawer's left edge drags to resize it, or takes the arrow keys. A double click puts it back.
  let windowWidth = $state(1280);
  const shown = $derived(panelWidth(panel.width, windowWidth));
  let dragging = $state(false);
  function grab(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    dragging = true;
  }
  function drag(event: PointerEvent) {
    if (!dragging) return;
    // The drawer sits 12 px from the window's right edge, so its width is the distance from there to the pointer.
    panel.resize(panelWidth(windowWidth - 12 - event.clientX, windowWidth));
  }
  function drop(event: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    (event.currentTarget as HTMLElement).releasePointerCapture(event.pointerId);
  }
  function nudge(event: KeyboardEvent) {
    const step = event.shiftKey ? 80 : 20;
    const next = { ArrowLeft: shown + step, ArrowRight: shown - step, Home: PANEL_WIDTH.max, End: PANEL_WIDTH.min }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    panel.resize(panelWidth(next, windowWidth));
  }

  function keys(event: KeyboardEvent) {
    if (event.key === "Escape" && !event.defaultPrevented) {
      event.preventDefault();
      panel.close();
    }
  }
</script>

<svelte:window bind:innerWidth={windowWidth} />
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<aside class="panel {mode}" class:dragging aria-labelledby="{uid}-title" onkeydown={keys} style:width={mode === "sheet" ? null : `${shown}px`}>
  {#if mode !== "sheet"}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="grip" role="separator" aria-orientation="vertical" aria-label="Resize Ask Nura" aria-valuemin={PANEL_WIDTH.min} aria-valuemax={panelWidth(PANEL_WIDTH.max, windowWidth)} aria-valuenow={shown} tabindex="0"
      title="Drag to resize. Double-click to reset." onpointerdown={grab} onpointermove={drag} onpointerup={drop} onpointercancel={drop} onkeydown={nudge} ondblclick={() => panel.resize(PANEL_WIDTH.start)}></div>
  {/if}
  <header>
    <span class="mascot" aria-hidden="true"><Nura {mood} size={30} /></span>
    <div class="grow">
      <h2 id="{uid}-title">Ask Nura</h2>
      <p class="text-muted-foreground text-xs">{view?.public_only ? PUBLIC_ONLY : status}</p>
    </div>
    <button type="button" class="round p2" aria-label="Conversations" aria-pressed={panel.history} onclick={() => (panel.history = !panel.history)}><HistoryIcon size={18} aria-hidden="true" /></button>
    <button type="button" class="round p3" aria-label="New conversation" onclick={() => panel.fresh()}><Plus size={18} aria-hidden="true" /></button>
    <button type="button" class="round p1" aria-label="Close Ask Nura" aria-keyshortcuts="Meta+J" onclick={() => panel.close()}><X size={18} aria-hidden="true" /></button>
  </header>

  {#if panel.enabled === false}
    <div class="body off">
      <p>{IS_OFF}</p>
      <div><Button onclick={() => (consenting = true)}>Turn on</Button></div>
    </div>
    <Consent bind:open={consenting} onturned={(on) => (panel.enabled = on)} />
  {:else if panel.history}
    <div class="body"><History /></div>
  {:else}
    <div class="body" bind:this={scroller} oncopy={copied}>
      {#if panel.stopped && panel.stopped === panel.conversation}
        <div class="note" role="status"><p>{LOCKED}</p><Button size="sm" variant="secondary" onclick={again}>Ask again</Button></div>
      {/if}
      {#if view && panel.conversation}
        {@const conversation = panel.conversation}
        {#each view.messages as m, i (m.id)}
          <Message {conversation} said={m} last={m.role === "assistant" && (i === view.messages.length - 1 || view.messages[i + 1].role === "user")} onset={(h) => (showing = h)} />
        {/each}
        <SetList {conversation} bind:handle={showing} />
        {#if asking}
          <Action {conversation} onanswered={(turn) => (turn ? started(conversation, turn) : void load(conversation))} />
        {/if}
      {/if}
      {#if panel.streaming && panel.streaming === panel.conversation}
        <p class="streaming" aria-hidden="true">{shownText}<span class="caret"></span></p>
      {/if}
      {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
      {#if panel.problem}<p class="note bad" role="alert">{panel.problem}</p>{/if}
    </div>
    <div class="foot">
      <Composer publicOnly={view?.public_only ?? false} empty={!view?.messages.length} onstarted={started} />
    </div>
  {/if}
  <div class="sr-only" aria-live="polite">{announced}</div>
</aside>

<style>
  .panel { z-index: 15; display: grid; grid-template-rows: auto minmax(0, 1fr) auto; width: 380px; background: var(--popover); box-shadow: var(--shadow-float); }
  /* The left edge: a strip to drag, with a small pebble that shows on hover, focus and while dragging. */
  .grip { position: absolute; z-index: 1; top: 28px; bottom: 28px; left: -6px; width: 14px; cursor: ew-resize; touch-action: none; }
  .grip::after { content: ""; position: absolute; top: 50%; left: 4px; width: 6px; height: 44px; translate: 0 -50%; border-radius: var(--pebble-2); background: var(--section); opacity: 0; transition: opacity 0.2s; }
  .grip:hover::after, .grip:focus-visible::after, .dragging .grip::after { opacity: 0.7; }
  .grip:focus-visible { outline: none; }
  .dragging { user-select: none; }
  .drawer, .push { position: fixed; top: max(12px, env(safe-area-inset-top)); bottom: max(12px, env(safe-area-inset-bottom)); right: max(12px, env(safe-area-inset-right)); border-radius: 28px; }
  /* A phone, or a page narrower than 700 px: a full-height sheet that keeps the composer above the keyboard. */
  .sheet { position: fixed; z-index: 30; left: 0; right: 0; top: calc(var(--vv-top, 0px) + env(safe-area-inset-top) + 8px); height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - 8px); width: auto; border-radius: 28px 28px 0 0; }
  header { display: flex; align-items: center; gap: 8px; padding: 14px 14px 10px 16px; }
  .grow { flex: 1; min-width: 0; }
  h2 { font-size: 17px; font-weight: 800; }
  .mascot { display: grid; flex: none; }
  .round { display: grid; flex: none; place-items: center; width: 40px; height: 40px; background: var(--card); color: var(--foreground); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  .round[aria-pressed="true"] { background: var(--section-soft); }
  .p1 { border-radius: var(--pebble-1); } .p2 { border-radius: var(--pebble-2); } .p3 { border-radius: var(--pebble-3); }
  .body { display: grid; gap: 16px; align-content: start; padding: 4px 16px 12px; overflow: auto; overscroll-behavior: contain; }
  .off { gap: 12px; }
  .foot { padding: 8px 16px max(14px, calc(env(safe-area-inset-bottom) + 8px)); border-top: 1px solid var(--border); }
  .streaming { white-space: pre-wrap; line-height: 1.5; }
  .caret { display: inline-block; width: 7px; height: 1em; margin-left: 2px; vertical-align: text-bottom; border-radius: 2px; background: currentColor; animation: blink 1s steps(1) infinite; }
  @keyframes blink { 50% { opacity: 0; } }
  /* Reduce Motion and "Little animations" off stop the caret, as they stop the mascot. */
  @media (prefers-reduced-motion: reduce) { .caret { animation: none; } .round { transition: none; } }
  :global(:root[data-motion="off"]) .caret { animation: none; }
  @media (pointer: coarse) { .round { width: 44px; height: 44px; } }
</style>
