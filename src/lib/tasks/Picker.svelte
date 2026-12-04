<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import Chip from "$lib/app/Chip.svelte";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";

  // Finds one record by name. Nothing is chosen until the user picks it.
  type Item = { id: string; name: string; detail?: string; note?: { text: string; tone: "good" | "warn" | "bad" } };
  let { label, items, value = $bindable(), error = "", hint = "", required = false, onchange }: {
    label: string; items: Item[]; value: string; error?: string; hint?: string; required?: boolean; onchange?: () => void;
  } = $props();

  const uid = $props.id();
  let text = $state("");
  let open = $state(false);
  let active = $state(0);
  let root = $state<HTMLElement>();

  const chosen = $derived(items.find((i) => i.id === value));
  const found = $derived.by(() => {
    const needle = text.trim().toLowerCase();
    return items.filter((i) => `${i.name} ${i.detail ?? ""}`.toLowerCase().includes(needle));
  });
  const shown = $derived(found.slice(0, 8));

  function pick(id: string) {
    value = id;
    text = "";
    open = false;
    onchange?.();
    requestAnimationFrame(() => root?.querySelector<HTMLElement>("button, input")?.focus());
  }

  function keys(event: KeyboardEvent) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      open = true;
      active = (active + (event.key === "ArrowDown" ? 1 : -1) + shown.length) % Math.max(1, shown.length);
    } else if (event.key === "Enter" && open) {
      event.preventDefault();
      if (shown[active]) pick(shown[active].id);
    } else if (event.key === "Escape" && open) {
      event.stopPropagation();
      open = false;
    }
  }
</script>

<div class="picker grid gap-1.5" bind:this={root} role="group" aria-labelledby="{uid}-label"
  onfocusout={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) open = false; }}>
  <Label id="{uid}-label" for={uid}>{label}{#if required}<span class="text-muted-foreground font-normal">(required)</span>{/if}</Label>
  {#if value}
    <div class="flex flex-wrap items-center gap-2">
      <b>{chosen?.name ?? "A record that's no longer here"}</b>
      {#if chosen?.note}<Chip tone={chosen.note.tone}>{chosen.note.text}</Chip>{/if}
      <Button size="sm" variant="secondary" aria-label="Remove {label.toLowerCase()}" onclick={() => pick("")}>Remove</Button>
    </div>
  {:else}
    <Input id={uid} type="text" role="combobox" autocomplete="off" placeholder="Type to find" aria-expanded={open} aria-controls="{uid}-list"
      aria-activedescendant={open && shown.length ? `${uid}-${active}` : undefined} aria-invalid={!!error} aria-describedby={error || hint ? `${uid}-note` : undefined}
      bind:value={text} onkeydown={keys} onfocus={() => (open = true)} oninput={() => { open = true; active = 0; }} />
    {#if open}
      <ul id="{uid}-list" class="list" role="listbox" aria-label={label}>
        {#each shown as item, i (item.id)}
          <li id="{uid}-{i}" role="option" aria-selected={i === active}>
            <button type="button" tabindex="-1" onpointermove={() => (active = i)} onmousedown={(e) => e.preventDefault()} onclick={() => pick(item.id)}>
              <b>{item.name}</b>{#if item.detail}<span class="text-muted-foreground text-sm">{item.detail}</span>{/if}
              {#if item.note}<Chip tone={item.note.tone}>{item.note.text}</Chip>{/if}
            </button>
          </li>
        {/each}
        {#if found.length === 0}<li class="text-muted-foreground p-2 text-sm" role="presentation">{items.length ? "Nothing matches." : "There are none yet."}</li>
        {:else if found.length > shown.length}<li class="text-muted-foreground p-2 text-sm" role="presentation">{(found.length - shown.length).toLocaleString()} more. Keep typing to narrow it down.</li>{/if}
      </ul>
    {/if}
  {/if}
  {#if error}<p id="{uid}-note" class="text-destructive text-sm">{error}</p>
  {:else if hint}<p id="{uid}-note" class="text-muted-foreground text-sm">{hint}</p>{/if}
</div>

<style>
  .picker { align-content: start; }
  .list { border-radius: 22px; background: var(--background); padding: 6px; }
  .list button { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; width: 100%; padding: 7px 12px; border-radius: 18px; text-align: left; }
  [aria-selected="true"] button { background: var(--accent); }
</style>
