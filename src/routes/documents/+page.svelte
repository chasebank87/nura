<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onMount } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { act } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column, type Filter } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { instant, plural } from "$lib/app/format";
  import { keep, recall } from "$lib/app/kept";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { categories, categoryName, documents, folderChoices, folderPath, folders, group, kinds, localDay, size, watchDrag, within, type Kind, type Listed } from "$lib/documents/api";
  import Export from "$lib/documents/Export.svelte";
  import Folders from "$lib/documents/Folders.svelte";
  // Nothing can be dropped on a phone, so the empty list names the picker only.
  const touch = new MediaQuery("pointer: coarse");
  // A phone keeps the six extra filters folded away until asked for, so the list starts near the top.
  const phone = new MediaQuery("max-width: 700px");

  const list = new Loaded(documents.list);
  const all = new Loaded(folders.list);
  const uid = $props.id();

  const asked = page.url.searchParams.get("record");
  const before = asked === null ? recall<Record<string, string>>("documents:filters") : undefined;
  let folder = $state(before?.folder ?? "");
  let category = $state(before?.category ?? "");
  let record = $state(asked ?? before?.record ?? "");
  let type = $state(before?.type ?? "");
  let from = $state(before?.from ?? "");
  let to = $state(before?.to ?? "");
  const extra = $derived({ folder, category, record, type, from, to });
  $effect(() => keep("documents:filters", extra));
  let selected = $state<string[]>([]);

  const tree = $derived(all.data ?? []);
  const rows = $derived(list.data ?? []);
  // A folder that is gone no longer limits the list.
  const open = $derived(folder === "none" || tree.some((f) => f.id === folder) ? folder : "");
  const inside = $derived(open && open !== "none" ? within(open, tree) : null);
  // Filters kept from the last visit start unfolded, so they can't hide.
  // svelte-ignore state_referenced_locally
  const unfolded = !!(folder || category || record || type || from || to);
  const limited = $derived(!!(open || category || record || type || from || to));
  const matching = $derived(rows.filter((d) =>
    (!open || (inside ? d.folder_id !== null && inside.has(d.folder_id) : d.folder_id === null))
    && (!category || d.category === category)
    && (!record || d.links.some((l) => `${l.kind}:${l.record_id}` === record))
    && (!type || group(d.mime) === type)
    && (!from || localDay(d.added_at) >= from) && (!to || localDay(d.added_at) <= to)));
  const used = $derived([...new Set(rows.map((d) => d.category))].sort((a, b) => a.localeCompare(b)));
  const records = $derived([...new Map(rows.flatMap((d) => d.links).map((l) => [`${l.kind}:${l.record_id}`, `${l.title} (${kinds[l.kind].one.toLowerCase()})`]))].sort((a, b) => a[1].localeCompare(b[1])));

  const columns: Column<Listed>[] = [
    { key: "name", label: "Name", value: (d) => d.name },
    { key: "category", label: "Category", value: (d) => categoryName(d.category) },
    { key: "links", label: "Linked to", value: (d) => d.links.map((l) => l.title).join(", ") || null },
    { key: "folder", label: "Folder", value: (d) => folderPath(d.folder_id, tree) || null },
    { key: "type", label: "Type", value: (d) => group(d.mime) },
    { key: "size", label: "Size", value: (d) => d.size, numeric: true },
    { key: "added", label: "Added", value: (d) => d.added_at },
    { key: "actions", label: "Actions", value: () => null, sortable: false },
  ];
  const filters: Filter<Listed>[] = [
    ...(["customer", "plan", "event"] as Kind[]).map((kind) => ({ label: kinds[kind].many, match: (d: Listed) => d.links.some((l) => l.kind === kind) })),
    { label: "Not linked", match: (d) => d.links.length === 0 },
  ];

  const take = (e: Record<string, string>) => ([folder, category, record, type, from, to] = [e.folder ?? "", e.category ?? "", e.record ?? "", e.type ?? "", e.from ?? "", e.to ?? ""]);
  const reset = () => take({});

  // Each action keeps the exact documents it was opened for.
  let acting = $state.raw<Listed[]>([]);
  let moving = $state(false);
  let sorting = $state(false);
  let deleting = $state(false);
  let exporting = $state(false);
  let destination = $state("");
  let chosenCategory = $state("");
  const ids = $derived(acting.map((d) => d.id));
  const links = $derived(acting.reduce((sum, d) => sum + d.links.length, 0));
  const exportIds = $derived(exporting ? ids : []);

  async function run(work: Promise<unknown>) {
    const done = (await work) !== null;
    if (done) selected = selected.filter((id) => !ids.includes(id));
    return done;
  }
  const move = () => run(act(() => documents.bulk(ids, { folder_id: destination || null }), `${plural(ids.length, "document")} moved`));
  const sort = () => run(act(() => documents.bulk(ids, { category: chosenCategory }), `${plural(ids.length, "document")} updated`));
  const remove = () => run(act(() => documents.remove(ids), "Moved to Trash"));

  onMount(() => watchDrag((state) => state === "drop" && void goto("/documents/new")));
</script>

<Hero title="Documents" detail={list.data ? `${plural(list.data.length, "file")}, encrypted` : ""} mood="happy" prop="book">
  {#snippet actions()}<Button href="/documents/new">Add files</Button>{/snippet}
</Hero>
<Section from={all}>{#snippet children(found)}<Folders all={found} bind:at={() => (open === "none" ? "" : open), (next) => (folder = next)} />{/snippet}</Section>
<Section from={list}>
  {#snippet children(everything)}
    {#if everything.length}
      {#snippet more()}
        <div class="grid gap-1.5"><Label for="{uid}-f">Folder</Label><select id="{uid}-f" class="select" bind:value={() => open, (next) => (folder = next)}>{#each folderChoices(tree, "Any folder") as [id, text] (id)}<option value={id}>{text}</option>{/each}<option value="none">No folder</option></select></div>
        <div class="grid gap-1.5"><Label for="{uid}-c">Category</Label><select id="{uid}-c" class="select" bind:value={category}><option value="">Any category</option>{#each used as c (c)}<option value={c}>{categoryName(c)}</option>{/each}</select></div>
        <div class="grid gap-1.5"><Label for="{uid}-r">Linked to</Label><select id="{uid}-r" class="select" bind:value={record}><option value="">Any record</option>{#each records as [key, text] (key)}<option value={key}>{text}</option>{/each}</select></div>
        <div class="grid gap-1.5"><Label for="{uid}-t">Type</Label><select id="{uid}-t" class="select" bind:value={type}><option value="">Any type</option>{#each ["PDF", "Image", "Text", "Other"] as t (t)}<option value={t}>{t}</option>{/each}</select></div>
        <div class="grid gap-1.5"><Label for="{uid}-a">Added from</Label><Input id="{uid}-a" type="date" bind:value={from} /></div>
        <div class="grid gap-1.5"><Label for="{uid}-b">Added to</Label><Input id="{uid}-b" type="date" bind:value={to} /></div>
      {/snippet}
      {#if phone.current}
        {@const active = [open, category, record, type, from, to].filter(Boolean).length}
        <details class="card folded" open={unfolded}>
          <summary class="font-bold">More filters{#if active}<span class="count">{active}</span>{/if}</summary>
          <div class="more mt-3 grid gap-3" role="group" aria-label="More filters">{@render more()}</div>
        </details>
      {:else}
      <section class="more card grid grid-cols-[repeat(auto-fill,minmax(11rem,1fr))] gap-3" aria-label="More filters">
        {@render more()}
      </section>
      {/if}
    {/if}
    <DataList name="documents" {extra} onextra={take} rows={matching} {columns} {filters} find={(d) => `${d.name} ${d.description ?? ""}`} href={(d) => `/documents/${d.id}`} bind:selected>
      {#snippet cell(d, key)}
        {#if key === "category"}<Chip tone="accent">{categoryName(d.category)}</Chip>
        {:else if key === "links"}{d.links.length ? d.links.map((l) => l.title).join(", ") : "Not linked"}
        {:else if key === "folder"}{folderPath(d.folder_id, tree) || "None"}
        {:else if key === "type"}{group(d.mime)}
        {:else if key === "size"}{size(d.size)}{#if d.local === "cloud"} <Chip>Not downloaded</Chip>{/if}
        {:else if key === "added"}{instant(d.added_at)}
        {:else if key === "actions"}<Button variant="ghost" aria-label="Delete {d.name}" onclick={() => { acting = [d]; deleting = true; }}>Delete</Button>
        {:else}{d.name}{/if}
      {/snippet}
      {#snippet phoneCard(d)}
        <a href="/documents/{d.id}" class="card lift grid content-start gap-2">
          <b class="break-words pr-9">{d.name}</b>
          <span class="flex flex-wrap gap-1.5"><Chip tone="accent">{categoryName(d.category)}</Chip><Chip>{group(d.mime)}, {size(d.size)}</Chip>{#if d.local === "cloud"}<Chip>Not downloaded</Chip>{/if}</span>
          <span class="text-muted-foreground truncate text-sm">{d.links.length ? `Linked to ${d.links.map((l) => l.title).join(", ")}` : "Not linked"}</span>
          <span class="text-muted-foreground text-sm">{folderPath(d.folder_id, tree) ? `${folderPath(d.folder_id, tree)}, added ${instant(d.added_at)}` : `Added ${instant(d.added_at)}`}</span>
        </a>
      {/snippet}
      {#snippet selection(chosen)}
        <Button variant="secondary" onclick={() => { acting = chosen; destination = ""; moving = true; }}>Move</Button>
        <Button variant="secondary" onclick={() => { acting = chosen; chosenCategory = ""; sorting = true; }}>Categorize</Button>
        <Button variant="secondary" onclick={() => { acting = chosen; exporting = true; }}>Export</Button>
        <Button variant="ghost" onclick={() => { acting = chosen; deleting = true; }}>Delete</Button>
      {/snippet}
      {#snippet empty()}
        {#if limited}<Empty mood="happy" title="Nothing matches" detail="Try another folder or filter."><Button variant="secondary" onclick={reset}>Clear filters</Button></Empty>
        {:else}<Empty title="No documents yet" detail={touch.current ? "Add files from this device. The originals stay where they are." : "Add files, or drop them on this window. The originals stay where they are."}><Button href="/documents/new">Add files</Button></Empty>{/if}
      {/snippet}
    </DataList>
  {/snippet}
</Section>

<Ask bind:open={moving} title="Move {plural(acting.length, 'document')}" detail="Links to records stay as they are." action="Move" onconfirm={move}>
  <div class="grid gap-1.5"><Label for="{uid}-move">Folder</Label><select id="{uid}-move" class="select" bind:value={destination}>{#each folderChoices(tree) as [id, text] (id)}<option value={id}>{text}</option>{/each}</select></div>
</Ask>
<Ask bind:open={sorting} title="Categorize {plural(acting.length, 'document')}" action="Save category" disabled={!chosenCategory.trim()} onconfirm={sort}>
  <div class="grid gap-1.5"><Label for="{uid}-cat">Category</Label><Input id="{uid}-cat" maxlength={60} list="{uid}-cats" bind:value={chosenCategory} autocomplete="off" /><datalist id="{uid}-cats">{#each categories(rows) as c (c)}<option value={c}></option>{/each}</datalist></div>
</Ask>
<Ask bind:open={deleting} title={acting.length === 1 ? `Move ${acting[0].name} to Trash?` : `Move ${plural(acting.length, "document")} to Trash?`} detail="You can restore this for 30 days." action="Move to Trash" danger onconfirm={remove}>
  <p>{links ? `This also removes ${plural(links, "link")} to other records. Those records stay.` : "Nothing else is linked."}</p>
</Ask>
<Export bind:open={exporting} ids={exportIds} />

<style>
  /* Phones: two filters to a row, so the list starts higher up. */
  @media (max-width: 700px) { .more { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
  .folded { padding-block: 0.6rem; }
  .folded summary { cursor: pointer; }
  .count { display: inline-grid; place-items: center; min-width: 1.4rem; height: 1.4rem; margin-left: 8px; padding: 0 6px; border-radius: var(--pebble-2); background: var(--section-soft); font-size: 12px; font-weight: 800; }
</style>
