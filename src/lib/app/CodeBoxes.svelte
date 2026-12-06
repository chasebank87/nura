<script lang="ts">
  import { digits, enter, erase, reach, received } from "./codeboxes";

  // A short number code, one box per digit, like the 6-digit code that confirms a new device.
  // Typing moves on, backspace goes back, and a pasted or autofilled code fills every box.
  let {
    value = $bindable(""),
    label,
    length = 6,
    disabled = false,
    oncomplete,
  }: {
    value?: string;
    /** Names the group of boxes, shown above them. */
    label: string;
    length?: number;
    disabled?: boolean;
    /** Runs when the last box fills. */
    oncomplete?: (code: string) => void;
  } = $props();

  const uid = $props.id();
  const boxes: HTMLInputElement[] = $state([]);
  const half = $derived(Math.floor(length / 2) - 1);

  function apply(next: { code: string; focus: number }, typed: boolean) {
    const full = next.code.length === length && next.code !== value;
    value = next.code;
    // A box can hold a stray letter or two digits until it's set back to its one digit.
    boxes.forEach((box, i) => (box.value = value[i] ?? ""));
    boxes[next.focus]?.focus();
    if (typed && full) oncomplete?.(value);
  }

  function input(at: number, box: HTMLInputElement) {
    apply(enter(value, at, received(value[at] ?? "", box.value), length), true);
  }

  function keydown(at: number, event: KeyboardEvent) {
    const go = (to: number) => {
      event.preventDefault();
      boxes[reach(value, to, length)]?.focus();
    };
    if (event.key === "Backspace") {
      event.preventDefault();
      apply(erase(value, at), false);
    } else if (event.key === "ArrowLeft") go(at - 1);
    else if (event.key === "ArrowRight") go(at + 1);
    else if (event.key === "Home") go(0);
    else if (event.key === "End") go(length - 1);
  }

  function paste(at: number, event: ClipboardEvent) {
    event.preventDefault();
    apply(enter(value, at, digits(event.clipboardData?.getData("text") ?? "").slice(0, length), length), true);
  }

  function focus(at: number, box: HTMLInputElement) {
    const allowed = reach(value, at, length);
    if (allowed !== at) boxes[allowed]?.focus();
    else box.select();
  }
</script>

<div class="code" role="group" aria-labelledby="{uid}-label">
  <span id="{uid}-label" class="label">{label}</span>
  <div class="boxes">
    {#each { length }, i (i)}
      <input
        bind:this={boxes[i]}
        class={["box", { split: i === half }]}
        style:border-radius="var(--pebble-{(i % 4) + 1})"
        type="text"
        inputmode="numeric"
        pattern="[0-9]*"
        autocomplete={i === 0 ? "one-time-code" : "off"}
        spellcheck="false"
        aria-label="Digit {i + 1} of {length}"
        value={value[i] ?? ""}
        {disabled}
        oninput={(e) => input(i, e.currentTarget)}
        onkeydown={(e) => keydown(i, e)}
        onpaste={(e) => paste(i, e)}
        onfocus={(e) => focus(i, e.currentTarget)}
      />
    {/each}
  </div>
</div>

<style>
  .code { display: grid; gap: 8px; justify-items: start; }
  .label { font-size: 14px; font-weight: 500; line-height: 1; }
  .boxes { display: flex; gap: 6px; }
  .box {
    --field-text: 24px;
    width: 44px;
    height: 54px;
    padding: 0;
    text-align: center;
    font-size: 24px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    border: 1px solid var(--input);
    background: var(--background);
    color: var(--foreground);
  }
  .box:focus { border-color: var(--section); }
  .box:disabled { opacity: 0.5; }
  .split { margin-right: 10px; }
  @media (pointer: coarse) {
    .box { width: 46px; height: 56px; }
  }
</style>
