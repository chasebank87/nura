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
  .row { display: flex; align-items: center; gap: 12px; padding: 10px 12px; border-radius: 22px; background: var(--background); transition: background-color 0.15s; }
  .row:has(a:hover) { background: color-mix(in srgb, var(--section) 7%, var(--background)); }
  .row + :global(.row) { margin-top: 7px; }
  a { flex: 1; min-width: 0; }
  a b, a span { display: block; overflow-wrap: anywhere; }
  .closed b { color: var(--muted-foreground); text-decoration: line-through; text-decoration-thickness: 1.5px; }
  .check { display: grid; place-items: center; flex: none; width: 28px; height: 28px; border: 2.5px solid var(--muted-foreground); border-radius: var(--pebble-1); transition: background-color 0.2s, border-color 0.2s, border-radius 0.45s var(--ease-blubber), scale 0.5s var(--ease-blubber); }
  .check:hover { border-color: var(--good); }
  .check:focus-visible { outline: 3px solid var(--ring); outline-offset: 2px; }
  /* The tick draws itself once the task is done. */
  .check :global(svg path) { stroke-dasharray: 24; stroke-dashoffset: 24; transition: stroke-dashoffset 0.28s 0.08s ease-out; }
  .check.on { border-radius: var(--pebble-2); background: var(--good); border-color: var(--good); color: var(--card); }
  .check.on :global(svg path) { stroke-dashoffset: 0; }
  @media (prefers-reduced-motion: reduce) { .check, .check :global(svg path) { transition: none; } }
</style>
