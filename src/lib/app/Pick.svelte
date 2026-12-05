<script lang="ts" module>
  /** One choice: `[value, label]`, or an object when it can be disabled. */
  export type Choice = readonly [string, string] | { readonly value: string; readonly label: string; readonly disabled?: boolean };
  /** Choices under a heading, like `<optgroup>`. */
  export type ChoiceGroup = { readonly label: string; readonly options: readonly Choice[] };
</script>

<script lang="ts">
  import { Select } from "bits-ui";
  import { cn } from "$lib/utils.js";

  type Props = Omit<Select.TriggerProps, "value" | "onchange" | "children" | "child" | "type" | "ref"> & {
    value?: string;
    options?: readonly Choice[];
    groups?: readonly ChoiceGroup[];
    /** Shown in the muted colour when no choice has `value`. */
    placeholder?: string;
    /** With a name, a hidden input carries the value in form submissions. */
    name?: string;
    disabled?: boolean;
    /** A pick calls `onchange` but the control keeps showing `value` from the parent. For menus whose pick runs an action, like "Add a value". */
    controlled?: boolean;
    onchange?: (value: string) => void;
  };

  let {
    value = $bindable(""),
    options = [],
    groups = [],
    placeholder = "",
    id,
    name,
    disabled = false,
    controlled = false,
    onchange,
    class: className,
    ...rest
  }: Props = $props();

  const flat = (c: Choice) => ("value" in c ? c : { value: c[0], label: c[1] });
  const loose = $derived(options.map(flat));
  const grouped = $derived(groups.map((g) => ({ label: g.label, options: g.options.map(flat) })));
  const all = $derived([...loose, ...grouped.flatMap((g) => g.options)]);
  const shown = $derived(all.find((o) => o.value === value));

  let open = $state(false);
  // Like a native select on the Mac, Enter on the closed control opens nothing, so it still reaches the page:
  // the scan review confirms a field with it. The button's own click from that Enter is skipped too.
  let entered = false;
  type Handler<E extends Event> = ((e: E) => void) | undefined;
  function keydown(e: KeyboardEvent, bits: unknown) {
    // Escape closes the open list here, before the page's own Escape (which resets a scan field) can see it.
    if (e.key === "Escape" && open) {
      e.preventDefault();
      open = false;
      return;
    }
    if (e.key === "Enter" && !open) {
      entered = true;
      setTimeout(() => (entered = false));
      return;
    }
    (bits as Handler<KeyboardEvent>)?.(e);
  }
  function click(e: MouseEvent, bits: unknown) {
    if (entered) return void (entered = false);
    (bits as Handler<MouseEvent>)?.(e);
  }
</script>

{#snippet item(o: { value: string; label: string; disabled?: boolean })}
  <Select.Item value={o.value} label={o.label} disabled={o.disabled} class="pick-item">
    {#snippet children({ selected })}
      <span class="min-w-0 flex-1 truncate">{o.label}</span>
      <span class="pick-tick" aria-hidden="true">{#if selected}<svg viewBox="0 0 16 16" width="12" height="12"><path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" /></svg>{/if}</span>
    {/snippet}
  </Select.Item>
{/snippet}

<Select.Root
  type="single"
  bind:value={() => value, (next) => { if (!controlled) value = next; onchange?.(next); }}
  bind:open
  items={all}
  {name}
  {disabled}
>
  <Select.Trigger {...rest} {id} {disabled} class={cn("select text-left active:scale-none", className)}>
    {#snippet child({ props })}
      <button {...props} onkeydown={(e) => keydown(e, props.onkeydown)} onclick={(e) => click(e, props.onclick)}>
        <!-- Every label sits in one cell, so an auto-width control is as wide as its longest choice, like a native select. -->
        <span class="grid grid-cols-[minmax(0,1fr)]">
          <span class={cn("truncate [grid-area:1/1]", !shown && "text-muted-foreground")}>{shown?.label ?? placeholder}</span>
          {#each all as o, i (i)}<span class="invisible h-0 truncate [grid-area:1/1]" aria-hidden="true">{o.label}</span>{/each}
        </span>
      </button>
    {/snippet}
  </Select.Trigger>
  <Select.Portal>
    <Select.Content class="pick-list" sideOffset={6} collisionPadding={12}>
      <Select.Viewport class="overscroll-contain p-1.5">
        {#each loose as o (o.value)}{@render item(o)}{/each}
        {#each grouped as g (g.label)}
          <Select.Group>
            <Select.GroupHeading class="text-muted-foreground px-3 pt-2.5 pb-1 text-xs font-bold">{g.label}</Select.GroupHeading>
            {#each g.options as o (o.value)}{@render item(o)}{/each}
          </Select.Group>
        {/each}
      </Select.Viewport>
    </Select.Content>
  </Select.Portal>
</Select.Root>

<style>
  /* The list is moved to the end of the body, so its rules are global under a class only this component sets. */
  :global(.pick-list) {
    z-index: 50;
    min-width: var(--bits-select-anchor-width);
    max-width: min(28rem, calc(100vw - 24px));
    max-height: min(18rem, var(--bits-select-content-available-height));
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 1.125rem;
    background: var(--popover);
    color: var(--popover-foreground);
    box-shadow: var(--shadow-float);
    transform-origin: var(--bits-select-content-transform-origin);
    outline: none;
  }
  :global(.pick-list[data-state="open"]) {
    animation: pick-in 0.28s var(--ease-blubber);
  }
  :global(.pick-item) {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 34px;
    padding: 6px 8px 6px 12px;
    border-radius: 12px;
    font-size: 1rem;
    font-weight: 500;
    line-height: 1.35;
    cursor: default;
    user-select: none;
    outline: none;
  }
  :global(.pick-item[data-highlighted]) {
    background: var(--section-soft);
  }
  :global(.pick-item[data-selected]) {
    font-weight: 700;
  }
  :global(.pick-item[data-disabled]) {
    opacity: 0.5;
  }
  :global(.pick-tick) {
    display: grid;
    flex: none;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: var(--pebble-2);
    color: var(--primary-foreground);
  }
  :global(.pick-item[data-selected] .pick-tick) {
    background: var(--section);
  }
  :global(.pick-item[data-selected][data-highlighted] .pick-tick) {
    border-radius: var(--pebble-1);
  }
  @keyframes -global-pick-in {
    from {
      opacity: 0;
      scale: 0.96;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    :global(.pick-list[data-state="open"]) {
      animation: none;
    }
  }
</style>
