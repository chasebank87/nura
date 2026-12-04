<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { documents, folders } from "$lib/documents/api";
  import DocumentForm from "$lib/documents/DocumentForm.svelte";

  const found = new Loaded(() => Promise.all([documents.get(page.params.id!), folders.list(), documents.list()]));
</script>

<Section from={found}>{#snippet children([document, all, list])}<DocumentForm record={document.record} folders={all} {list} />{/snippet}</Section>
