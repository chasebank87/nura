<script lang="ts">
  import { untrack } from "svelte";
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import { todayText } from "$lib/app/format";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { tasks } from "./api";
  import { dayName, isDay, moveAction, picks } from "./moves";

  // Moves one or more tasks to another day. Times stay as they are.
  let { open = $bindable(), ids, title = "", due = "", onmoved }: {
    open: boolean; ids: string[]; title?: string; due?: string; onmoved?: () => void;
  } = $props();
  const uid = $props.id();
  let chosen = $state("");
  let today = $state(todayText());
  const quick = $derived(picks(today));
  const name = $derived(isDay(chosen) ? dayName(chosen, today) : "");
  const same = $derived(ids.length === 1 && chosen === due);

  // Each time it opens, count from the current day and start on Tomorrow.
  // A reload while it's open must not undo the user's choice.
  $effect(() => {
    if (!open) return;
    untrack(() => {
      today = todayText();
      const first = picks(today)[0].day;
      chosen = first === due && ids.length === 1 ? "" : first;
    });
  });

  async function move() {
    const n = ids.length;
    const label = n === 1 && title ? `Moved ${title} to ${name}` : undefined;
    const receipt = await act(() => tasks.reschedule(ids, chosen), n === 1 ? `Moved to ${name}` : `${n.toLocaleString()} tasks moved to ${name}`, label);
    if (!receipt) return false;
    onmoved?.();
  }
</script>

<Ask bind:open title={ids.length === 1 ? "Move this task" : `Move ${ids.length.toLocaleString()} tasks`}
  detail={due ? `It's due ${dayName(due, today)}. The time stays the same.` : "Times stay the same."}
  action={same ? "Already due that day" : name ? moveAction(ids.length, name) : "Pick a day"} disabled={!name || same} onconfirm={move}>
  <div class="grid gap-3">
    <div class="flex flex-wrap gap-1.5" role="group" aria-label="Quick picks">
      {#each quick as p (p.label)}
        <button type="button" class="pill quick" aria-pressed={chosen === p.day} onclick={() => (chosen = p.day)}>{p.label}</button>
      {/each}
    </div>
    <div class="grid gap-1"><Label for="{uid}-day">Or pick a date</Label><Input id="{uid}-day" type="date" bind:value={chosen} /></div>
  </div>
</Ask>

<style>
  .quick { background: var(--secondary); transition: background-color 0.15s, scale 0.4s var(--ease-blubber); }
  @media (hover: hover) { .quick:hover { color: var(--foreground); } }
  .quick:active { scale: 0.95; }
  .quick[aria-pressed="true"] { background: var(--section-soft); box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--section) 45%, transparent); }
  .quick:focus-visible { outline: 3px solid var(--ring); outline-offset: 2px; }
  @media (prefers-reduced-motion: reduce) { .quick { transition: none; } }
</style>
