<script lang="ts" module>
  export type Column<T> = { key: string; label: string; value: (row: T) => string | number | null; numeric?: boolean; /** False for a column of buttons. */ sortable?: boolean; /** What sorts the column, when it isn't what it shows. */ sortBy?: (row: T) => string | number | null };
  /** `key` tells apart filters that the user named. Without one the label does. */
  export type Filter<T> = { label: string; match: (row: T) => boolean; key?: string };
</script>

<script lang="ts" generics="T extends { id: string }">
  import { MediaQuery } from "svelte/reactivity";
  import { onMount, tick, untrack, type Snippet } from "svelte";
  import { Input } from "$lib/components/ui/input";
  import { exportable } from "$lib/reports/api";
  import ExportList from "$lib/reports/ExportList.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { call } from "./call";
  import Empty from "./Empty.svelte";
  import { keep, recall } from "./kept";
  import { keyAction, pick, rowSelects, set, type Mods } from "./picks";
  import Pick from "./Pick.svelte";
  import SavedViews from "./SavedViews.svelte";
  import SelectBar from "./SelectBar.svelte";

  // Search, filters, sorting, selection and totals always cover every row, not just the visible ones.
  // Every list can select rows when it has something to do with them: its own actions, or an export.
  let { name, rows, columns, filters = [], groups, find, href, card: own, phoneCard, cell, selection, selectable, totals, empty, selected = $bindable([]), sort = columns[0].key, exports = name, extra, onextra }: {
    name: string; rows: T[]; columns: Column<T>[]; filters?: Filter<T>[]; groups?: Filter<T>[]; find: (row: T) => string; href?: (row: T) => string;
    card?: Snippet<[T]>;
    /** A card for a list that is a table everywhere but a phone. */
    phoneCard?: Snippet<[T]>;
    cell?: Snippet<[T, string]>; selection?: Snippet<[T[]]>; totals?: Snippet<[T[]]>; empty: Snippet;
    /** False hides the boxes. By default a list has them when it has actions for selected rows or can be exported. */
    selectable?: boolean;
    selected?: string[]; sort?: string; exports?: string;
    /** Filters that the page adds above this list, so a saved view can hold them. */
    extra?: Record<string, string>; onextra?: (extra: Record<string, string>) => void;
  } = $props();

  const HEIGHT = 52;
  type Kept = { text: string; filter: string; order: { key: string; down: boolean }; shown: number; top: number; left: number; selected: string[]; view: "cards" | "table" };
  // Going back finds the list as it was.
  // svelte-ignore state_referenced_locally
  const before = recall<Kept>(`list:${name}`);
  let text = $state(before?.text ?? "");
  let filter = $state(before?.filter ?? "");
  // svelte-ignore state_referenced_locally
  let view = $state<"cards" | "table">(own ? (before?.view ?? "cards") : "table");
  // A phone has no room for a wide table, so lists with cards always show cards there.
  const phone = new MediaQuery("max-width: 700px");
  const card = $derived(own ?? (phone.current ? phoneCard : undefined));
  const shown_view = $derived(card && phone.current ? "cards" : view);
  // svelte-ignore state_referenced_locally
  let order = $state(before?.order ?? { key: sort, down: false });
  let shown = $state(before?.shown ?? 60);
  let top = $state(before?.top ?? 0);
  let left = $state(before?.left ?? 0);
  let height = $state(600);
  let table = $state<HTMLElement>();
  // True while columns are hidden to the right.
  let more = $state(false);
  if (before && !selected.length) selected = before.selected;

  $effect(() => keep(`list:${name}`, { text, filter, order: { ...order }, shown, top, left, selected: [...selected], view } satisfies Kept));
  $effect(() => {
    const at = table;
    if (!at) return;
    // Put back once, when the table appears.
    const [y, x] = untrack(() => [top, left]);
    void tick().then(() => { at.scrollTop = y; at.scrollLeft = x; look(); });
    const watcher = new ResizeObserver(look);
    watcher.observe(at);
    return () => watcher.disconnect();
  });
  function look() {
    if (table) more = table.scrollWidth - table.clientWidth - table.scrollLeft > 4;
  }
  function scrolled() {
    if (!table) return;
    top = table.scrollTop;
    left = table.scrollLeft;
    look();
  }

  const now = $derived({ text, filter, order: { ...order }, view, extra: extra ? { ...extra } : null });
  function apply(saved: { text?: string; filter?: string; order?: typeof order; view?: typeof view; extra?: Record<string, string> | null }) {
    text = saved.text ?? "";
    filter = saved.filter ?? "";
    if (saved.order && columns.some((c) => c.key === saved.order?.key)) order = { ...saved.order };
    if (own && saved.view) choose(saved.view);
    // A view saved before the page had its own filters clears them.
    onextra?.(saved.extra ?? {});
  }

  onMount(async () => {
    const saved = await call<string | null>("draft_load", { key: `view:${name}` }).catch(() => null);
    if (before) return;
    if (own && (saved === "cards" || saved === "table")) view = saved;
    else if (own && !prefs.cards) view = "table";
  });

  function choose(next: typeof view) {
    view = next;
    void call("draft_save", { key: `view:${name}`, body: next }).catch(() => {});
  }

  const all: Filter<T> = { label: "All", match: () => true, key: "" };
  const keyOf = (f: Filter<T>) => f.key ?? `label:${f.label}`;
  const choices = $derived([all, ...filters]);
  // A filter that is gone no longer limits the list.
  const choice = $derived(choices.find((c) => keyOf(c) === filter) ?? all);
  const found = $derived.by(() => {
    const needle = text.trim().toLowerCase();
    const column = columns.find((c) => c.key === order.key) ?? columns[0];
    const match = choice.match;
    const list = rows.filter((r) => match(r) && (!needle || find(r).toLowerCase().includes(needle)));
    return list.sort((a, b) => {
      const key = column.sortBy ?? column.value;
      const [x, y] = [key(a), key(b)];
      // Empty values go last either way.
      if (x === null || y === null) return x === y ? 0 : x === null ? 1 : -1;
      const n = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), undefined, { numeric: true });
      return order.down ? -n : n;
    });
  });
  const picks = $derived(selectable ?? (!!selection || exportable(exports)));
  const picked = $derived(new Set(selected));
  const chosen = $derived(found.filter((r) => picked.has(r.id)));
  const shownIds = $derived(found.map((r) => r.id));
  // The row clicked last, where a Shift-click range starts.
  let anchor = $state<string | null>(null);
  const first = $derived(Math.max(0, Math.floor(top / HEIGHT) - 6));
  const slice = $derived(found.slice(first, first + Math.ceil(height / HEIGHT) + 12));

  function click(id: string, mods: Mods) {
    ({ selected, anchor } = pick(selected, id, shownIds, anchor, mods));
  }
  const every = (on: boolean) => { selected = on ? set(selected, shownIds, true) : []; anchor = null; };
  /** ⌘ or Ctrl on a row selects it instead of opening it, and Shift selects up to it. */
  function rowClick(event: MouseEvent, id: string) {
    if (!picks || !rowSelects(event)) return;
    event.preventDefault();
    click(id, { shiftKey: event.shiftKey });
  }
  // Shift-clicking a row would also select its text.
  const noText = (event: MouseEvent) => picks && event.shiftKey && event.preventDefault();
  function keys(event: KeyboardEvent) {
    if (!picks) return;
    const action = keyAction(event);
    if (action === "clear" && selected.length) { selected = []; anchor = null; event.preventDefault(); }
    else if (action === "all" && shownIds.length) { every(true); event.preventDefault(); }
  }

  function loadMore(node: HTMLElement) {
    const watcher = new IntersectionObserver((entries) => entries[0].isIntersecting && (shown += 60));
    watcher.observe(node);
    return { destroy: () => watcher.disconnect() };
  }
</script>

{#snippet box(row: T)}<input type="checkbox" class="tick" aria-label="Select {columns[0].value(row)}" checked={picked.has(row.id)} onclick={(e) => click(row.id, e)} />{/snippet}
{#snippet entry(row: T, line: boolean)}
  <!-- ⌘, Ctrl and Shift clicks select. The box is the way in for the keyboard and VoiceOver. -->
  {#if picks}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class={[line ? "line" : "pick", { on: picked.has(row.id) }]} onclickcapture={(e) => rowClick(e, row.id)} onmousedown={noText}>{#if line}{@render box(row)}{/if}<div>{@render card?.(row)}</div>{#if !line}{@render box(row)}{/if}</div>{:else}{@render card?.(row)}{/if}
{/snippet}

{#if rows.length === 0}
  <section class="card">{@render empty()}</section>
{:else}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="contents" onkeydown={keys}>
  <div class="grid gap-2.5">
    <div class="tools flex flex-wrap items-center gap-2">
      <Input class="min-w-52 max-w-80 flex-1" type="search" placeholder="Search this list" aria-label="Search this list" bind:value={text} />
      <SavedViews {name} {now} {apply} />
      <div class="ml-auto flex flex-wrap items-center gap-2">
        {#if exportable(exports)}<ExportList list={exports} count={found.length} ids={() => found.map((r) => r.id)} />{/if}
        {#if own && !phone.current}
          <div class="segment" role="group" aria-label="View">
            <button type="button" class="pill" aria-pressed={view === "cards"} onclick={() => choose("cards")}>Cards</button>
            <button type="button" class="pill" aria-pressed={view === "table"} onclick={() => choose("table")}>Table</button>
          </div>
        {/if}
      </div>
    </div>
    <!-- A phone has no room to spare for "All" when it is the only choice. -->
    {#if filters.length || !phone.current}
      <div class="filters flex flex-wrap gap-1.5" role="group" aria-label="Filters">
        {#each choices as c (keyOf(c))}
          <button type="button" class="pill" aria-pressed={choice === c} onclick={() => (filter = keyOf(c))}>
            {c.label} {rows.filter(c.match).length.toLocaleString()}
          </button>
        {/each}
      </div>
    {/if}
  </div>
  {#if shown_view === "cards" && card && found.length}
    <div class="order flex flex-wrap items-center gap-x-5 gap-y-2 text-sm">
      {#if picks}
        <label class="flex items-center gap-2 font-semibold"><input type="checkbox" class="tick" checked={chosen.length === found.length} indeterminate={chosen.length > 0 && chosen.length < found.length}
          onchange={(e) => every(e.currentTarget.checked)} />Select all {found.length.toLocaleString()}</label>
      {/if}
      <label class="flex items-center gap-2 font-semibold">Sort by
        <Pick class="w-auto" controlled value={order.key} onchange={(key) => (order = { key, down: false })}
          options={columns.filter((c) => c.sortable !== false).map((c) => [c.key, c.label] as const)} />
      </label>
      <button type="button" class="pill" onclick={() => (order = { ...order, down: !order.down })}>{order.down ? "Descending" : "Ascending"}</button>
    </div>
  {/if}

  {#if found.length === 0}
    <section class="card">
      <Empty mood="happy" title="Nothing matches" detail="Try another word or filter.">
        <button type="button" class="pill" onclick={() => { text = ""; filter = ""; }}>Clear search and filters</button>
      </Empty>
    </section>
  {:else if shown_view === "cards" && card && groups}
    {#each groups as group (group.label)}
      {@const members = found.filter(group.match)}
      {#if members.length}
        <section class="card" aria-label={group.label}>
          <h2 class="mb-2.5">{group.label} <span class="text-muted-foreground font-normal">{members.length.toLocaleString()}</span></h2>
          {#each members.slice(0, shown) as row (row.id)}{@render entry(row, true)}{/each}
          {#if members.length > shown}<button type="button" class="pill mt-2" onclick={() => (shown += 60)}>Show more</button>{/if}
        </section>
      {/if}
    {/each}
  {:else if shown_view === "cards" && card}
    <div class="cards">{#each found.slice(0, shown) as row (row.id)}{@render entry(row, false)}{/each}</div>
    {#if shown < found.length}<div use:loadMore class="h-8" aria-hidden="true"></div>{/if}
  {:else}
    <div class="frame" class:more>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="card scroll" class:picks role="region" aria-label="Table" tabindex="0" bind:this={table} bind:clientHeight={height} onscroll={scrolled}>
      <table aria-rowcount={found.length + 1}>
        <thead>
          <tr>
            {#if picks}
              <th class="check">
                <input type="checkbox" class="tick" aria-label="Select all {found.length} matches" checked={chosen.length === found.length}
                  indeterminate={chosen.length > 0 && chosen.length < found.length} onchange={(e) => every(e.currentTarget.checked)} />
              </th>
            {/if}
            {#each columns as column (column.key)}
              {#if column.sortable === false}<th scope="col">{column.label}</th>{:else}
              <th scope="col" class:num={column.numeric} aria-sort={order.key === column.key ? (order.down ? "descending" : "ascending") : undefined}>
                <button type="button" onclick={() => (order = { key: column.key, down: order.key === column.key && !order.down })}>
                  {column.label}{order.key === column.key ? (order.down ? " ↓" : " ↑") : ""}
                </button>
              </th>
              {/if}
            {/each}
          </tr>
        </thead>
        <tbody>
          <tr aria-hidden="true" style:height="{first * HEIGHT}px"></tr>
          {#each slice as row, i (row.id)}
            <tr style:height="{HEIGHT}px" aria-rowindex={first + i + 2} class:on={picked.has(row.id)} onclickcapture={(e) => rowClick(e, row.id)} onmousedown={noText}>
              {#if picks}
                <td class="check">{@render box(row)}</td>
              {/if}
              {#each columns as column, c (column.key)}
                <td class:num={column.numeric}>
                  {#if c === 0 && href}<a href={href(row)} class="font-bold">{#if cell}{@render cell(row, column.key)}{:else}{column.value(row) ?? ""}{/if}</a>
                  {:else if cell}{@render cell(row, column.key)}{:else}{column.value(row) ?? ""}{/if}
                </td>
              {/each}
            </tr>
          {/each}
          <tr aria-hidden="true" style:height="{Math.max(0, found.length - first - slice.length) * HEIGHT}px"></tr>
        </tbody>
      </table>
    </div>
    </div>
  {/if}
  {@render totals?.(found)}
  {#if picks}
    <SelectBar count={chosen.length} onclear={() => { selected = []; anchor = null; }}>
      {#if exportable(exports)}<ExportList list={exports} count={chosen.length} ids={() => chosen.map((r) => r.id)} />{/if}
      {@render selection?.(chosen)}
    </SelectBar>
  {/if}
  </div>
{/if}

<style>
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 250px), 1fr)); gap: 14px; }
  .cards > :global(*) { min-width: 0; }
  .pick { position: relative; display: grid; }
  .pick > div { display: grid; min-width: 0; }
  .pick > .tick { position: absolute; top: 14px; right: 16px; }
  /* A selected card gets a ring in the section color. */
  .on > div > :global(*) { box-shadow: 0 0 0 2px var(--section); }
  /* Room for the box, so it never covers a card's status or the end of a long name. */
  .pick > div > :global(*) { padding-right: 3rem; }
  .line { display: flex; align-items: center; gap: 10px; }
  .line > div { flex: 1; min-width: 0; }
  .line + .line { margin-top: 7px; }
  .frame { position: relative; }
  /* A fade over columns that are out of view. */
  .more::after { content: ""; position: absolute; inset: 1px 0 1px auto; width: 44px; border-radius: 0 1.9rem 1.9rem 0; background: linear-gradient(to right, transparent, var(--card)); pointer-events: none; }
  .scroll { max-height: clamp(360px, calc(100dvh - 280px), 78vh); overflow: auto; padding: 0 12px; }
  table { width: 100%; border-collapse: collapse; }
  th { position: sticky; top: 0; z-index: 1; background: var(--card); padding: 10px 8px; text-align: left; font-size: 13px; color: var(--muted-foreground); white-space: nowrap; }
  td { padding: 0 8px; border-top: 1px solid var(--secondary); white-space: nowrap; max-width: 260px; overflow: hidden; text-overflow: ellipsis; }
  /* The name stays in view while the rest scrolls sideways. */
  th:first-child, td:first-child, .picks :is(th, td):nth-child(2) { position: sticky; left: 0; background: var(--card); }
  td:first-child, .picks td:nth-child(2) { max-width: 220px; }
  .picks :is(th, td):nth-child(2) { left: 40px; }
  th:first-child, .picks th:nth-child(2) { z-index: 2; }
  .num { text-align: right; font-variant-numeric: tabular-nums; }
  .check { width: 40px; min-width: 40px; }
  th button { min-height: 24px; font-weight: 600; }
  @media (pointer: coarse) { th button { min-height: 44px; } }
  /* Tracks the row under the pointer across a wide table, sticky cells included. */
  @media (hover: hover) { .scroll tbody tr:hover > td { background: color-mix(in srgb, var(--section) 6%, var(--card)); } }
  /* A selected row is tinted, so a range shows at a glance. */
  .scroll tbody tr.on > td { background: color-mix(in srgb, var(--section) 9%, var(--card)); }
  /* Phones: filters scroll sideways in one row. */
  @media (max-width: 700px) {
    /* The search box takes the first row, and the buttons share the next. */
    .tools > :global(input[type="search"]) { flex-basis: 100%; max-width: none; }
    .filters { flex-wrap: nowrap; margin-inline: -12px; padding: 2px 12px; overflow-x: auto; scrollbar-width: none; overscroll-behavior-x: contain; }
    .filters::-webkit-scrollbar { display: none; }
    .filters > :global(*) { flex: none; }
    .order { gap: 8px; }
    .order :global(.select) { flex: 1; min-width: 0; }
    .order > label:has(:global(.select)) { flex: 1; min-width: 0; }
  }
  @container page (width < 1000px) {
    th, td { padding-left: 5px; padding-right: 5px; }
    td { max-width: 180px; }
    td:first-child, .picks td:nth-child(2) { max-width: 180px; }
  }
</style>
