<script lang="ts">
  import { Check } from "@lucide/svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { dues, dueTone, named, tasks, when, type Task } from "./api";

  let { task, oncomplete }: { task: Task; oncomplete?: (from: HTMLElement) => void } = $props();
  let busy = $state(false);
  const done = $derived(task.state === "completed");

  async function toggle(event: MouseEvent) {
    const button = event.currentTarget as HTMLElement;
    busy = true;
    const open = task.state === "open";
    const receipt = await act(() => tasks.setState([task.id], open ? "completed" : "open"), open ? "Nice, one done." : "Task reopened", `${open ? "Completed" : "Reopened"} ${task.title}`);
    busy = false;
    if (receipt && open) oncomplete?.(button);
  }
</script>

<div class="row" class:closed={task.state !== "open"}>
  <button type="button" class="check" class:on={done} disabled={busy} aria-label="{task.state === 'open' ? 'Complete' : 'Reopen'} {task.title}" onclick={toggle}><Check size={15} strokeWidth={3} aria-hidden="true" /></button>
  <a href="/tasks/{task.id}"><b>{task.title}</b><span class="text-muted-foreground text-sm">{[task.customer ?? task.event, when(task)].filter(Boolean).join(", ")}</span></a>
  {#if task.priority === "high" && task.state === "open"}<Chip tone="bad">High priority</Chip>{/if}
  <Chip tone={dueTone(task.due)}>{named(dues, task.due)}</Chip>
</div>

<style>
  .row { display: flex; align-items: center; gap: 12px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
  .row + :global(.row) { margin-top: 7px; }
  a { flex: 1; min-width: 0; }
  a b, a span { display: block; overflow-wrap: anywhere; }
  .closed b { text-decoration: line-through; }
  .check { display: grid; place-items: center; flex: none; width: 28px; height: 28px; border: 2.5px solid var(--muted-foreground); border-radius: 50%; transition: transform 0.25s cubic-bezier(0.3, 1.8, 0.5, 1); }
  .check:hover { border-color: var(--good); transform: scale(1.1); }
  .check:focus-visible { outline: 3px solid var(--ring); outline-offset: 2px; }
  .check :global(svg) { opacity: 0; }
  .check.on { background: var(--good); border-color: var(--good); color: var(--card); }
  .check.on :global(svg) { opacity: 1; }
  @media (prefers-reduced-motion: reduce) { .check { transition: none; } .check:hover { transform: none; } }
</style>
