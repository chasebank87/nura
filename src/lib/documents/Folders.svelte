<script lang="ts">
  import { act } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { folderChoices, folderPath, folders, within, type Folder } from "./api";

  let { all, at = $bindable() }: { all: Folder[]; at: string } = $props();

  const uid = $props.id();
  const current = $derived(all.find((f) => f.id === at));
  const shown = $derived(all.filter((f) => f.parent_id === (current?.id ?? null)));
  const total = (f: Folder) => {
    const inside = within(f.id, all);
    return all.reduce((sum, o) => sum + (inside.has(o.id) ? o.documents : 0), 0);
  };

  let editing = $state(false);
  let target = $state<Folder | null>(null);
  let name = $state("");
  let parent = $state("");
  const parents = $derived.by(() => {
    const inside = target ? within(target.id, all) : new Set<string>();
    return folderChoices(all.filter((f) => !inside.has(f.id)), "Top level").map(([id]) => [id, id ? folderPath(id, all) : "Top level"]);
  });

  function edit(folder: Folder | null) {
    [target, name, parent] = [folder, folder?.name ?? "", folder ? (folder.parent_id ?? "") : (current?.id ?? "")];
    editing = true;
  }

  async function save() {
    const patch = { name, parent_id: parent || null };
    return (await act(() => folders.save(target?.id ?? null, patch, target?.version ?? null), target ? "Folder saved" : "Folder added")) !== null;
  }

  let deleting = $state(false);
  let preview = $state<{ inside: number; folders: number; documents: number }>();
  let contents = $state<"up" | "trash">("up");
  async function askDelete(folder: Folder) {
    [target, contents] = [folder, "up"];
    preview = await folders.preview(folder.id).catch(() => undefined);
    deleting = true;
  }
  async function remove() {
    const gone = target!;
    const receipt = await act(() => folders.remove(gone.id, contents), "Folder moved to Trash");
    if (receipt && at === gone.id) at = gone.parent_id ?? "";
    return receipt !== null;
  }
</script>

<div class="flex flex-wrap items-center gap-2">
  {#if current}
    <button type="button" class="pill" onclick={() => (at = current.parent_id ?? "")}>Back</button>
    <h2 class="mr-auto break-words">{folderPath(current.id, all)}</h2>
    <Button variant="ghost" onclick={() => edit(current)}>Rename or move</Button>
    <Button variant="ghost" onclick={() => askDelete(current)}>Delete folder</Button>
  {:else}<h2 class="mr-auto">Folders</h2>{/if}
  <Button variant="secondary" onclick={() => edit(null)}>New folder</Button>
</div>
{#if shown.length}
  <div class="tiles">
    {#each shown as f (f.id)}
      <button type="button" class="folder" onclick={() => (at = f.id)}>
        <svg viewBox="0 0 160 100" preserveAspectRatio="none" aria-hidden="true">
          <path d="M4 22Q4 6 20 6H52Q64 6 70 16T86 24H140Q156 24 156 40V80Q156 96 140 96H20Q4 96 4 80z" />
          <path class="flap" d="M4 46Q4 34 18 34H142Q156 34 156 46V80Q156 96 140 96H20Q4 96 4 80z" />
        </svg>
        <b class="break-words">{f.name}</b><span class="text-sm">{plural(total(f), "document")}</span>
      </button>
    {/each}
  </div>
{/if}

<Ask bind:open={editing} title={target ? `Edit ${target.name}` : "New folder"} action="Save folder" disabled={!name.trim()} onconfirm={save}>
  <div class="grid gap-1.5"><Label for="{uid}-name">Name</Label><Input id="{uid}-name" maxlength={100} bind:value={name} autocomplete="off" /></div>
  <div class="grid gap-1.5"><Label for="{uid}-parent">Inside</Label><select id="{uid}-parent" class="select" bind:value={parent}>{#each parents as [id, text] (id)}<option value={id}>{text}</option>{/each}</select></div>
</Ask>

<Ask bind:open={deleting} title="Move {target?.name ?? 'this folder'} to Trash?" action="Move to Trash" danger disabled={!preview} onconfirm={remove}>
  {#if !preview}<p role="alert">What is inside couldn't be counted, so nothing can be deleted.</p>
  {:else if preview.inside === 0}<p>This folder is empty.</p>
  {:else}
    <p>Inside: {plural(preview.documents, "document")} and {plural(preview.folders, "folder")}.</p>
    <fieldset class="grid gap-2">
      <legend class="mb-1 font-bold">What should happen to them?</legend>
      <label class="flex items-center gap-2"><input type="radio" bind:group={contents} value="up" /> Move them up one level</label>
      <label class="flex items-center gap-2"><input type="radio" bind:group={contents} value="trash" /> Move them to Trash too. You can restore them for 30 days</label>
    </fieldset>
  {/if}
</Ask>

<style>
  .tiles { display: grid; grid-template-columns: repeat(auto-fill, minmax(170px, 1fr)); gap: 14px; }
  .folder { position: relative; display: grid; gap: 2px; padding: 60px 20px 18px; text-align: left; border-radius: 24px; }
  .folder svg { position: absolute; inset: 0; width: 100%; height: 100%; fill: var(--section-soft); }
  .folder .flap { fill: var(--section); opacity: 0.32; transform-origin: 50% 100%; transition: transform 0.35s cubic-bezier(0.3, 1.6, 0.5, 1); }
  @media (hover: hover) { .folder:hover .flap { transform: skewX(-5deg) scaleY(0.9); } }
  .folder b, .folder span { position: relative; }
  @media (prefers-reduced-motion: reduce) { .folder .flap { transition: none; } .folder:hover .flap { transform: none; } }
</style>
