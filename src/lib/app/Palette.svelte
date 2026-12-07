<script lang="ts">
  import { goto } from "$app/navigation";
  import { toast } from "svelte-sonner";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Input } from "$lib/components/ui/input";
  import { Pin, PinOff } from "@lucide/svelte";
  import { panel } from "$lib/ai/chat.svelte";
  import { call, undo, undos } from "./call";
  import { actionsFor, ago, hitRecord, hrefOf, isPinned, kindNames, type Visit } from "./recents";
  import { memory } from "./recents.svelte";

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

  let now = $state(Date.now());
  $effect(() => { if (open) { now = Date.now(); active = 0; } });

  const query = $derived(text.trim().toLowerCase());
  /** Opens Ask Nura with the text as it was when the list was made: picking clears the field first. */
  const askWith = (typed: string) => () => panel.fromPalette(typed);
  const matches = (title: string) => title.toLowerCase().includes(query);
  // The record on screen offers its own commands first.
  const here = $derived(memory.here);
  const forHere = $derived(here ? `For ${here.name ?? `this ${kindNames[here.kind].toLowerCase()}`}` : "");
  const context = $derived(here ? actionsFor(here).filter(([c]) => matches(c)) : []);
  const matching = $derived(commands.filter(([c]) => matches(c)));
  // When nothing at all matches, every command is still offered.
  const offered = $derived(matching.length || hits.length || context.length ? matching : commands);
  const pins = $derived(query ? [] : memory.pins);
  const visited = $derived(query ? [] : memory.recent.filter((v) => !isPinned(memory.pins, v)).slice(0, 8));
  const clearable = $derived(memory.recent.length > 0 && matches("Clear recent"));
  // Everything since the unlock, so a change can be undone long after its message is gone.
  const recent = $derived(open ? undos.list().filter((c) => `undo ${c.label}`.toLowerCase().includes(text.trim().toLowerCase())).slice(0, 8) : []);
  type Item = { group: string; key: string; title: string; detail: string; run: () => unknown; record?: Visit };
  const opener = (v: Visit, group: string, detail: string): Item => ({ group, title: v.name, detail, key: v.kind + v.id, record: v, run: () => goto(hrefOf(v)) });
  const items = $derived<Item[]>([
    ...context.map(([title, to]) => ({ group: forHere, title, detail: "", key: to, run: () => goto(to) })),
    ...pins.map((v) => opener(v, "Pinned", kindNames[v.kind])),
    ...visited.map((v) => opener(v, "Recent", `${kindNames[v.kind]}, ${ago(v.at, now)}`)),
    ...hits.map((h) => ({ group: places[h.kind][0], title: h.title, detail: h.detail ?? "", key: h.kind + h.id, record: hitRecord(h, now) ?? undefined, run: () => goto(places[h.kind][1] + h.id) })),
    ...offered.map(([title, to]) => ({ group: "Actions", title, detail: "", key: to, run: () => goto(to) })),
    // The typed text goes into the composer, where it is redacted and waits for Send. Nothing is sent from here.
    { group: "Actions", title: "Ask Nura…", detail: text.trim() ? "Opens the panel with this text" : "", key: "ask-nura", run: askWith(text) },
    ...(clearable ? [{ group: "Actions", title: "Clear recent", detail: "Pins stay", key: "clear-recent", run: () => memory.clearRecent() }] : []),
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

  // A list that got shorter, such as after unpinning, keeps a row highlighted.
  $effect(() => { if (active >= items.length) active = Math.max(0, items.length - 1); });

  function toggle(record: Visit) {
    if (!memory.isPinned(record) && memory.full) return void toast.info("You can pin 20 records. Unpin one first.");
    void memory.toggle(record);
  }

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
    } else if (event.key.toLowerCase() === "p" && event.metaKey && !event.shiftKey && !event.altKey && !event.ctrlKey) {
      // Command-P pins or unpins the highlighted record.
      event.preventDefault();
      const record = items[active]?.record;
      if (record) toggle(record);
    } else if (event.key === "Enter" && items[active]) {
      event.preventDefault();
      pick(items[active]);
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="palette" showCloseButton={false}>
    <Dialog.Title class="sr-only">Search</Dialog.Title>
    <div class="bar">
      <Input type="search" placeholder="Search people, plans and files" aria-label="Search" role="combobox" aria-expanded="true" aria-controls="hits"
        aria-activedescendant={items.length ? `hit-${active}` : undefined} bind:value={text} onkeydown={keys} autofocus />
      <!-- A phone has no Escape key, and the sheet covers the page. -->
      <button type="button" class="cancel" onclick={() => (open = false)}>Cancel</button>
    </div>
    <ul id="hits" role="listbox" aria-label="Results" class="max-h-96 overflow-auto">
      {#if searched && searched === text && hits.length === 0}<li class="text-muted-foreground p-2" role="presentation">{failed ? "Search didn't work. Change the words to try again." : "No matching records. You can still run an action below."}</li>{/if}
      {#each items as item, i (item.group + item.key)}
        {#if i === 0 || items[i - 1].group !== item.group}<li role="presentation" class="text-muted-foreground px-3 pt-3 text-sm font-bold">{item.group}</li>{/if}
        {@const pinned = item.record && memory.isPinned(item.record)}
        <!-- The search box handles the keys, and ⌘P pins the highlighted row. The pin button is for a pointer or a finger, so it stays out of the tab order. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li id="hit-{i}" role="option" aria-selected={i === active} aria-keyshortcuts={item.record ? "Meta+P" : undefined}
          aria-describedby={item.record ? (pinned ? "pin-on" : "pin-off") : undefined} onpointermove={() => (active = i)} onclick={() => pick(item)}>
          <span class="hit"><b>{item.title}</b> <span class="text-muted-foreground">{item.detail}</span></span>
          {#if item.record}
            {@const record = item.record}
            <button type="button" tabindex="-1" class="pin" aria-pressed={pinned} aria-label="Pin {item.title}" title="{pinned ? 'Unpin' : 'Pin'} (⌘P)"
              onclick={(event) => { event.stopPropagation(); toggle(record); }}>{#if pinned}<PinOff size={15} aria-hidden="true" />{:else}<Pin size={15} aria-hidden="true" />{/if}</button>
          {/if}
        </li>
      {/each}
    </ul>
    <span id="pin-on" hidden>Pinned. Command-P unpins it.</span>
    <span id="pin-off" hidden>Command-P pins it to the top of search.</span>
  </Dialog.Content>
</Dialog.Root>

<style>
  li[role="option"] { position: relative; cursor: default; }
  .hit { display: block; width: 100%; text-align: left; padding: 9px 14px; border-radius: 20px; }
  .hit:has(+ .pin) { padding-right: 48px; }
  [aria-selected="true"] .hit { background: var(--accent); }
  .pin { position: absolute; top: 50%; right: 8px; display: grid; place-items: center; width: 30px; height: 30px; translate: 0 -50%; border-radius: var(--pebble-3); color: var(--muted-foreground); opacity: 0.55; transition: opacity 0.2s, background 0.2s, border-radius 0.4s ease-out; }
  [aria-selected="true"] .pin, .pin[aria-pressed="true"] { opacity: 1; }
  @media (hover: hover) { .pin:hover { background: var(--card); color: var(--foreground); border-radius: var(--pebble-1); } }
  .pin[aria-pressed="true"] { color: var(--section); }
  /* A finger can't hover to find the pin, so it shows in full at a size a finger can hit. */
  @media (pointer: coarse) {
    .hit { padding-block: 12px; }
    .hit:has(+ .pin) { padding-right: 58px; }
    .pin { right: 2px; width: 44px; height: 44px; opacity: 1; }
  }
  .bar { display: flex; align-items: center; gap: 8px; }
  .cancel { display: none; flex: none; min-height: 44px; padding: 0 6px; color: var(--section); font-weight: 700; }
  /* Phones: search fills the screen from under the status bar to the keyboard, and the results take the room that's left. */
  @media (max-width: 700px) {
    :global([data-slot="dialog-content"].palette) {
      top: calc(var(--vv-top, 0px) + env(safe-area-inset-top) + 8px);
      height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - 8px);
      max-height: none;
      grid-template-rows: auto minmax(0, 1fr);
      translate: none;
      overflow: hidden;
      padding: 1rem 0.75rem 0;
    }
    #hits { max-height: none; overflow: auto; overscroll-behavior: contain; padding-bottom: calc(env(safe-area-inset-bottom) + 12px); }
    .cancel { display: block; }
  }
  @media (prefers-reduced-motion: reduce) { .pin { transition: none; } }
</style>
