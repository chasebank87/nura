<script lang="ts">
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { counties, customers } from "./api";
  import Merge from "./Merge.svelte";
  let { keep, other }: { keep: string; other: string } = $props();
  const loaded = new Loaded(async () => ({ preview: await customers.mergePreview(keep, other), states: await counties().catch(() => []) }));
</script>

<Section from={loaded}>{#snippet children(x)}<Merge preview={x.preview} states={x.states} />{/snippet}</Section>
