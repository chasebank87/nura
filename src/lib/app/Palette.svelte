<script lang="ts">
  import { goto } from "$app/navigation";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Input } from "$lib/components/ui/input";
  import { call, undo, undos } from "./call";

  let { open = $bindable() }: { open: boolean } = $props();

  type Hit = { kind: string; id: string; title: string; detail: string | null };
  const commands = [
    ["New customer", "/customers/new"], ["New policy", "/policies/new"], ["New plan", "/plans/new"], ["Log activity", "/activities/new"],
    ["New task", "/tasks/new"], ["New event", "/events/new"], ["Add documents", "/documents/new"], ["Security settings", "/settings/security"], ["Back up", "/settings/backup"], ["Open Trash", "/settings/trash"], ["Tasks for a group", "/tasks/group"], ["Import customers", "/customers/import"], ["Scan printouts", "/customers/scan"], ["Copy plans to a new year", "/plans/copy"],
  ];
  const places: Record<string, [string, string]> = {
    customer: ["Customers", "/customers/"], plan: ["Plans", "/plans/"], event: ["Events", "/events/"], task: ["Tasks", "/tasks/"],
    document: ["Documents", "/documents/"], policy: ["Policies", "/policies/"],
  };
  let text = $state("");
  let hits = $state<Hit[]>([]);
  let searched = $state("");
  let failed = $state(false);
  let active = $state(0);

  const matching = $derived(commands.filter(([c]) => c.toLowerCase().includes(text.trim().toLowerCase())));
  // When nothing at all matches, every command is still offered.
  const offered = $derived(matching.length || hits.length ? matching : commands);
  // Everything since the unlock, so a change can be undone long after its message is gone.
  const recent = $derived(open ? undos.list().filter((c) => `undo ${c.label}`.toLowerCase().includes(text.trim().toLowerCase())).slice(0, 8) : []);
  type Item = { group: string; key: string; title: string; detail: string; run: () => unknown };
  const items = $derived<Item[]>([
    ...hits.map((h) => ({ group: places[h.kind][0], title: h.title, detail: h.detail ?? "", key: h.kind + h.id, run: () => goto(places[h.kind][1] + h.id) })),
    ...offered.map(([title, to]) => ({ group: "Actions", title, detail: "", key: to, run: () => goto(to) })),
    ...recent.map((c) => ({ group: "Undo a change", title: `Undo: ${c.label}`, detail: "", key: c.batch, run: () => undo(c.batch) })),
  ]);

  $effect(() => {
    const wanted = text;
    if (!wanted.trim()) { hits = []; searched = ""; return; }
    const timer = setTimeout(async () => {
      const found = await call<Hit[]>("search", { text: wanted }).catch(() => null);
      if (wanted === text) { hits = found ?? []; failed = found === null; searched = wanted; active = 0; }
    }, 90);
    return () => clearTimeout(timer);
  });

  function pick(item: Item) {
    open = false;
    text = "";
    void item.run();
  }

  function keys(event: KeyboardEvent) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      active = (active + (event.key === "ArrowDown" ? 1 : -1) + items.length) % Math.max(1, items.length);
      document.getElementById(`hit-${active}`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter" && items[active]) {
      event.preventDefault();
      pick(items[active]);
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="palette" showCloseButton={false}>
    <Dialog.Title class="sr-only">Search</Dialog.Title>
    <Input type="search" placeholder="Search people, plans and files" aria-label="Search" role="combobox" aria-expanded="true" aria-controls="hits"
      aria-activedescendant={items.length ? `hit-${active}` : undefined} bind:value={text} onkeydown={keys} autofocus />
    <ul id="hits" role="listbox" aria-label="Results" class="max-h-96 overflow-auto">
      {#if searched && searched === text && hits.length === 0}<li class="text-muted-foreground p-2" role="presentation">{failed ? "Search didn't work. Change the words to try again." : "No matching records. You can still run an action below."}</li>{/if}
      {#each items as item, i (item.group + item.key)}
        {#if i === 0 || items[i - 1].group !== item.group}<li role="presentation" class="text-muted-foreground px-3 pt-3 text-sm font-bold">{item.group}</li>{/if}
        <li id="hit-{i}" role="option" aria-selected={i === active}>
          <button type="button" tabindex="-1" class="hit" onpointermove={() => (active = i)} onclick={() => pick(item)}><b>{item.title}</b> <span class="text-muted-foreground">{item.detail}</span></button>
        </li>
      {/each}
    </ul>
  </Dialog.Content>
</Dialog.Root>

<style>
  .hit { width: 100%; text-align: left; padding: 9px 14px; border-radius: 20px; }
  [aria-selected="true"] .hit { background: var(--accent); }
</style>
