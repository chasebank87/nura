<script lang="ts">
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { Button } from "$lib/components/ui/button";
  import { filled } from "$lib/tasks/api";
  import { colors, icons, types, type Type } from "./api";
  import TypeIcon from "./TypeIcon.svelte";

  let { type, done }: { type?: Type; done: () => void } = $props();
  // svelte-ignore state_referenced_locally
  const record = type;
  const form = new Form(record ? `activity-type:${record.id}` : "activity-type:new", {
    name: record?.name ?? "", description: record?.description ?? "", icon: record?.icon ?? "star", color: record?.color ?? "mauve",
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const patch = record ? form.patch() : filled(form.values);
    const receipt = await form.submit(() => types.save(record?.id ?? null, patch, record?.version ?? null), "Type saved");
    if (!receipt) return;
    done();
  }
</script>

<form class="card grid gap-4" aria-label={record ? `Edit ${record.name}` : "New type"} onsubmit={save}>
  <div class="flex items-center gap-3"><TypeIcon icon={String(form.values.icon)} color={String(form.values.color)} /><h2>{record ? `Edit ${record.name}` : "New type"}</h2></div>
  <FormStatus {form} />
  <div class="two"><Field {form} name="name" label="Name" required hint="Two types can't share a name." /><Field {form} name="description" label="Description" /></div>
  <div class="two"><Field {form} name="icon" label="Icon" type="select" options={icons} /><Field {form} name="color" label="Color" type="select" options={colors} /></div>
  <div class="flex flex-wrap gap-2"><Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save type"}</Button><Button variant="secondary" onclick={done}>Close</Button></div>
</form>
