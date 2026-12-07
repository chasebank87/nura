<script lang="ts">
  // The review sheet of Nura's plan (spec §7.5). Every row is read from the vault on this device, with real names and
  // titles. Only the checked rows are added, in one change that can be undone. Rust checks each person's permission and
  // the enrollment periods again on Add.
  import { act, asError, changed, explain, offerUndo } from "$lib/app/call";
  import { day } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import * as Dialog from "$lib/components/ui/dialog";
  import { tasks } from "$lib/tasks/api";
  import { plan, type Sheet, type Spec } from "./api";
  import { ASKED, CHECK_FIRST, CHECK_FIRST_NOTE, EMPTY, LEFT_OUT, NOT_SENT, STILL_OPEN, TITLE, addLabel, byDay, channelLabel, resultLine } from "./sheet";

  let { spec, onclose }: { spec: Spec; onclose: () => void } = $props();
  const uid = $props.id();

  let sheet = $state.raw<Sheet | null>(null);
  let unchecked = $state.raw<Set<string>>(new Set());
  let asked = $state.raw<string[]>([]);
  let problem = $state("");
  let done = $state("");
  let busy = $state(false);

  $effect(() => void load(spec, asked));

  async function load(s: Spec, a: string[]) {
    problem = "";
    try {
      sheet = await plan.sheet(s, a);
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  const checked = $derived(sheet ? sheet.rows.filter((r) => !unchecked.has(r.key)).map((r) => r.key) : []);

  function toggle(key: string, on: boolean) {
    const next = new Set(unchecked);
    if (on) next.delete(key);
    else next.add(key);
    unchecked = next;
  }

  async function add() {
    if (!sheet || busy || !checked.length) return;
    busy = true;
    problem = "";
    try {
      const applied = await plan.apply(spec, asked, checked);
      done = resultLine(applied);
      if (applied.batch) offerUndo({ batch: applied.batch, id: null }, done, "Nura's plan");
      changed.dispatchEvent(new Event("change"));
      await load(spec, asked);
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  async function moveOpen(first: string) {
    if (!sheet) return;
    const ids = sheet.still_open.map((o) => o.id);
    if (await act(() => tasks.reschedule(ids, first), `Moved ${ids.length === 1 ? "1 task" : `${ids.length} tasks`} to ${day(first)}`)) await load(spec, asked);
  }
</script>

<Dialog.Root open onOpenChange={(open) => { if (!open) onclose(); }}>
  <Dialog.Content class="plan sm:max-w-2xl" aria-describedby="{uid}-note">
    <Dialog.Header>
      <Dialog.Title>{TITLE}</Dialog.Title>
      <Dialog.Description id="{uid}-note">{NOT_SENT}</Dialog.Description>
    </Dialog.Header>
    {#if !sheet && !problem}
      <p class="text-muted-foreground text-sm" role="status">Loading</p>
    {:else if sheet}
      {#if sheet.reminder}<p class="note">{sheet.reminder}</p>{/if}
      {#if !sheet.rows.length}<p class="text-muted-foreground">{EMPTY}</p>{/if}
      {#each byDay(sheet.rows) as group (group.due)}
        <section class="day" aria-labelledby="{uid}-{group.due}">
          <h3 id="{uid}-{group.due}">{group.label}</h3>
          <ul>
            {#each group.rows as row (row.key)}
              <li>
                <label class="row">
                  <Checkbox checked={!unchecked.has(row.key)} onCheckedChange={(on) => toggle(row.key, on === true)} aria-label={row.title} />
                  <span class="grid gap-0.5">
                    <span class="font-semibold">{row.title}</span>
                    <span class="text-muted-foreground text-sm">{channelLabel(row.channel)} · {row.reason}</span>
                  </span>
                </label>
              </li>
            {/each}
          </ul>
        </section>
      {/each}
      {#if sheet.check_first.length}
        <section class="check" aria-labelledby="{uid}-check">
          <h3 id="{uid}-check">{CHECK_FIRST}</h3>
          <p class="text-muted-foreground text-sm">{CHECK_FIRST_NOTE}</p>
          <ul>
            {#each sheet.check_first as h (h.key)}
              <li class="held">
                {#if h.customer}<a class="underline" href="/customers/{h.customer}">{h.name}</a>{:else}<span>{h.name}</span>{/if}
                <span class="text-muted-foreground text-sm">{h.reason}</span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
      {#if sheet.left_out.length}
        <details class="group">
          <summary>{LEFT_OUT} <span class="count">{sheet.left_out.length}</span></summary>
          <ul>
            {#each sheet.left_out as h (h.key)}
              <li class="held">
                <span>{h.name}</span>
                <span class="text-muted-foreground text-sm">{h.reason}</span>
                {#if h.can_ask}<button type="button" class="link" onclick={() => (asked = asked.includes(h.key) ? asked : [...asked, h.key])}>{ASKED}</button>{/if}
              </li>
            {/each}
          </ul>
        </details>
      {/if}
      {#if sheet.still_open.length}
        {@const first = sheet.first_day}
        <section class="open" aria-labelledby="{uid}-open">
          <h3 id="{uid}-open">{STILL_OPEN}</h3>
          <ul>{#each sheet.still_open as o (o.id)}<li><a class="underline" href="/tasks/{o.id}">{o.title}</a></li>{/each}</ul>
          <Button size="sm" variant="secondary" onclick={() => moveOpen(first)}>Move to {day(first)}</Button>
        </section>
      {/if}
    {/if}
    {#if done}<p class="note" role="status">{done}</p>{/if}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
    <Dialog.Footer>
      <Button variant="secondary" onclick={onclose}>Close</Button>
      <Button disabled={busy || !checked.length} onclick={add}>{busy ? "Adding" : addLabel(checked.length)}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<style>
  :global([data-slot="dialog-content"].plan) { max-height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 2rem); overflow: auto; }
  .day { display: grid; gap: 6px; }
  .day h3, .check h3, .open h3 { font-weight: 800; }
  .day ul, .check ul, .open ul, .group ul { display: grid; gap: 4px; }
  .row { display: flex; align-items: flex-start; gap: 12px; padding: 10px 14px; border-radius: var(--pebble-2); background: var(--section-soft); cursor: pointer; }
  .row :global([data-slot="checkbox"]) { margin-top: 3px; }
  .check { display: grid; gap: 6px; padding: 12px 14px; border-radius: var(--pebble-3); outline: 2px solid var(--section); }
  .held { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; padding: 4px 0; }
  .group { padding: 8px 14px; border-radius: var(--pebble-4); background: var(--section-soft); }
  .group summary { display: flex; align-items: center; gap: 8px; min-height: 36px; cursor: pointer; font-weight: 700; }
  .count { margin-left: auto; font-variant-numeric: tabular-nums; color: var(--muted-foreground); }
  .open { display: grid; justify-items: start; gap: 6px; padding: 12px 14px; border-radius: var(--pebble-1); background: var(--section-soft); }
  .link { min-height: 32px; text-decoration: underline; font-weight: 700; }
  @media (pointer: coarse) { .row { min-height: 44px; } .group summary, .link { min-height: 44px; } }
</style>
