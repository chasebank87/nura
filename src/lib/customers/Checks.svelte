<script lang="ts">
  // A named group of checkboxes whose value is a JSON list inside one form field.
  import type { Form } from "$lib/app/form.svelte";
  import { list } from "./api";
  let { form, name, label, options, hint = "" }: { form: Form; name: string; label: string; options: readonly (readonly [string, string])[]; hint?: string } = $props();
  const uid = $props.id();
  const chosen = $derived(list(form.values[name]));
  const error = $derived(form.errors[name]);

  function toggle(value: string) {
    const next = chosen.includes(value) ? chosen.filter((c) => c !== value) : [...chosen, value];
    form.values[name] = JSON.stringify(next.sort());
  }
</script>

<fieldset class="grid gap-1.5" aria-describedby={error || hint ? `${uid}-note` : undefined}>
  <legend class="mb-1.5 text-sm font-medium">{label}</legend>
  <div class="flex flex-wrap gap-x-5 gap-y-2">
    {#each options as [value, text] (value)}
      <label class="flex items-center gap-2"><input type="checkbox" checked={chosen.includes(value)} onchange={() => toggle(value)} aria-invalid={error ? true : undefined} />{text}</label>
    {/each}
  </div>
  {#if error}<p id="{uid}-note" class="text-destructive text-sm">{error}</p>
  {:else if hint}<p id="{uid}-note" class="text-muted-foreground text-sm">{hint}</p>{/if}
</fieldset>
