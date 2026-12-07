<script lang="ts">
  // One show() call, rendered on the device from the vault. The model got only "shown". Next and Previous page locally,
  // with no model call. Anything that leaves the chat is a button that names its target.
  import { call } from "$lib/app/call";
  import ChartBox from "./ChartBox.svelte";
  import Comparison from "./Comparison.svelte";
  import { leave } from "./leave";
  import { attrs, pageOf, type Provenance } from "./provenance";

  type Cell =
    | { kind: "value"; text: string; source: Provenance | null }
    | { kind: "masked"; text: string; reveal: string; href: string }
    | { kind: "list"; items: { text: string; source: Provenance | null }[]; more: string | null; set: string }
    | { kind: "set_link"; text: string; set: string }
    | { kind: "tap" | "in_trash" | "missing" | "refused"; text: string }
    | { kind: "figure"; figure: { text: string } }
    | { kind: "source"; chip: { label: string } };
  type Button = { label: string; href: string; no_visit: boolean };
  type Line = { id: string; cells: Cell[]; button: Button | null; group: string | null };
  type View =
    | { kind: "table"; title: string; columns: { key: string; label: string }[]; rows: Line[]; page: number; untrusted: boolean }
    | { kind: "card"; title: string; fields: { label: string; value: Cell }[]; button: Button | null; untrusted: boolean }
    | { kind: "chart"; handle: string }
    | { kind: "button"; button: Button }
    | { kind: "comparison"; id: string }
    | { kind: "comparisons"; title: string; ids: string[] }
    | { kind: "unavailable"; text: string };

  let { conversation, call: id }: { conversation: string; call: string } = $props();
  const uid = $props.id();
  let view = $state.raw<View | null>(null);
  let reveal = $state(false);
  let at = $state(0);

  $effect(() => {
    const all = reveal;
    void call<View>("ai_show", { conversation, call: id, reveal: all }).then((v) => (view = v), () => (view = { kind: "unavailable", text: "Nura can't show that" }));
  });
  const paged = $derived(view?.kind === "table" ? pageOf(view.rows, at, view.page) : null);
</script>

{#snippet value(c: Cell)}
  {#if c.kind === "value"}<span {...attrs(c.source)}>{c.text}</span>
  {:else if c.kind === "masked"}{@const href = c.href}<span>{c.text}</span> <button type="button" class="link" onclick={() => leave(href)}>{c.reveal}</button>
  {:else if c.kind === "list"}{#each c.items as item, i (i)}{#if i > 0}, {/if}<span {...attrs(item.source)}>{item.text}</span>{/each}{#if c.more} {c.more}{/if}
  {:else if c.kind === "set_link"}{c.text}
  {:else if c.kind === "figure"}{c.figure.text}
  {:else if c.kind === "source"}{c.chip.label}
  {:else if c.kind === "tap"}<button type="button" class="tap" onclick={() => (reveal = true)}>{c.text}</button>
  {:else}<span class="text-muted-foreground italic">{c.text}</span>{/if}
{/snippet}

{#if !view}
  <p class="text-muted-foreground text-sm" role="status">Loading</p>
{:else if view.kind === "chart"}
  <ChartBox {conversation} handle={view.handle} />
{:else if view.kind === "button"}
  {@const b = view.button}
  <button type="button" class="leave" onclick={() => leave(b.href)}>{b.label}</button>
{:else if view.kind === "comparison"}
  <Comparison id={view.id} />
{:else if view.kind === "comparisons"}
  <section class="grid gap-2" aria-labelledby="{uid}-title">
    <h3 id="{uid}-title" class="font-bold">{view.title}</h3>
    {#each view.ids as one (one)}<Comparison id={one} />{:else}<p class="text-muted-foreground text-sm">No stored comparisons.</p>{/each}
  </section>
{:else if view.kind === "unavailable"}
  <p class="text-muted-foreground text-sm italic">{view.text}</p>
{:else if view.kind === "card"}
  <section class="card" aria-labelledby="{uid}-title">
    <h3 id="{uid}-title" class="font-bold">{view.title}</h3>
    <dl class="grid gap-1 text-sm">
      {#each view.fields as f, i (i)}<div class="pair"><dt class="text-muted-foreground">{f.label}</dt><dd>{@render value(f.value)}</dd></div>{/each}
    </dl>
    {#if view.untrusted}<button type="button" class="link" onclick={() => (reveal = true)}>Show all columns</button>{/if}
    {#if view.button}{@const b = view.button}<button type="button" class="leave" onclick={() => leave(b.href)}>{b.label}</button>{/if}
  </section>
{:else if paged && view.kind === "table"}
  <section class="card" aria-labelledby="{uid}-title">
    <h3 id="{uid}-title" class="font-bold">{view.title}</h3>
    <div class="overflow-x-auto">
      <table class="w-full text-sm">
        <thead><tr>{#each view.columns as c, i (i)}<th scope="col" class="text-left">{c.label}</th>{/each}<th><span class="sr-only">Open</span></th></tr></thead>
        <tbody>
          {#each paged.rows as row, j (row.id + j)}
            {#if row.group && (j === 0 || paged.rows[j - 1].group !== row.group)}<tr><th colspan={view.columns.length + 1} scope="rowgroup" class="group">{row.group}</th></tr>{/if}
            <tr>
              {#each row.cells as c, k (k)}<td>{@render value(c)}</td>{/each}
              <td>{#if row.button}{@const b = row.button}<button type="button" class="link" onclick={() => leave(b.href)}>{b.label}</button>{/if}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      {#if paged.pages > 1}
        <button type="button" class="page" disabled={!paged.previous} onclick={() => (at = paged.at - 1)}>Previous</button>
        <span class="text-muted-foreground text-xs">Page {paged.at + 1} of {paged.pages}</span>
        <button type="button" class="page" disabled={!paged.next} onclick={() => (at = paged.at + 1)}>Next</button>
      {/if}
      {#if view.untrusted}<button type="button" class="link" onclick={() => (reveal = true)}>Show all columns</button>{/if}
    </div>
    <p class="text-muted-foreground text-xs">Shown from your vault on this device. Nura didn't send these.</p>
  </section>
{/if}

<style>
  .card { display: grid; gap: 8px; padding: 12px 14px; border-radius: var(--pebble-2); background: var(--card); }
  .pair { display: grid; grid-template-columns: minmax(0, 9rem) minmax(0, 1fr); gap: 8px; }
  td, th { padding: 4px 8px; vertical-align: top; }
  .group { padding-top: 10px; font-size: 12px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted-foreground); }
  .link { min-height: 32px; text-decoration: underline; font-weight: 700; text-align: left; }
  .leave { justify-self: start; min-height: 40px; padding: 0 16px; border-radius: var(--pebble-3); background: var(--section-soft); font-weight: 700; }
  .page { min-height: 36px; padding: 0 14px; border-radius: var(--pebble-1); background: var(--section-soft); font-weight: 700; }
  .page:disabled { opacity: 0.45; }
  .tap { min-height: 28px; padding: 0 10px; border-radius: var(--pebble-2); background: var(--muted); font-weight: 700; font-size: 13px; }
  @media (pointer: coarse) { .link, .leave, .page, .tap { min-height: 44px; } }
</style>
