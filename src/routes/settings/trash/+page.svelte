<script lang="ts">
  import { toast } from "svelte-sonner";
  import { act, changed } from "$lib/app/call";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { instant, plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import { taken } from "$lib/app/taken";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { kindName, trash, type Restored, type TrashItem } from "$lib/settings/api";
  import PassphraseAsk from "$lib/settings/PassphraseAsk.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

  const items = new Loaded(trash.list);
  let selected = $state<string[]>([]);
  let purging = $state<string[]>([]);
  let asking = $state(false);

  const name = (i: TrashItem) => (i.main === 1 ? i.title || "Untitled" : `${i.main.toLocaleString()} ${kindName(i.kind, i.main)}`);
  const withOthers = (i: TrashItem) => (i.others ? `with ${plural(i.others, "linked record")}` : "");
  const left = (i: TrashItem) => (i.days_left > 0 ? `${plural(i.days_left, "day")} left` : "Removed at the next check");
  const columns: Column<TrashItem>[] = [
    { key: "title", label: "Name", value: name },
    { key: "kind", label: "Kind", value: (i) => `${kindName(i.kind)} ${withOthers(i)}`.trim() },
    { key: "at", label: "Deleted", value: (i) => i.at },
    { key: "days_left", label: "Time left", value: (i) => i.days_left },
    { key: "restore", label: "Restore", value: () => null, sortable: false },
  ];

  async function restore(item: TrashItem) {
    const restored = (await act(() => trash.restore(item.id), `Restored ${name(item)}`)) as Restored | null;
    for (const { kind, removed, duplicate } of restored?.missing ?? []) {
      toast.warning(duplicate ? taken(kind) : removed ? `A linked ${kindName(kind)} was removed for good, so that link is missing.` : `A linked ${kindName(kind)} is still in Trash.`);
    }
  }

  async function restoreAll(list: TrashItem[]) {
    for (const item of list) await restore(item);
    selected = [];
  }

  function askPurge(ids: string[]) {
    purging = ids;
    asking = true;
  }

  async function purge(passphrase: string) {
    const kept = await trash.purge(purging, passphrase);
    const gone = purging.length - kept;
    selected = [];
    changed.dispatchEvent(new Event("change"));
    if (gone) toast.success(`Removed ${plural(gone, "item")} for good`);
    if (kept) toast.warning(`${plural(kept, "item")} stayed, because other records still need ${kept === 1 ? "it" : "them"}.`);
  }
</script>

<Hero title="Trash" detail="Records stay here for 30 days" />
<SettingsNav />
<Section from={items}>
  {#snippet children(list)}
    <DataList name="trash" rows={list} {columns} sort="at" find={(i) => `${name(i)} ${kindName(i.kind)}`} bind:selected>
      {#snippet cell(i, key)}
        {#if key === "title"}{name(i)}
        {:else if key === "kind"}<span class="capitalize">{kindName(i.kind)}</span> {withOthers(i)}
        {:else if key === "at"}{instant(i.at)}
        {:else if key === "days_left"}{left(i)}
        {:else}<Button size="sm" variant="secondary" aria-label="Restore {name(i)}" onclick={() => restore(i)}>Restore</Button>{/if}
      {/snippet}
      {#snippet phoneCard(i)}
        <div class="card grid content-start gap-2">
          <b class="break-words pr-9">{name(i)}</b>
          <span class="text-muted-foreground text-sm"><span class="capitalize">{kindName(i.kind)}</span> {withOthers(i)}</span>
          <span class="text-sm">Deleted {instant(i.at)}. {left(i)}.</span>
          <span><Button size="sm" variant="secondary" aria-label="Restore {name(i)}" onclick={() => restore(i)}>Restore</Button></span>
        </div>
      {/snippet}
      {#snippet selection(chosen)}
        <Button size="sm" variant="secondary" onclick={() => restoreAll(chosen)}>Restore {plural(chosen.length, "item")}</Button>
        <Button size="sm" variant="destructive" onclick={() => askPurge(chosen.map((i) => i.id))}>Remove for good</Button>
      {/snippet}
      {#snippet empty()}<Empty mood="happy" title="Trash is empty" detail="Deleted records stay here for 30 days. Then Nura deletes them for good." />{/snippet}
    </DataList>
    {#if list.length > 0}
      <div class="note flex flex-wrap items-center gap-3">
        <p class="min-w-52 flex-1">Items are removed for good after 30 days, while Nura is unlocked. Earlier backups, exported files, replaced vaults and migration snapshots can still contain them.</p>
        <Button variant="secondary" onclick={() => askPurge(list.map((i) => i.id))}>Empty Trash</Button>
      </div>
    {/if}
  {/snippet}
</Section>

<PassphraseAsk bind:open={asking} title="Remove {plural(purging.length, 'item')} for good?" action="Remove for good" run={purge}
  detail="This can't be undone. Earlier backups, exported files, replaced vaults and migration snapshots can still contain this data." />
