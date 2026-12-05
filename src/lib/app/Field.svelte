<script lang="ts">
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { Textarea } from "$lib/components/ui/textarea";
  import type { Form } from "./form.svelte";

  let { form, name, label, type = "text", hint = "", options, suggestions, rows = 4, required = false }: {
    form: Form; name: string; label: string; type?: "text" | "email" | "tel" | "date" | "time" | "number" | "area" | "select";
    hint?: string; options?: readonly (readonly [string, string])[]; suggestions?: readonly string[]; rows?: number; required?: boolean;
  } = $props();

  const uid = $props.id();
  // svelte-ignore state_referenced_locally
  form.labels[name] = { label, options };
  const error = $derived(form.errors[name]);
  const described = $derived(error || hint ? `${uid}-note` : undefined);
</script>

<div class="grid gap-1.5">
  <Label for={uid}>{label}{#if required}<span class="text-muted-foreground font-normal">(required)</span>{/if}</Label>
  {#if type === "area"}
    <Textarea id={uid} {rows} bind:value={form.values[name] as string} aria-invalid={!!error} aria-describedby={described} />
  {:else if type === "select"}
    <select id={uid} class="select" bind:value={form.values[name]} aria-invalid={!!error} aria-describedby={described}>
      {#each options ?? [] as [value, text] (value)}<option {value}>{text}</option>{/each}
    </select>
  {:else}
    <Input id={uid} {type} bind:value={form.values[name] as string} aria-invalid={!!error} aria-describedby={described} autocomplete="off" list={suggestions ? `${uid}-list` : undefined} />
    {#if suggestions}<datalist id="{uid}-list">{#each suggestions as s (s)}<option value={s}></option>{/each}</datalist>{/if}
  {/if}
  {#if error}<p id="{uid}-note" class="text-destructive text-sm">{error}</p>
  {:else if hint}<p id="{uid}-note" class="text-muted-foreground text-sm">{hint}</p>{/if}
</div>
