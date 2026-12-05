<script lang="ts" generics="T">
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import Pick from "./Pick.svelte";
  import { active, number, options, type Chosen, type Field } from "./refine";

  // The page filters its rows with `refine` before the list gets them, and hands `chosen` to the list as `extra` so a saved view holds it.
  let { fields, rows, chosen = $bindable({}) }: { fields: Field<T>[]; rows: T[]; chosen?: Chosen } = $props();

  const uid = $props.id();
  const count = $derived(active(fields, chosen));
  // svelte-ignore state_referenced_locally
  let open = $state(count > 0);

  function set(key: string, value: string) {
    const next = { ...chosen };
    if (value) next[key] = value;
    else delete next[key];
    chosen = next;
  }
  const bad = (key: string) => !!chosen[key]?.trim() && number(chosen[key]) === null;
</script>

<details class="more" bind:open>
  <summary class="text-sm font-semibold">More filters{#if count > 0}<span class="count">{count}<span class="sr-only"> on</span></span>{/if}</summary>
  <div class="card mt-2.5 grid gap-3">
    <div class="fields">
      {#each fields as f, i (f.key)}
        {@const id = `${uid}-${i}`}
        {#if f.kind === "select" || f.kind === "yes-no"}
          <label class="grid content-start gap-1.5 text-sm font-semibold" for={id}>{f.label}
            <Pick {id} controlled value={chosen[f.key] ?? ""} onchange={(v) => set(f.key, v)}
              options={[["", "Any"], ...(f.kind === "yes-no" ? [["yes", "Yes"], ["no", "No"]] as const : options(f, fields, chosen, rows).map((o) => [o.value, `${o.text} (${o.count.toLocaleString()})`] as const))]} />
          </label>
        {:else if f.kind === "text-prefix"}
          <label class="grid content-start gap-1.5 text-sm font-semibold" for={id}>{f.label}
            <Input {id} placeholder="Starts with" autocomplete="off" value={chosen[f.key] ?? ""} oninput={(e) => set(f.key, e.currentTarget.value)} />
          </label>
        {:else if f.kind === "number-range"}
          <div class="grid content-start gap-1.5 text-sm font-semibold" role="group" aria-labelledby={id}>
            <span {id}>{f.label}</span>
            <div class="grid grid-cols-2 gap-2">
              {#each [["from", "Min"], ["to", "Max"]] as [end, word] (end)}
                <Input inputmode="numeric" placeholder={word} aria-label="{f.label}, {word.toLowerCase()}" aria-invalid={bad(`${f.key}.${end}`)}
                  value={chosen[`${f.key}.${end}`] ?? ""} oninput={(e) => set(`${f.key}.${end}`, e.currentTarget.value)} />
              {/each}
            </div>
          </div>
        {:else}
          {#each [["from", "from"], ["to", "to"]] as [end, word] (end)}
            <label class="grid content-start gap-1.5 text-sm font-semibold" for="{id}-{end}">{f.label} {word}
              <Input id="{id}-{end}" type="date" value={chosen[`${f.key}.${end}`] ?? ""} onchange={(e) => set(`${f.key}.${end}`, e.currentTarget.value)} />
            </label>
          {/each}
        {/if}
      {/each}
    </div>
    {#if count > 0}<Button variant="secondary" size="sm" class="justify-self-start" onclick={() => (chosen = {})}>Clear filters</Button>{/if}
  </div>
</details>

<style>
  .fields { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 11rem), 1fr)); gap: 12px; }
  .more summary { cursor: pointer; width: fit-content; }
  .more .count { display: inline-grid; place-items: center; min-width: 1.4rem; height: 1.4rem; margin-left: 6px; padding: 0 6px; border-radius: 99px; background: var(--section-soft); font-size: 12px; font-weight: 800; }
</style>
