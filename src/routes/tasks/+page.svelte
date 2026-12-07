<script lang="ts">
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { addDays, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import type { Mood } from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { dues, dueTone, keepFresh, named, priorities, purposes, tasks, when, type Task } from "$lib/tasks/api";
  import MoveAsk from "$lib/tasks/MoveAsk.svelte";
  import TaskRow from "$lib/tasks/TaskRow.svelte";

  const list = new Loaded(() => tasks.list());
  $effect(() => keepFresh(list.reload));
  let selected = $state<string[]>([]);
  let mood = $state<Mood>("happy");
  let moving = $state<string[]>([]);
  let picking = $state(false);
  let gone = $state<string[]>([]);
  let deleting = $state(false);

  const columns: Column<Task>[] = [
    { key: "title", label: "Task", value: (t) => t.title },
    { key: "due", label: "Due", value: (t) => `${t.due_date} ${t.due_time ?? "24:00"}` },
    { key: "state", label: "State", value: (t) => named(dues, t.due) },
    { key: "customer", label: "Customer", value: (t) => t.customer },
    { key: "priority", label: "Priority", value: (t) => priorities.findIndex(([k]) => k === t.priority) },
    { key: "purpose", label: "Purpose", value: (t) => named(purposes, t.purpose) },
  ];
  const open = (t: Task) => t.state === "open";
  const filters = [
    { label: "Open", match: open },
    { label: "Follow-ups", match: (t: Task) => open(t) && !!t.is_follow_up },
    { label: "High priority", match: (t: Task) => open(t) && t.priority === "high" },
    { label: "Completed", match: (t: Task) => t.state === "completed" },
    { label: "Cancelled", match: (t: Task) => t.state === "cancelled" },
  ];
  const groups = dues.map(([key, label]) => ({ label, match: (t: Task) => t.due === key }));

  function react() {
    if (!prefs.celebrations) return;
    mood = "joy";
    setTimeout(() => (mood = "happy"), 1200);
  }

  async function bulk(work: Promise<unknown>) {
    if (await work) selected = [];
  }
  async function remove() {
    const receipt = await act(() => tasks.remove(gone), `${plural(gone.length, "task")} moved to Trash`);
    if (receipt) selected = [];
    return receipt !== null;
  }
</script>

<Hero title="Tasks" detail={list.data ? `${plural(list.data.filter(open).length, "task")} open` : ""} {mood}>
  {#snippet actions()}
    <Button variant="secondary" href="/settings/reminders">Reminders</Button>
    <Button variant="secondary" href="/tasks/group">Tasks for a group</Button>
    <Button href="/tasks/new">New task</Button>
  {/snippet}
</Hero>
<Section from={list}>
  {#snippet children(rows)}
    <DataList name="tasks" {rows} {columns} {filters} {groups} sort="due" bind:selected find={(t) => `${t.title} ${t.customer ?? ""} ${t.event ?? ""} ${t.notes ?? ""}`} href={(t) => `/tasks/${t.id}`}>
      {#snippet card(t)}<TaskRow task={t} oncomplete={react} />{/snippet}
      {#snippet cell(t, key)}
        {#if key === "due"}{when(t)}
        {:else if key === "state"}<Chip tone={dueTone(t.due)}>{named(dues, t.due)}</Chip>
        {:else if key === "customer"}{t.customer ?? "None"}
        {:else if key === "priority"}{named(priorities, t.priority)}
        {:else if key === "purpose"}{named(purposes, t.purpose)}
        {:else}{t.title}{/if}
      {/snippet}
      {#snippet selection(chosen)}
        {@const ids = chosen.map((t) => t.id)}
        {@const n = plural(ids.length, "task")}
        <Button size="sm" variant="secondary" onclick={() => bulk(act(() => tasks.setState(ids, "open"), `${n} reopened`))}>Reopen</Button>
        <Button size="sm" variant="secondary" onclick={() => bulk(act(() => tasks.setState(ids, "cancelled"), `${n} cancelled`))}>Cancel</Button>
        <Button size="sm" variant="secondary" onclick={() => bulk(act(() => tasks.reschedule(ids, addDays(todayText(), 1)), `${n} moved to tomorrow`))}>Move to tomorrow</Button>
        <Button size="sm" variant="secondary" aria-haspopup="dialog" onclick={() => { moving = ids; picking = true; }}>Move to…</Button>
        <Button size="sm" onclick={() => bulk(act(() => tasks.setState(ids, "completed"), `${n} completed`))}>Complete</Button>
        <Button size="sm" variant="ghost" aria-haspopup="dialog" onclick={() => { gone = ids; deleting = true; }}>Delete</Button>
      {/snippet}
      {#snippet empty()}<Empty title="No tasks yet" detail="Tasks you add appear here, sorted by due date."><Button href="/tasks/new">New task</Button></Empty>{/snippet}
    </DataList>
  {/snippet}
</Section>
<MoveAsk bind:open={picking} ids={moving} onmoved={() => (selected = [])} />
<Ask bind:open={deleting} title={`Move ${plural(gone.length, "task")} to Trash?`} detail="You can restore them for 30 days." action="Move to Trash" danger onconfirm={remove}>
  <p>Their document links go to Trash too. The documents themselves stay.</p>
</Ask>
