<script lang="ts">
  import Field from "$lib/app/Field.svelte";
  import type { Form } from "$lib/app/form.svelte";
  import { channels } from "$lib/tasks/api";
  import Checks from "./Checks.svelte";
  // `review` is true while an unverified answer still has to be checked.
  let { form, review = false }: { form: Form; review?: boolean } = $props();
  const options = $derived([...(review ? [["", "Choose after you check"] as const] : []), ["unknown", "Unknown"], ["granted", "Granted"], ["denied", "Denied"]] as const);
  const answer = $derived(form.values.permission);
</script>

<Field {form} name="permission" label="Permission to Contact (PTC)" type="select" {options} />
{#if answer === "granted" || answer === "denied"}
  <div class="two">
    <Field {form} name="permission_date" label={answer === "granted" ? "Date granted" : "Date denied"} type="date" required={answer === "granted"} />
    <Field {form} name="permission_source" label="Source" required={answer === "granted"} hint="Such as phone call, web form or signed card." />
  </div>
{/if}
{#if answer === "granted"}<Checks {form} name="permission_channels" label="Channels (at least one)" options={channels} />{/if}
<label class="flex items-start gap-3">
  <input type="checkbox" class="mt-1" checked={form.values.do_not_contact as boolean} onchange={(e) => (form.values.do_not_contact = e.currentTarget.checked)} />
  <span><b class="block">Do not contact</b><span class="text-muted-foreground text-sm">Blocks every channel, even when PTC is granted.</span></span>
</label>
