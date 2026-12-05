<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  type Item = { id: string; title: string; detail: string; note?: { text: string; tone: "good" | "warn" | "bad" } };
  // Type to narrow, then choose one. The list is plain buttons, so Tab and Enter work.
  let { label, items, onpick, none, action = "" }: { label: string; items: Item[]; onpick: (id: string) => void; none: string; action?: string } = $props();

  const uid = $props.id();
  let text = $state("");
  const found = $derived.by(() => {
    const words = text.toLowerCase().split(/\s+/).filter(Boolean);
    return items.filter((i) => words.every((w) => `${i.title} ${i.detail}`.toLowerCase().includes(w)));
  });
</script>

<div class="grid grid-cols-[minmax(0,1fr)] gap-2">
  <Label for={uid}>{label}</Label>
  <Input id={uid} type="search" autocomplete="off" bind:value={text} onkeydown={(e: KeyboardEvent) => e.key === "Enter" && e.preventDefault()} />
  <ul class="grid max-h-72 grid-cols-[minmax(0,1fr)] gap-1 overflow-auto p-1">
    {#each found.slice(0, 20) as item (item.id)}
      <li class="min-w-0">
        <button type="button" class="pick" onclick={() => onpick(item.id)}>
          <span class="min-w-0 flex-1"><b class="block truncate">{item.title}</b><span class="text-muted-foreground block truncate text-sm">{item.detail}</span></span>
          {#if item.note}<span class="shrink-0"><Chip tone={item.note.tone}>{item.note.text}</Chip></span>{/if}
          {#if action}<span class="pill shrink-0">{action}</span>{/if}
        </button>
      </li>
    {/each}
  </ul>
  <p class="text-muted-foreground text-sm" role="status">{items.length === 0 ? none : found.length === 0 ? "Nothing matches." : found.length > 20 ? `Showing 20 of ${found.length}. Type to narrow.` : ""}</p>
</div>

<style>
  .pick { display: flex; width: 100%; align-items: center; justify-content: space-between; gap: 10px; padding: 8px 12px; border-radius: 18px; text-align: left; background: var(--secondary); }
  @media (hover: hover) { .pick:hover { background: var(--section-soft); } }
</style>
