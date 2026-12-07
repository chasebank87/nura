<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, explain, type Row } from "$lib/app/call";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { moneyInput, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Button } from "$lib/components/ui/button";
  import { toCents } from "./amounts";
  import { plans, salesYear, type Plan, type PlanType } from "./api";

  let { plan, types }: { plan?: Plan; types: PlanType[] } = $props();

  // svelte-ignore state_referenced_locally
  const record = plan;
  const textFields = ["name", "carrier", "cms_contract", "cms_plan", "cms_segment", "coverage", "description", "document_url"] as const;
  const amounts = ["premium", "default_commission", "default_residual"] as const;
  const form = new Form(record ? `plan:${record.id}` : "plan:new", {
    ...Object.fromEntries(textFields.map((f) => [f, String(record?.[f] ?? "")])),
    ...Object.fromEntries(amounts.map((f) => [f, moneyInput(record?.[f])])),
    plan_type_id: record?.plan_type_id ?? "",
    plan_year: record ? String(record.plan_year ?? "") : String(salesYear(todayText())),
  });
  const fromPolicy = $derived(page.url.searchParams.get("for") === "policy");
  const customer = $derived(page.url.searchParams.get("customer") ?? "");
  const event = $derived(page.url.searchParams.get("event") ?? "");
  // The policy page that a new plan returns to.
  const policyPage = $derived(`/policies/new?customer=${customer}${event ? `&event=${event}` : ""}`);
  const back = $derived(record ? `/plans/${record.id}` : fromPolicy ? policyPage : "/plans");
  const options = $derived([
    ["", "Choose a type"] as const,
    ...types.filter((t) => t.active || t.id === record?.plan_type_id).map((t) => [t.id, t.name] as const),
  ]);

  let patch: Row = {};
  let asking = $state(false);
  let sameId = $state<string[]>([]);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    // A new plan sends its year even when the starting value was kept.
    patch = record ? form.patch() : { plan_year: String(form.values.plan_year) || null, ...form.patch() };
    if (!toCents(form, patch, [...amounts])) return;
    if (typeof patch.plan_year === "string") patch.plan_year = /^\d{4}$/.test(patch.plan_year.trim()) ? Number(patch.plan_year) : patch.plan_year;
    const values: Row = { ...(record as Row | undefined), ...patch };
    try {
      sameId = (await plans.duplicates(record?.id ?? null, values)).map((p) => p.name);
    } catch (error) {
      form.problem = explain(asError(error));
      return;
    }
    const identity = ["cms_contract", "cms_plan", "cms_segment", "plan_year", "plan_type_id"];
    if (sameId.length > 0 && identity.some((f) => f in patch)) asking = true;
    else await save(false);
  }

  async function save(confirmed: boolean) {
    const receipt = await form.submit(() => plans.save(record?.id ?? null, patch, record?.version ?? null, confirmed), "Plan saved");
    if (!receipt) return;
    await goto(!record && fromPolicy ? `${policyPage}&plan=${receipt.id}` : `/plans/${receipt.id}`);
  }
</script>

<form class="contents" onsubmit={submit}>
  <Hero title={record ? "Edit plan" : "New plan"} trail={record ? [{ label: "Plans", href: "/plans" }, { label: record.name, href: `/plans/${record.id}` }, { label: "Edit" }] : [{ label: "Plans", href: "/plans" }, { label: "New plan" }]} detail={record?.name ?? (fromPolicy ? "Your policy draft is kept." : "")}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save plan"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <section class="card grid gap-4">
    <Field {form} name="name" label="Plan name" required />
    <div class="two items-start"><Field {form} name="carrier" label="Carrier" required /><Field {form} name="plan_type_id" label="Type" type="select" {options} required /></div>
    <div class="two items-start">
      <Field {form} name="plan_year" label="Plan year" hint="Four digits. Empty means unknown." />
      <Field {form} name="premium" label="Monthly premium" hint="Empty is unknown. Enter 0 if it is free." />
    </div>
    <fieldset class="grid items-start gap-4 sm:grid-cols-3">
      <legend class="mb-2 font-bold">CMS ID</legend>
      <Field {form} name="cms_contract" label="Contract" hint="Like H0000" /><Field {form} name="cms_plan" label="Plan" hint="Like 014" /><Field {form} name="cms_segment" label="Segment" hint="Like 000" />
    </fieldset>
    <div class="two items-start">
      <Field {form} name="default_commission" label="Usual commission" hint="New policies start with this amount." />
      <Field {form} name="default_residual" label="Usual monthly residual" hint="New policies start with this amount." />
    </div>
    <Field {form} name="coverage" label="Coverage" type="area" rows={3} />
    <Field {form} name="description" label="Description" type="area" />
    <Field {form} name="document_url" label="Document link" hint="A web address. The app only stores it." />
  </section>
</form>
<Ask bind:open={asking} title="Save another plan with this ID?" detail="Already in the catalog for this year and type: {sameId.join(', ')}." action="Save anyway" onconfirm={() => save(true)} />
