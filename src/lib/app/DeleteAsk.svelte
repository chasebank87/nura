<script lang="ts">
  import Ask from "./Ask.svelte";
  import { call } from "./call";
  import { plural } from "./format";
  // Counts what a deletion takes along. When the count can't be read, nothing can be deleted.
  let { open = $bindable(), table, id, title, note = "", onconfirm }: {
    open: boolean; table: "policy" | "plan" | "task" | "activity"; id: string; title: string; note?: string; onconfirm: () => unknown;
  } = $props();
  type Links = { events: number; documents: number; tasks: number; activities: number };
  let links = $state<Links>();
  let checked = $state(false);

  $effect(() => {
    if (!open) return;
    links = undefined;
    checked = false;
    let current = true;
    call<Links>("record_links", { table, id }).then((found) => { if (current) links = found; }, () => {}).finally(() => { if (current) checked = true; });
    return () => { current = false; };
  });

  const list = (parts: string[]) => (parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : parts[0]);
  const going = $derived(links ? list([...(table === "policy" ? [plural(links.events, "event link")] : []), plural(links.documents, "document link")]) : "");
  const staying = $derived(!links ? "" : table === "policy"
    ? `Staying: ${list([plural(links.tasks, "task"), plural(links.activities, "activity", "activities")])}. They lose this link until you restore the policy.`
    : table === "activity" ? `Staying: ${plural(links.tasks, "follow-up task")}.` : "");
</script>

<Ask bind:open {title} detail="You can restore this for 30 days." action="Move to Trash" danger disabled={!links} {onconfirm}>
  {#if links}
    <p>Also going to Trash: {going}. The documents themselves stay.</p>
    {#if staying}<p>{staying}</p>{/if}
    {#if note}<p>{note}</p>{/if}
  {:else if checked}<p role="alert">The related records couldn't be counted, so nothing can be deleted.</p>
  {:else}<p role="status">Counting related records</p>{/if}
</Ask>
