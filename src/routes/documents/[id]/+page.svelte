<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { toast } from "svelte-sonner";
  import { act, call } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { instant, plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import PinButton from "$lib/app/PinButton.svelte";
  import { memory } from "$lib/app/recents.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { categoryName, documents, folderPath, folders, group, kinds, refusals, size, why, type Listed } from "$lib/documents/api";
  import Export from "$lib/documents/Export.svelte";
  import LinkPicker from "$lib/documents/LinkPicker.svelte";
  import Preview from "$lib/documents/Preview.svelte";
  import History from "$lib/settings/History.svelte";

  const id = $derived(page.params.id!);
  const found = new Loaded(() => documents.get(page.params.id!));
  const all = new Loaded(folders.list);
  // The route stays when only the id changes, such as from the search box.
  let last = page.params.id;
  $effect(() => {
    if (id === last) return;
    last = id;
    shown = null;
    found.data = undefined;
    found.code = found.problem = "";
    void found.reload();
  });

  let shown = $state<string | null>(null);
  let deleting = $state(false);
  let exporting = $state(false);
  let exportVersion = $state<string | null>(null);
  let working = $state("");
  let problem = $state("");
  $effect(() => { if (found.code === "not_found") void memory.forget({ kind: "document", id }); });

  async function remove() {
    const receipt = await act(() => documents.remove([id]), "Moved to Trash");
    if (receipt) {
      await goto("/documents");
      // After leaving, so the page can't record the visit again. Undo brings it back on the next visit.
      void memory.forget({ kind: "document", id });
    }
    return receipt !== null;
  }

  async function replace(record: Listed) {
    problem = "";
    let token = "";
    try {
      working = "Choosing";
      const [file] = await documents.pick(false);
      if (!file) return;
      token = file.token;
      working = "Encrypting";
      const ready = await documents.prepare(token);
      if (ready.state !== "ready") return void (problem = `${file.name}: ${refusals[ready.state]}. The earlier version is still current.`);
      if (ready.same?.id === record.id) return void (problem = "This document already has that content. Nothing was changed.");
      if (ready.same?.id) toast.info(`${ready.same.name} has the same content`);
      if (await act(() => documents.replace(record.id, token, record.version), "New version added. The earlier one is kept")) shown = null;
    } catch (error) {
      problem = `${why(error)} The earlier version is still current.`;
    } finally {
      working = "";
      // After a save there is nothing left to discard.
      if (token) void call("document_discard", { tokens: [token] }).catch(() => {});
    }
  }
</script>

<Section from={found}>
  {#snippet children({ record, versions })}
    {@const version = versions.find((v) => v.id === (shown ?? record.current_version_id)) ?? versions[0]}
    <Hero title={record.name} detail="{size(version.size)}, added {instant(version.added_at)}" trail={[{ label: "Documents", href: "/documents" }, { label: record.name }]}>
      {#snippet actions()}
        <PinButton kind="document" {id} name={record.name} />
        <Button variant="secondary" href="/documents/{id}/edit">Edit</Button>
        <Button variant="secondary" disabled={!!working} onclick={() => replace(record)}>{working || "Add new version"}</Button>
        <Button onclick={() => { exportVersion = version.id; exporting = true; }}>Export</Button>
        <Button variant="ghost" onclick={() => (deleting = true)}>Delete</Button>
      {/snippet}
    </Hero>
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
    {#if version.id !== record.current_version_id}<p class="note" role="status">You are looking at an earlier version.</p>{/if}
    <div class="split">
      <Preview {version} name={record.name} onexport={() => { exportVersion = version.id; exporting = true; }} />
      <div class="grid gap-3.5">
        <section class="card">
          <h2>About</h2>
          <dl class="facts">
            <dt>Category</dt><dd><Chip tone="accent">{categoryName(record.category)}</Chip></dd>
            <dt>Folder</dt><dd>{all.problem ? "Couldn't load" : folderPath(record.folder_id, all.data ?? []) || "None"}</dd>
            <dt>Type</dt><dd>{group(version.mime)}</dd>
            <dt>Size</dt><dd>{size(version.size)}</dd>
          </dl>
          {#if record.description}<p class="mt-3 whitespace-pre-wrap">{record.description}</p>{/if}
        </section>
        <section class="card grid gap-3">
          <h2>Linked to</h2>
          {#if record.links.length}
            <ul class="grid gap-2">
              {#each record.links as l (l.id)}
                <li class="flex items-center gap-2">
                  <span class="min-w-0 flex-1"><a class="block truncate font-bold" href="{kinds[l.kind].path}{l.record_id}">{l.title}</a><span class="text-muted-foreground text-sm">{kinds[l.kind].one}</span></span>
                  <Button variant="ghost" aria-label="Remove link to {l.title}" onclick={() => act(() => documents.unlink(l.id), "Link removed")}>Remove</Button>
                </li>
              {/each}
            </ul>
          {:else}<p class="text-muted-foreground">Not linked to any record.</p>{/if}
          <LinkPicker taken={record.links.map((l) => ({ kind: l.kind, id: l.record_id }))} onpick={(t) => act(() => documents.link([id], { kind: t.kind, id: t.id }), `Linked to ${t.title}`)} />
        </section>
        <section class="card">
          <h2>Versions</h2>
          <ul class="mt-2 grid gap-2">
            {#each versions as v (v.id)}
              <li class="flex flex-wrap items-center gap-2">
                <span class="min-w-32 flex-1"><b>{instant(v.added_at)}</b> <span class="text-muted-foreground text-sm">{size(v.size)}{v.local === "cloud" ? ", not downloaded" : ""}</span></span>
                {#if v.id === record.current_version_id}<Chip tone="good">Current</Chip>
                {:else}<Button variant="ghost" aria-label="Make the version from {instant(v.added_at)} current" onclick={async () => { if (await act(() => documents.useVersion(id, v.id, record.version), "Current version changed")) shown = null; }}>Make current</Button>{/if}
                {#if v.id !== version.id}<Button variant="ghost" aria-label="View the version from {instant(v.added_at)}" onclick={() => (shown = v.id)}>View</Button>{/if}
              </li>
            {/each}
          </ul>
        </section>
      </div>
    </div>
    <History table="document" {id} />
    <Ask bind:open={deleting} title="Move {record.name} to Trash?" detail="You can restore this for 30 days." action="Move to Trash" danger onconfirm={remove}>
      <p>{record.links.length ? `This also removes ${plural(record.links.length, "link")} to other records. Those records stay.` : "Nothing else is linked."}{versions.length > 1 ? ` All ${versions.length} versions go with it.` : ""}</p>
    </Ask>
    <Export bind:open={exporting} ids={[id]} version={exportVersion} />
  {/snippet}
</Section>
