<script lang="ts">
  // "Ask Nura about this" in a record page's action row. It opens the panel with a chip for the record, so its name never goes into the message.
  import { Button } from "$lib/components/ui/button";
  import { type AboutKind, panel } from "./chat.svelte";

  let { kind, id, name }: { kind: AboutKind; id: string; name: string } = $props();
</script>

<Button variant="secondary" onclick={(event) => panel.about(kind, id, name, event.currentTarget as Element)}>Ask Nura about this</Button>
