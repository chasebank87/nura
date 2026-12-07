<script lang="ts">
  // The `show` panel for a set: its frozen members with their names, read on the device. Nothing is sent.
  // Ticket 22 adds paging, sections and the view for untrusted context.
  import { call } from "$lib/app/call";
  import { plural } from "$lib/app/format";
  import * as Dialog from "$lib/components/ui/dialog";

  type Members = { kind: "customer" | "policy" | "task" | "event"; members: { id: string; label: string }[]; gone: number };
  let { conversation, handle = $bindable() }: { conversation: string; handle: string | null } = $props();
  let found = $state.raw<Members | null | undefined>(undefined);
  const where: Record<Members["kind"], string> = { customer: "/customers/", policy: "/policies/", task: "/tasks/", event: "/events/" };
  $effect(() => {
    if (!handle) return;
    found = undefined;
    void call<Members | null>("ai_show_set", { conversation, handle }).then((m) => (found = m), () => (found = null));
  });
</script>

<Dialog.Root bind:open={() => handle !== null, (open) => { if (!open) handle = null; }}>
  <Dialog.Content>
    <Dialog.Header>
      <Dialog.Title>{found ? plural(found.members.length, found.kind === "customer" ? "person" : "record", found.kind === "customer" ? "people" : "records") : "The list"}</Dialog.Title>
      <Dialog.Description>Shown from your vault on this device. Nura didn't send these names.</Dialog.Description>
    </Dialog.Header>
    {#if found === undefined}<p class="text-muted-foreground" role="status">Loading</p>
    {:else if found === null}<p>Nura can't show this list.</p>
    {:else}
      <ul class="grid max-h-96 gap-1 overflow-auto">
        {#each found.members as m (m.id)}<li><a class="row" href={where[found.kind] + m.id} onclick={() => (handle = null)}>{m.label}</a></li>{/each}
      </ul>
      {#if found.gone}<p class="text-muted-foreground text-sm">{plural(found.gone, "record")} in the list {found.gone === 1 ? "is" : "are"} in Trash or not on this device.</p>{/if}
    {/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  .row { display: flex; align-items: center; min-height: 44px; padding: 0 12px; border-radius: 16px; }
  @media (hover: hover) { .row:hover { background: var(--accent); } }
</style>
