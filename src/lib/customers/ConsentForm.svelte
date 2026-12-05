<script lang="ts">
  import { goto } from "$app/navigation";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { contact, type Record_ } from "./api";
  import ConsentFields from "./ConsentFields.svelte";

  let { record }: { record: Record_ } = $props();
  // svelte-ignore state_referenced_locally
  const { id, version, name } = record;
  // svelte-ignore state_referenced_locally
  const review = !!record.permission_refused || record.permission === "unverified";
  // svelte-ignore state_referenced_locally
  const form = new Form(`consent:${id}`, {
    permission: review ? "" : String(record.permission),
    permission_date: String(record.permission_date ?? ""),
    permission_source: String(record.permission_source ?? ""),
    permission_channels: String(record.permission_channels ?? "[]"),
    do_not_contact: !!record.do_not_contact,
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!(await form.submit(() => contact.save(id, form.patch(), version), "PTC saved"))) return;
    await goto(`/customers/${id}`);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title="Permission to Contact (PTC) for {name}" detail="Earlier answers stay in history.">
    {#snippet actions()}
      <Button variant="secondary" href="/customers/{id}">Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save PTC"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  {#if review}<p class="note" role="status">{record.permission_refused ? "A refusal is recorded that nobody verified. Contact is blocked until you choose an answer." : "Permission is recorded, but nobody verified it. Choose an answer after you check."}</p>{/if}
  <section class="card grid gap-4"><ConsentFields {form} {review} /></section>
</form>
