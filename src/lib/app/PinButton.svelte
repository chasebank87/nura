<script lang="ts">
  import { Pin, PinOff } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import { Button } from "$lib/components/ui/button";
  import { memory } from "./recents.svelte";
  import type { RecordKind } from "./recents";

  // Pins a record to the top of the ⌘K palette. Showing it also records the visit, so a record page needs nothing else.
  // `customer` is the customer a policy belongs to, so the palette can offer to log an activity for them.
  let { kind, id, name, customer }: { kind: RecordKind; id: string; name: string; customer?: string } = $props();

  const pinned = $derived(memory.isPinned({ kind, id }));

  $effect(() => void memory.remember({ kind, id, name, customer }));

  function toggle() {
    if (!pinned && memory.full) return void toast.info("You can pin 20 records. Unpin one first.");
    void memory.toggle({ kind, id, name });
  }
</script>

<Button variant="ghost" size="icon" class="pin-toggle" aria-pressed={pinned} aria-label={pinned ? `Unpin ${name}` : `Pin ${name}`}
  title={pinned ? "Unpin from search" : "Pin to search"} onclick={toggle}>
  {#if pinned}<PinOff aria-hidden="true" />{:else}<Pin aria-hidden="true" />{/if}
</Button>

<style>
  :global(.pin-toggle[data-slot="button"]) { width: 40px; height: 40px; border-radius: var(--pebble-2); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  :global(.pin-toggle[data-slot="button"]:hover) { border-radius: var(--pebble-3); scale: 1.06; }
  :global(.pin-toggle[data-slot="button"][aria-pressed="true"]) { color: var(--section); }
  @media (prefers-reduced-motion: reduce) { :global(.pin-toggle[data-slot="button"]) { transition: none; } :global(.pin-toggle[data-slot="button"]:hover) { scale: none; } }
  :global(:root[data-motion="off"] .pin-toggle[data-slot="button"]:hover) { scale: none; }
</style>
