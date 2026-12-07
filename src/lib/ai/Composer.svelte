<script lang="ts">
  // The composer. @ picks a client from the vault and puts a chip in the text; the client's name never goes into the message.
  // Rust redacts what is typed before anything is stored or sent: its swaps, prompts and blocks show above Send.
  import { asError, call, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import { ANSWERING, chipLabel, chipsIn, HINT, mentionAt, STARTERS, withTokens } from "./copy";
  import { panel } from "./chat.svelte";
  import { decide, decode, MARKER } from "./provenance";

  type Hit = { kind: string; id: string; title: string; detail: string | null };
  type Named = { id: string; label: string };
  type RChip = { typed: string; kind: string; records: string[]; copy: string };
  type Prompt = { word: string; candidates: string[]; copy: string };
  type Draft = { chips: RChip[]; prompts: Prompt[]; warning: { copy: string; buttons: [string, string] } | null };
  type Submitted = { outcome: "blocked"; copy: string } | { outcome: "review"; draft: Draft } | { outcome: "started"; conversation: string; turn: string };

  let { publicOnly = false, empty = false, onstarted }: { publicOnly?: boolean; empty?: boolean; onstarted: (conversation: string, turn: string) => void } = $props();
  const uid = $props.id();
  let field = $state<HTMLTextAreaElement>();
  let busy = $state(false);
  let blocked = $state("");
  let review = $state.raw<Draft | null>(null);
  let picks = $state<(string | null)[]>([]);
  let names = $state.raw<Record<string, string>>({});

  // The @ picker.
  let mention = $state.raw<{ start: number; query: string } | null>(null);
  let hits = $state.raw<Hit[]>([]);
  let active = $state(0);

  $effect(() => {
    void panel.focus;
    queueMicrotask(() => field?.focus({ preventScroll: true }));
  });

  $effect(() => {
    const m = mention;
    if (!m || publicOnly) return void (hits = []);
    if (!m.query.trim()) return void (hits = []);
    const timer = setTimeout(async () => {
      const found = await call<Hit[]>("search", { text: m.query }).catch(() => []);
      if (mention === m) { hits = found.filter((h) => h.kind === "customer").slice(0, 8); active = 0; }
    }, 90);
    return () => clearTimeout(timer);
  });

  function typed() {
    blocked = "";
    review = null;
    mention = field ? mentionAt(panel.draft, field.selectionStart ?? panel.draft.length) : null;
  }

  /** Makes the chip's handle in Rust, then puts the client's name after @ in the field. */
  async function pick(hit: Hit) {
    const m = mention;
    mention = null;
    hits = [];
    try {
      const made = await call<{ conversation: string; handle: string }>("ai_chip", { conversation: panel.conversation, kind: "customer", record: hit.id, via: "picker" });
      panel.conversation = made.conversation;
      const label = chipLabel(panel.chips, hit.title);
      panel.chips = [...panel.chips, { label, handle: made.handle }];
      const at = m?.start ?? panel.draft.length;
      const end = m ? m.start + 1 + m.query.length : at;
      panel.draft = `${panel.draft.slice(0, at)}@${label} ${panel.draft.slice(end)}`;
      field?.focus();
    } catch (error) {
      blocked = explain(asError(error));
    }
  }

  async function nameAll(draft: Draft) {
    const ids = [...draft.chips.filter((c) => c.kind === "p" && c.records.length > 1).flatMap((c) => c.records), ...draft.prompts.flatMap((p) => p.candidates)];
    if (!ids.length) return;
    const found = await call<Named[]>("ai_labels", { kind: "customer", ids }).catch(() => []);
    names = Object.fromEntries(found.map((n) => [n.id, n.label]));
  }

  async function send(confirm = false) {
    const text = withTokens(panel.draft, chipsIn(panel.draft, panel.chips));
    if (!text.trim() || busy) return;
    busy = true;
    blocked = "";
    try {
      const done = await call<Submitted>("ai_send", { message: { conversation: panel.conversation, text, picks, confirm, public_only: false } });
      if (done.outcome === "blocked") {
        blocked = done.copy;
      } else if (done.outcome === "review") {
        review = done.draft;
        picks = done.draft.chips.map((c) => (c.records.length === 1 ? c.records[0] : null));
        await nameAll(done.draft);
      } else {
        panel.conversation = done.conversation;
        panel.draft = "";
        panel.chips = [];
        review = null;
        picks = [];
        onstarted(done.conversation, done.turn);
      }
    } catch (error) {
      blocked = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  /** A prompt's candidate becomes a chip in place of the word. */
  async function choose(prompt: Prompt, id: string) {
    const name = names[id];
    if (!name) return;
    try {
      const made = await call<{ conversation: string; handle: string }>("ai_chip", { conversation: panel.conversation, kind: "customer", record: id, via: "picker" });
      panel.conversation = made.conversation;
      const label = chipLabel(panel.chips, name);
      panel.chips = [...panel.chips, { label, handle: made.handle }];
      panel.draft = panel.draft.replace(new RegExp(`(^|[^@\\w])${prompt.word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\b`), `$1@${label}`);
      review = null;
    } catch (error) {
      blocked = explain(asError(error));
    }
  }

  /** A paste of text Nura filled in: an identifier becomes its chip, text from a note is blocked (rule 2b). */
  async function pasted(event: ClipboardEvent) {
    const what = decide(decode(event.clipboardData?.getData(MARKER)));
    if (what.action === "plain") return;
    event.preventDefault();
    if (what.action === "block") return void (blocked = what.copy);
    const at = field?.selectionStart ?? panel.draft.length;
    const end = field?.selectionEnd ?? at;
    const labels: string[] = [];
    try {
      for (const c of what.chips) {
        const made = await call<{ conversation: string; handle: string }>("ai_chip", { conversation: panel.conversation, kind: c.kind, record: c.record, via: "picker" });
        panel.conversation = made.conversation;
        const named = await call<Named[]>("ai_labels", { kind: c.kind, ids: [c.record] }).catch(() => []);
        const label = named[0]?.label ?? (c.kind === "policy" ? "Policy" : "Client");
        panel.chips = [...panel.chips, { label, handle: made.handle }];
        labels.push(`@${label}`);
      }
      panel.draft = `${panel.draft.slice(0, at)}${labels.join(" ")} ${panel.draft.slice(end)}`;
    } catch (error) {
      blocked = explain(asError(error));
    }
  }

  function keys(event: KeyboardEvent) {
    if (hits.length && mention) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        active = (active + (event.key === "ArrowDown" ? 1 : -1) + hits.length) % hits.length;
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        void pick(hits[active]);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        mention = null;
        return;
      }
    }
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      void send(review !== null);
    }
  }

  const stuck = $derived(review?.chips.some((c, i) => c.records.length > 1 && !picks[i]) ?? false);
</script>

{#if empty && !panel.draft}
  <div class="starters" role="group" aria-label="Suggestions">
    {#each STARTERS as s (s)}<button type="button" onclick={() => { panel.draft = s; field?.focus(); }}>{s}</button>{/each}
  </div>
{/if}

<form class="composer" onsubmit={(e) => { e.preventDefault(); void send(review !== null); }}>
  {#if review}
    <div class="review" role="status">
      {#each review.chips as c, i (i)}
        <p>{c.copy}</p>
        {#if c.records.length > 1}
          <div class="flex flex-wrap gap-2" role="group" aria-label="Which {c.typed}?">
            {#each c.records as r, j (r)}<button type="button" class="choice" aria-pressed={picks[i] === r} onclick={() => (picks[i] = r)}>{names[r] ?? `Client ${j + 1}`}</button>{/each}
          </div>
        {/if}
      {/each}
      {#each review.prompts as p (p.word)}
        <p>{p.copy}</p>
        <div class="flex flex-wrap gap-2">{#each p.candidates as id (id)}{#if names[id]}<button type="button" class="choice" onclick={() => choose(p, id)}>{names[id]}</button>{/if}{/each}</div>
      {/each}
      {#if review.warning}<p class="note">{review.warning.copy}</p>{/if}
    </div>
  {/if}
  {#if blocked}<p class="note bad" role="alert">{blocked}</p>{/if}
  {#if hits.length && mention}
    <ul id="{uid}-people" class="people" role="listbox" aria-label="Clients">
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      {#each hits as h, i (h.id)}<li id="{uid}-p{i}" role="option" aria-selected={i === active} onclick={() => pick(h)}><b>{h.title}</b>{#if h.detail} <span class="text-muted-foreground">{h.detail}</span>{/if}</li>{/each}
    </ul>
  {/if}
  <label class="sr-only" for="{uid}-text">Ask Nura</label>
  <textarea id="{uid}-text" bind:this={field} bind:value={panel.draft} rows="3" placeholder="Ask about your book or the Medicare market" oninput={typed} onkeydown={keys} onclick={typed} onpaste={pasted}
    aria-describedby="{uid}-hint" aria-controls={hits.length ? `${uid}-people` : undefined} aria-activedescendant={hits.length && mention ? `${uid}-p${active}` : undefined} autocomplete="off"></textarea>
  <div class="row">
    <p id="{uid}-hint" class="text-muted-foreground text-xs">{publicOnly ? "This conversation is for public plan data." : HINT}</p>
    {#if panel.streaming && panel.streaming === panel.conversation}
      <span class="sr-only" role="status">{ANSWERING}</span>
      <Button type="button" variant="secondary" onclick={() => call("ai_stop", { conversation: panel.streaming })}>Stop</Button>
    {:else if review?.warning}
      <Button type="button" variant="secondary" onclick={() => { review = null; field?.focus(); }}>{review.warning.buttons[0]}</Button>
      <Button type="submit" disabled={busy || stuck}>{review.warning.buttons[1]}</Button>
    {:else}
      <Button type="submit" disabled={busy || stuck || !panel.draft.trim()}>Send</Button>
    {/if}
  </div>
</form>

<style>
  .composer { position: relative; display: grid; gap: 8px; }
  textarea { width: 100%; min-height: 72px; max-height: 40vh; resize: vertical; padding: 10px 14px; border: 1px solid var(--border); border-radius: 20px; background: var(--card); }
  .row { display: flex; align-items: center; gap: 8px; }
  .row p { flex: 1; min-width: 0; }
  .review { display: grid; gap: 6px; padding: 10px 12px; border-radius: 18px; background: var(--muted); font-size: 14px; }
  .choice { min-height: 36px; padding: 0 12px; border-radius: var(--pebble-1); background: var(--card); font-weight: 700; }
  .choice[aria-pressed="true"] { background: var(--section); color: var(--primary-foreground); }
  .people { position: absolute; bottom: calc(100% - 4px); left: 0; right: 0; z-index: 2; display: grid; gap: 2px; padding: 6px; border-radius: 20px; background: var(--popover); box-shadow: var(--shadow-float); }
  .people li { padding: 10px 12px; border-radius: 14px; cursor: default; }
  .people [aria-selected="true"] { background: var(--accent); }
  .starters { display: grid; gap: 8px; }
  .starters button { min-height: 44px; padding: 8px 14px; border-radius: 20px; background: var(--card); text-align: left; font-weight: 600; }
  .starters button:nth-child(4n + 1) { border-radius: 24px 20px 26px 22px; }
  .starters button:nth-child(4n + 2) { border-radius: 20px 26px 22px 24px; }
  @media (pointer: coarse) { .choice { min-height: 44px; } }
</style>
