<script lang="ts">
  import { goto } from "$app/navigation";
  import type { Row } from "$lib/app/call";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { contact, list, type PlanType, type Record_ } from "./api";
  import Checks from "./Checks.svelte";

  let { customer, proof, types, documents }: { customer: Record_; proof?: Row; types: PlanType[]; documents: Row[] } = $props();
  // svelte-ignore state_referenced_locally
  const proofId = proof ? String(proof.id) : null;
  // svelte-ignore state_referenced_locally
  const form = new Form(`proof:${proofId ?? customer.id}`, {
    date: String(proof?.date ?? ""),
    plan_type_ids: JSON.stringify(list(proof?.plan_type_ids ?? "[]").sort()),
    document_id: String(proof?.document_id ?? ""),
  });
  const scope = $derived(types.filter((t) => t.active || list(form.values.plan_type_ids).includes(t.id)).map((t) => [t.id, t.name] as const));
  const files = $derived.by(() => {
    const out: [string, string][] = [["", "None"], ...documents.map((d): [string, string] => [String(d.id), String(d.name)])];
    const linked = String(proof?.document_id ?? "");
    if (linked && !documents.some((d) => d.id === linked)) out.push([linked, String(proof?.document_name)]);
    return out;
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!(await form.submit(() => contact.saveProof(customer.id, proofId, form.patch()), "SOA saved"))) return;
    await goto(`/customers/${customer.id}`);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title="{proofId ? 'Edit' : 'Add'} Scope of Appointment (SOA)" detail={customer.name} trail={[{ label: "Customers", href: "/customers" }, { label: customer.name, href: `/customers/${customer.id}` }, { label: "Scope of Appointment (SOA)" }]}>
    {#snippet actions()}
      <Button variant="secondary" href="/customers/{customer.id}">Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save SOA"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  {#if proof && !proof.date}<p class="note" role="status">This SOA has no date. Add the date and plan types if you can find them.</p>{/if}
  <section class="card grid gap-4">
    <Field {form} name="date" label="Date" type="date" required />
    <Checks {form} name="plan_type_ids" label="Plan types discussed (at least one)" options={scope} />
    <Field {form} name="document_id" label="Document" type="select" options={files} hint={documents.length ? "Optional. These are the documents linked to this customer." : "Optional. Link a document to this customer first, and it appears here."} />
  </section>
</form>
