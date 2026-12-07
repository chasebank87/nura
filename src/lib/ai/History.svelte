<script lang="ts">
  // Past conversations: search by their local titles, pin and delete. Conversations sync, so deleting one deletes it everywhere.
  import { Pin, PinOff, Trash2 } from "@lucide/svelte";
  import { act, asError, call, changed, explain } from "$lib/app/call";
  import { Input } from "$lib/components/ui/input";
  import { panel } from "./chat.svelte";

  type Listed = { id: string; title: string | null; pinned: boolean; public_only: boolean; updated: number };
  let search = $state("");
  let list = $state.raw<Listed[] | null>(null);
  let problem = $state("");

  async function load() {
    try {
      list = await call<Listed[]>("ai_conversations", { search });
      problem = "";
    } catch (error) {
      problem = explain(asError(error));
    }
  }
  $effect(() => {
    void search;
    const timer = setTimeout(load, 120);
    return () => clearTimeout(timer);
  });
  $effect(() => {
    const again = () => void load();
    changed.addEventListener("change", again);
    return () => changed.removeEventListener("change", again);
  });

  async function pin(c: Listed) {
    try {
      await call("ai_conversation_pin", { conversation: c.id, pinned: !c.pinned });
      await load();
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function remove(c: Listed) {
    const done = await act(() => call("ai_conversation_delete", { conversation: c.id }), "Conversation deleted");
    if (done && panel.conversation === c.id) panel.fresh();
    await load();
  }

  const day = (at: number) => new Date(at * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
</script>

<section class="history" aria-label="Conversations">
  <Input type="search" placeholder="Search conversations" aria-label="Search conversations" bind:value={search} />
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  {#if list && list.length === 0}<p class="text-muted-foreground text-sm">{search ? "No conversation has that in its title." : "No conversations yet."}</p>{/if}
  <ul>
    {#each list ?? [] as c (c.id)}
      <li>
        <button type="button" class="open" aria-current={panel.conversation === c.id ? "true" : undefined} onclick={() => panel.pick(c.id)}>
          <span class="title">{c.title ?? "Untitled conversation"}</span><span class="text-muted-foreground text-xs">{day(c.updated)}</span>
        </button>
        <button type="button" class="icon" aria-pressed={c.pinned} aria-label="{c.pinned ? 'Unpin' : 'Pin'} {c.title ?? 'conversation'}" onclick={() => pin(c)}>{#if c.pinned}<PinOff size={16} aria-hidden="true" />{:else}<Pin size={16} aria-hidden="true" />{/if}</button>
        <button type="button" class="icon" aria-label="Delete {c.title ?? 'conversation'}" onclick={() => remove(c)}><Trash2 size={16} aria-hidden="true" /></button>
      </li>
    {/each}
  </ul>
</section>

<style>
  .history { display: grid; gap: 10px; align-content: start; }
  ul { display: grid; gap: 4px; }
  li { display: flex; align-items: center; gap: 4px; }
  .open { flex: 1; min-width: 0; min-height: 44px; display: grid; gap: 2px; padding: 8px 12px; border-radius: 18px; text-align: left; }
  .open[aria-current] { background: var(--section-soft); }
  @media (hover: hover) { .open:hover { background: var(--accent); } }
  .title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 600; }
  .icon { display: grid; place-items: center; flex: none; width: 44px; height: 44px; border-radius: var(--pebble-4); color: var(--muted-foreground); }
  .icon[aria-pressed="true"] { color: var(--section); }
</style>
