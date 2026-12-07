<script lang="ts">
  import { goto } from "$app/navigation";
  import { onMount } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { activities, type Activity, type Search, type Sort } from "$lib/activities/api";
  import TypeIcon from "$lib/activities/TypeIcon.svelte";
  import { call } from "$lib/app/call";
  import Empty from "$lib/app/Empty.svelte";
  import { addDays, clock, day, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { keep, recall } from "$lib/app/kept";
  import { Loaded } from "$lib/app/load.svelte";
  import { keyAction, pick, rowSelects, type Mods } from "$lib/app/picks";
  import SavedViews from "$lib/app/SavedViews.svelte";
  import Section from "$lib/app/Section.svelte";
  import SelectBar from "$lib/app/SelectBar.svelte";
  import { Button } from "$lib/components/ui/button";
  import ExportList from "$lib/reports/ExportList.svelte";
  import { Input } from "$lib/components/ui/input";

  // There can be far more activities than one page should hold, so Rust searches and counts all of them.
  type Kept = { search: Search; view: "cards" | "table"; selected: Activity[] };
  const before = recall<Kept>("list:activities");
  let search = $state<Search>(before?.search ?? { text: "", type_id: null, customer_id: null, oldest_first: false, sort: "date", limit: 100 });
  let view = $state<"cards" | "table">(before?.view ?? "cards");
  // A phone has no room for the wide table, so it always shows cards. The chosen view comes back on a wider screen.
  const phone = new MediaQuery("max-width: 700px");
  const shownView = $derived(phone.current ? "cards" : view);
  // Whole rows, because a selection can hold more than the page shows.
  let selected = $state.raw<Activity[]>(before?.selected ?? []);
  const picked = $derived(new Set(selected.map((a) => a.id)));
  $effect(() => keep("list:activities", { search: $state.snapshot(search), view, selected } satisfies Kept));
  const list = new Loaded(() => activities.list($state.snapshot(search)));

  let first = true;
  $effect(() => {
    $state.snapshot(search);
    if (first) { first = false; return; }
    const timer = setTimeout(() => void list.reload(), 90);
    return () => clearTimeout(timer);
  });

  onMount(async () => {
    const saved = await call<string | null>("draft_load", { key: "view:activities" }).catch(() => null);
    if (!before && (saved === "cards" || saved === "table")) view = saved;
  });

  function choose(next: typeof view) {
    view = next;
    void call("draft_save", { key: "view:activities", body: next }).catch(() => {});
  }

  // A selection never outlives the matches it was made from.
  const narrow = (change: Partial<Search>) => { search = { ...search, ...change, limit: 100 }; clear(); };
  const sortBy = (sort: Sort) => (search = { ...search, sort, oldest_first: search.sort === sort ? !search.oldest_first : sort !== "date" });
  const sorts: [Sort, string][] = [["date", "Date"], ["type", "Type"], ["customer", "Customer"], ["event", "Event"], ["notes", "Notes"]];
  const everyMatch = async (total: number) => (await activities.list({ ...$state.snapshot(search), limit: Math.max(1, total) })).rows;

  const now = $derived({ text: search.text, type_id: search.type_id, sort: search.sort, oldest_first: search.oldest_first, view });
  function apply(saved: Partial<typeof now>) {
    narrow({ text: saved.text ?? "", type_id: saved.type_id ?? null, sort: saved.sort ?? "date", oldest_first: saved.oldest_first ?? false });
    if (saved.view) choose(saved.view);
  }

  // The shared rules pick ids, and the rows come from the ones on screen, so the selection still holds whole rows.
  // `anchor` is the row clicked last, where a Shift-click range starts.
  let anchor = $state<string | null>(null);
  const clear = () => { selected = []; anchor = null; };
  function click(a: Activity, shown: Activity[], mods: Mods) {
    const next = pick(selected.map((s) => s.id), a.id, shown.map((r) => r.id), anchor, mods);
    anchor = next.anchor;
    const on = new Set(next.selected);
    selected = [...selected.filter((s) => on.has(s.id)), ...shown.filter((r) => on.has(r.id) && !picked.has(r.id))];
  }
  async function selectAll(on: boolean, total: number) {
    anchor = null;
    selected = on ? await everyMatch(total).catch(() => selected) : [];
  }
  /** ⌘ or Ctrl on a row selects it instead of opening it, and Shift selects up to it. */
  function rowClick(event: MouseEvent, a: Activity, shown: Activity[]) {
    // A click on the box itself is the box's to handle, or it would count twice.
    if (!rowSelects(event)) return;
    event.preventDefault();
    click(a, shown, { shiftKey: event.shiftKey });
  }
  // Shift-clicking a row would also select its text.
  const noText = (event: MouseEvent) => event.shiftKey && event.preventDefault();
  function keys(event: KeyboardEvent, total: number) {
    const action = keyAction(event);
    if (action === "clear" && selected.length) { clear(); event.preventDefault(); }
    else if (action === "all" && total) { void selectAll(true, total); event.preventDefault(); }
  }
  const people = $derived([...new Set(selected.flatMap((a) => (a.customer_id && a.customer ? [a.customer_id] : [])))]);

  function heading(date: string): string {
    const today = todayText();
    return date === today ? "Today" : date === addDays(today, -1) ? "Yesterday" : day(date, "long");
  }

  /** Headings follow the sorting, so a group never repeats. */
  const headingOf: Record<Sort, (a: Activity) => string> = {
    date: (a) => heading(a.date), type: (a) => a.type_name, customer: (a) => a.customer ?? "No customer", event: (a) => a.event ?? "No event", notes: () => "By notes",
  };
  function grouped(rows: Activity[]) {
    const out: { title: string; rows: Activity[] }[] = [];
    for (const row of rows) {
      const title = headingOf[search.sort](row);
      if (out.at(-1)?.title !== title) out.push({ title, rows: [] });
      out.at(-1)!.rows.push(row);
    }
    return out;
  }

  const name = (a: Activity) => (a.customer ? `${a.type_name}, ${a.customer}` : a.event ? `${a.type_name}, ${a.event}` : a.type_name);
</script>

{#snippet box(a: Activity, shown: Activity[])}<input type="checkbox" class="tick" aria-label="Select {name(a)}, {day(a.date)}" checked={picked.has(a.id)} onclick={(e) => click(a, shown, e)} />{/snippet}
{#snippet all(total: number, label: string, sr: boolean)}<input type="checkbox" class="tick" aria-label={sr ? label : undefined} checked={selected.length === total} indeterminate={selected.length > 0 && selected.length < total}
  onchange={(e) => selectAll(e.currentTarget.checked, total)} />{#if !sr}{label}{/if}{/snippet}
{#snippet head(key: Sort, label: string)}
  <th scope="col" aria-sort={search.sort === key ? (search.oldest_first ? "ascending" : "descending") : undefined}><button type="button" onclick={() => sortBy(key)}>{label}{search.sort === key ? (search.oldest_first ? " ↑" : " ↓") : ""}</button></th>
{/snippet}

<Hero title="Activities" detail={list.data ? `${list.data.all.toLocaleString()} logged` : ""} mood="happy" prop="book">
  {#snippet actions()}
    <Button variant="secondary" href="/settings/activity-types">Types</Button>
    <Button href="/activities/new">Log activity</Button>
  {/snippet}
</Hero>
<Section from={list}>
  {#snippet children(found)}
    {#if found.all === 0}
      <section class="card"><Empty title="Nothing logged yet" detail="Log a call, an email or a visit and it shows up here."><Button href="/activities/new">Log activity</Button></Empty></section>
    {:else}
      <!-- ⌘, Ctrl and Shift clicks select. The boxes are the way in for the keyboard and VoiceOver. -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="contents" onkeydown={(e) => keys(e, found.total)}>
      <div class="grid gap-2.5">
        <div class="tools flex flex-wrap items-center gap-2">
          <Input class="min-w-52 max-w-80 flex-1" type="search" placeholder="Search this list" aria-label="Search this list" value={search.text} oninput={(e) => narrow({ text: e.currentTarget.value })} />
          <SavedViews name="activities" {now} {apply} />
          <div class="ml-auto flex flex-wrap items-center gap-2">
            <ExportList list="activities" count={found.total} ids={async () => (await everyMatch(found.total)).map((a) => a.id)} />
            {#if !phone.current}
              <div class="segment" role="group" aria-label="View">
                <button type="button" class="pill" aria-pressed={view === "cards"} onclick={() => choose("cards")}>Cards</button>
                <button type="button" class="pill" aria-pressed={view === "table"} onclick={() => choose("table")}>Table</button>
              </div>
            {/if}
          </div>
        </div>
        <div class="filters flex flex-wrap gap-1.5" role="group" aria-label="Filters">
          <button type="button" class="pill" aria-pressed={search.type_id === null} onclick={() => narrow({ type_id: null })}>All {found.types.reduce((n, t) => n + t.count, 0).toLocaleString()}</button>
          {#each found.types as t (t.id)}<button type="button" class="pill" aria-pressed={search.type_id === t.id} onclick={() => narrow({ type_id: t.id })}>{t.name} {t.count.toLocaleString()}</button>{/each}
        </div>
      </div>
      {#if found.total > 0}
        <div class="order flex flex-wrap items-center gap-x-5 gap-y-2 text-sm">
          {#if shownView === "cards"}<label class="flex items-center gap-2 font-semibold">{@render all(found.total, `Select all ${found.total.toLocaleString()}`, false)}</label>{/if}
          <label class="flex items-center gap-2 font-semibold">Sort by
            <Pick class="w-auto" value={search.sort} options={sorts} onchange={(v) => (search = { ...search, sort: v as Sort, oldest_first: v !== "date" })} />
          </label>
          <button type="button" class="pill" onclick={() => (search = { ...search, oldest_first: !search.oldest_first })}>{search.sort === "date" ? (search.oldest_first ? "Oldest first" : "Newest first") : search.oldest_first ? "A to Z" : "Z to A"}</button>
        </div>
      {/if}
      {#if found.total === 0}
        <section class="card"><Empty mood="happy" title="Nothing matches" detail="Try another word or filter."><button type="button" class="pill" onclick={() => narrow({ text: "", type_id: null })}>Clear search and filters</button></Empty></section>
      {:else}
        <section class="card">
          {#if shownView === "cards"}
            {#each grouped(found.rows) as group, i (i)}
              <h2 class="text-muted-foreground mt-4 mb-2 first:mt-0">{group.title}</h2>
              {#each group.rows as a (a.id)}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div class="line" class:on={picked.has(a.id)} onclickcapture={(e) => rowClick(e, a, found.rows)} onmousedown={noText}>{@render box(a, found.rows)}<a class="row" href="/activities/{a.id}"><TypeIcon icon={a.icon} color={a.color} /><span class="min-w-0"><b class="block">{name(a)}</b><span class="text-muted-foreground line-clamp-2 text-sm">{[search.sort === "date" ? "" : day(a.date), clock(a.time), a.notes].filter(Boolean).join(". ") || "No notes"}</span></span></a></div>
              {/each}
            {/each}
          {:else}
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div class="overflow-x-auto" role="region" aria-label="Table" tabindex="0">
              <table>
                <thead><tr><th class="check">{@render all(found.total, `Select all ${found.total.toLocaleString()} matches`, true)}</th>{@render head("date", "Date")}<th scope="col">Time</th>{@render head("type", "Type")}{@render head("customer", "Customer")}{@render head("event", "Event")}{@render head("notes", "Notes")}</tr></thead>
                <tbody>
                  {#each found.rows as a (a.id)}
                    <tr class:on={picked.has(a.id)} onclickcapture={(e) => rowClick(e, a, found.rows)} onmousedown={noText}><td class="check">{@render box(a, found.rows)}</td><td><a class="font-bold" href="/activities/{a.id}">{day(a.date)}</a></td><td>{clock(a.time) || "Not set"}</td><td>{a.type_name}</td><td>{a.customer ?? "None"}</td><td>{a.event ?? "None"}</td><td class="notes">{a.notes}</td></tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
        </section>
        <div class="text-muted-foreground flex flex-wrap items-center gap-3" role="status">
          Showing {found.rows.length.toLocaleString()} of {found.total.toLocaleString()}.
          {#if found.rows.length < found.total}<Button variant="secondary" onclick={() => (search = { ...search, limit: search.limit + 200 })}>Show more</Button>{/if}
        </div>
          <SelectBar count={selected.length} onclear={clear}>
            <ExportList list="activities" count={selected.length} ids={() => selected.map((a) => a.id)} />
            <Button size="sm" disabled={people.length === 0} onclick={() => goto("/tasks/group", { state: { customers: people } })}>Add tasks for {plural(people.length, "customer")}</Button>
          </SelectBar>
      {/if}
      </div>
    {/if}
  {/snippet}
</Section>

<style>
  .row { display: flex; align-items: center; gap: 12px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
  .line { display: flex; align-items: center; gap: 10px; }
  .line + .line { margin-top: 7px; }
  .line .row { flex: 1; min-width: 0; }
  .check { width: 40px; }
  /* A selected row is tinted, so a range shows at a glance. */
  tbody tr.on > td { background: color-mix(in srgb, var(--section) 9%, var(--card)); }
  .line.on .row { background: color-mix(in srgb, var(--section) 12%, var(--background)); }
  th button { min-height: 24px; font-weight: 600; }
  table { width: 100%; border-collapse: collapse; }
  th { padding: 10px 8px; text-align: left; font-size: 13px; color: var(--muted-foreground); }
  td { padding: 12px 8px; border-top: 1px solid var(--secondary); white-space: nowrap; }
  .notes { max-width: 320px; overflow: hidden; text-overflow: ellipsis; }
  /* Phones: the search box takes its own row. */
  @media (max-width: 700px) {
    .tools > :global(input[type="search"]) { flex-basis: 100%; max-width: none; }
    .filters { flex-wrap: nowrap; margin-inline: -12px; padding: 2px 12px; overflow-x: auto; scrollbar-width: none; overscroll-behavior-x: contain; }
    .filters::-webkit-scrollbar { display: none; }
    .filters > :global(*) { flex: none; }
    .order { column-gap: 8px; }
    .order > label:has(:global(.select)) { flex: 1; min-width: 0; }
    .order :global(.select) { flex: 1; min-width: 0; }
  }
</style>
