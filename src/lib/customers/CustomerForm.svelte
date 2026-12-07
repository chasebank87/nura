<script lang="ts">
  import { goto } from "$app/navigation";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { day, plural } from "$lib/app/format";
  import { consent, customers, fieldNames, fullName, list, matchText, secretName, statuses, type Customer, type Likely, type PlanType } from "./api";
  import Checks from "./Checks.svelte";
  import ConsentFields from "./ConsentFields.svelte";
  import CountyField from "./CountyField.svelte";

  let { customer, planTypes }: { customer?: Customer; planTypes: PlanType[] } = $props();

  const fields = ["first_name", "last_name", "email", "phone", "address", "zip", "county_fips", "birth_date", "member_id", "current_coverage", "join_date", "notes"];
  const consentFields = ["permission", "permission_date", "permission_source", "permission_channels", "do_not_contact"];
  // svelte-ignore state_referenced_locally
  const record = customer?.record;
  // The form's values for a customer as saved, or for a new one.
  const valuesOf = (c?: Customer) => ({
    ...Object.fromEntries(fields.map((f) => [f, String(c?.record[f] ?? "")])),
    status: String(c?.record.status ?? "lead"),
    interests: JSON.stringify([...(c?.interests ?? [])].sort()),
    ...(c ? {} : { permission: "unknown", permission_date: "", permission_source: "", permission_channels: "[]", do_not_contact: false }),
  });
  // svelte-ignore state_referenced_locally
  const latest = async () => (record ? customers.get(record.id).then((c) => ({ values: valuesOf(c), version: Number(c.record.version) })) : null);
  // svelte-ignore state_referenced_locally
  const form = new Form(record ? `customer:${record.id}` : "customer:new", valuesOf(customer), record ? { version: Number(record.version), latest } : undefined);
  const back = record ? `/customers/${record.id}` : "/customers";
  const flagged = list(record?.review).filter((f) => f === "name" || fields.includes(f)).map((f) => fieldNames[f]);
  const types = $derived(planTypes.filter((t) => t.active || list(form.values.interests).includes(t.id)).map((t) => [t.id, t.name] as const));

  let likely = $state<Likely[]>([]);
  let dismissed = $state(false);
  $effect(() => {
    const { first_name, last_name, email, phone, birth_date, member_id } = form.values;
    const name = fullName(String(first_name), String(last_name));
    const draft = Object.fromEntries(Object.entries({ name, email, phone, birth_date, member_id }).map(([k, v]) => [k, String(v) || null]));
    const timer = setTimeout(async () => (likely = await customers.duplicates(record?.id ?? null, draft).catch(() => [])), 400);
    return () => clearTimeout(timer);
  });

  // Reads the form when it runs, so a save that lost a race sends only the user's fields the second time.
  function send() {
    const patch = form.patch();
    const consent = Object.fromEntries(consentFields.filter((f) => f in patch).map((f) => [f, patch[f]]));
    const picked = "interests" in patch ? list(form.values.interests) : null;
    for (const f of [...consentFields, "interests"]) delete patch[f];
    return customers.save(record?.id ?? null, patch, form.version, picked, consent);
  }

  async function store(to: (id: string) => string) {
    const receipt = await form.submit(send, "Customer saved");
    if (!receipt) return;
    await goto(to(receipt.id!));
  }

  function save(event: SubmitEvent) {
    event.preventDefault();
    void store((id) => `/customers/${id}`);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title={record ? `Edit ${record.name}` : "New customer"} detail={record ? "" : "Only a first or last name is required."} trail={[{ label: "Customers", href: "/customers" }, record && { label: record.name, href: back }, { label: record ? "Edit" : "New customer" }]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save customer"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  {#if flagged.length}<p class="note" role="status">Check {flagged.join(", ")}. Anything you leave unchanged stays on your review list.</p>{/if}
  <div class="split">
    <section class="card grid gap-4">
      <div class="two"><Field {form} name="first_name" label="First name" /><Field {form} name="last_name" label="Last name" /></div>
      <div class="two"><Field {form} name="email" label="Email" type="email" /><Field {form} name="phone" label="Phone" type="tel" /></div>
      <div class="two"><Field {form} name="birth_date" label="Birth date" type="date" /><Field {form} name="member_id" label="Member ID" hint="The carrier's number for this person, not a policy number." /></div>
      <div class="two"><Field {form} name="address" label="Address" /><Field {form} name="zip" label="ZIP" hint="Five digits, or nine with a dash." /></div>
      <CountyField {form} />
      <div class="two"><Field {form} name="status" label="Status" type="select" options={statuses} /><Field {form} name="join_date" label="Join date" type="date" /></div>
      <Field {form} name="current_coverage" label="Current coverage" hint="Free text, for coverage you didn't sell." />
      <Checks {form} name="interests" label="Interested in" options={types} />
      <Field {form} name="notes" label="Notes" type="area" />
    </section>
    <div class="side grid gap-3.5">
      {#if likely.length && !dismissed}
        <section class="note grid gap-3" role="status">
          <div class="flex items-center gap-3"><Nura mood="happy" size={62} /><div><b>Possible duplicate</b><ul>{#each likely.slice(0, 3) as l (l.id)}<li>{l.name} has {matchText(l)}. <a class="underline" href="/customers/{l.id}">Open {l.name}</a></li>{/each}</ul>{#if likely.length > 3}<p class="text-sm">{likely.length - 3} more match too.</p>{/if}</div></div>
          <div class="flex flex-wrap gap-2">
            <Button variant="secondary" disabled={form.busy} onclick={() => store((id) => `/customers/merge?keep=${likely[0].id}&other=${id}`)}>Save and compare with {likely[0].name}</Button>
            <Button variant="ghost" onclick={() => (dismissed = true)}>Different person, continue</Button>
          </div>
        </section>
      {/if}
      {#if record && customer}
        {@const may = consent({ do_not_contact: record.do_not_contact, permission: record.permission, permission_refused: record.permission_refused, permission_channels: record.permission_channels })}
        {@const dated = customer.proofs.filter((p) => p.date).length}
        <!-- What else this customer has, so the edit isn't made blind. Each part links to where it changes. -->
        <section class="card grid gap-3" aria-labelledby="about-{record.id}">
          <h2 id="about-{record.id}">About {record.name}</h2>
          <dl class="facts mt-0">
            <dt>Duplicates</dt><dd>{likely.length ? `${plural(likely.length, "possible match", "possible matches")}${dismissed ? ", marked as different" : ""}` : "None. Checked as you type the name, birth date, phone, email and member ID."}</dd>
            <dt>PTC</dt><dd class="flex flex-wrap items-center gap-2"><Chip tone={may.tone}>{may.text}</Chip><a class="text-sm underline" href="/customers/{record.id}/consent">Change</a></dd>
            <dt>SOA</dt><dd class="flex flex-wrap items-center gap-2">{customer.proofs.length ? `${plural(customer.proofs.length, "on file")}${dated < customer.proofs.length ? `, ${customer.proofs.length - dated} without a date` : ""}` : "None on file"}<a class="text-sm underline" href="/customers/{record.id}/proof">Add</a></dd>
            <dt>Protected</dt><dd>{customer.protected.length ? customer.protected.map((p) => `${secretName(p.field)} ending ${p.last4}`).join(", ") : "No Social Security number or Medicare ID saved"}</dd>
            <dt>Follow-up</dt><dd>{customer.next_follow_up ? day(customer.next_follow_up) : "None planned"}</dd>
          </dl>
          <p class="text-muted-foreground text-sm">These change on their own pages, so saving this form leaves them as they are.</p>
        </section>
      {/if}
      {#if !record}
        <section class="card grid gap-4"><h2>May we contact them?</h2><ConsentFields {form} /></section>
        <p class="note text-sm">You can add a Social Security number or Medicare ID after you save.</p>
      {/if}
    </div>
  </div>
</form>

<style>
  /* The side stays in view beside a long form. Stacked under it on a phone, it just follows the form. */
  @container page (width >= 52rem) { .side { position: sticky; top: 16px; } }
</style>
