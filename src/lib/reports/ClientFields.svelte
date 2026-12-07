<script lang="ts">
  // The customer fields a plan retirement report adds. Notes and activities may hold health details.
  import { CLIENT_FIELDS } from "./email";
  let { fields = $bindable([]), legend = "Fields" }: { fields: string[]; legend?: string } = $props();
</script>

<fieldset class="grid gap-2">
  <legend class="mb-1 font-extrabold">{legend}</legend>
  {#each CLIENT_FIELDS as [key, label, hint] (key)}
    <label class="flex items-start gap-2">
      <input class="mt-1" type="checkbox" value={key} bind:group={fields} />
      <span><b>{label}</b>{#if hint}<span class="text-muted-foreground"> ({hint})</span>{/if}</span>
    </label>
  {/each}
</fieldset>
