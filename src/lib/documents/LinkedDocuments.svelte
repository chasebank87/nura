<script lang="ts">
  import { instant } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { addHref, categoryName, documents, size, type Kind } from "./api";

  // The documents of one record, for that record's own page.
  let { kind, id, title }: { kind: Kind; id: string; title: string } = $props();
  const list = new Loaded(documents.list);
  const mine = $derived((list.data ?? []).filter((d) => d.links.some((l) => l.kind === kind && l.record_id === id)));
</script>

<Section from={list}>
  {#snippet children()}
    <section class="card">
      <div class="flex items-center gap-2"><h2 class="flex-1">Documents</h2><Button variant="secondary" href={addHref(kind, id, title)}>Add files</Button></div>
      {#if mine.length}
        <ul class="mt-2 grid gap-2">{#each mine as d (d.id)}<li><a class="font-bold" href="/documents/{d.id}">{d.name}</a> <span class="text-muted-foreground text-sm">{categoryName(d.category)}, {size(d.size)}, added {instant(d.added_at)}</span></li>{/each}</ul>
      {:else}<p class="text-muted-foreground mt-2">No documents yet.</p>{/if}
    </section>
  {/snippet}
</Section>
