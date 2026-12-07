<script lang="ts">
  import { goto } from "$app/navigation";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { categories, documents, folderChoices, type Folder, type Listed } from "./api";

  let { record, folders, list }: { record: Listed; folders: Folder[]; list: Listed[] } = $props();

  // svelte-ignore state_referenced_locally
  const { id, version } = record;
  const valuesOf = (r: Listed) => ({ name: r.name, category: r.category, description: r.description ?? "", folder_id: r.folder_id ?? "" });
  const latest = () => documents.get(id).then((d) => ({ values: valuesOf(d.record), version: d.record.version }));
  // svelte-ignore state_referenced_locally
  const form = new Form(`document:${id}`, valuesOf(record), { version, latest });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const receipt = await form.submit(() => documents.save(id, form.patch(), form.version ?? version), "Document saved");
    if (!receipt) return;
    await goto(`/documents/${id}`);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title="Edit {record.name}" trail={[{ label: "Documents", href: "/documents" }, { label: record.name, href: `/documents/${id}` }, { label: "Edit" }]}>
    {#snippet actions()}
      <Button variant="secondary" href="/documents/{id}">Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save document"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <section class="card grid gap-4">
    <Field {form} name="name" label="Name" required />
    <div class="two">
      <Field {form} name="category" label="Category" required suggestions={categories(list)} hint="Pick one or type your own." />
      <Field {form} name="folder_id" label="Folder" type="select" options={folderChoices(folders)} />
    </div>
    <Field {form} name="description" label="Description" type="area" />
  </section>
</form>
