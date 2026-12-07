<script lang="ts">
  import type { Snippet } from "svelte";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  // A short decision. Never open one from inside another.
  let { open = $bindable(), title, detail = "", action, cancel = "Cancel", danger = false, disabled = false, onconfirm, children }: {
    open: boolean; title: string; detail?: string; action: string; cancel?: string; danger?: boolean; disabled?: boolean;
    onconfirm: () => unknown; children?: Snippet;
  } = $props();
  let busy = $state(false);

  async function confirm() {
    busy = true;
    try {
      if ((await onconfirm()) !== false) open = false;
    } finally {
      busy = false;
    }
  }
</script>

<Dialog.Root bind:open>
  <!-- A click outside must not lose what was typed. -->
  <Dialog.Content interactOutsideBehavior={children ? "ignore" : "close"}>
    <Dialog.Header>
      <Dialog.Title>{title}</Dialog.Title>
      {#if detail}<Dialog.Description>{detail}</Dialog.Description>{/if}
    </Dialog.Header>
    {@render children?.()}
    <Dialog.Footer>
      <Button variant="secondary" onclick={() => (open = false)}>{cancel}</Button>
      <Button variant={danger ? "destructive" : "default"} disabled={busy || disabled} onclick={confirm}>{action}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
