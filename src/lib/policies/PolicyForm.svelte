<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { tick } from "svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { call, type Row } from "$lib/app/call";
  import Empty from "$lib/app/Empty.svelte";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { money, moneyInput, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { consent, counties, countyText, type Listed } from "$lib/customers/api";
  import { events, linkKinds } from "$lib/events/api";
  import { toCents } from "$lib/plans/amounts";
  import { matchReason, plans, salesYear, yearName, type MatchedPlan } from "$lib/plans/api";
  import { startingAmount, unchecked } from "$lib/plans/starting";
  import MatchInfo from "$lib/plans/MatchInfo.svelte";
  import Picker from "$lib/tasks/Picker.svelte";
  import { policies, type Policy } from "./api";

  let { policy, people, event }: { policy?: Policy; people: Listed[]; event?: { id: string; name: string } } = $props();

  // svelte-ignore state_referenced_locally
  const record = policy?.record;
  // svelte-ignore state_referenced_locally
  const original = policy?.residuals.find((r) => r.from_month === "0000-00");
  // The customer the page was opened for. Each has its own draft, so one never shows up for another.
  const opened = page.url.searchParams.get("customer") ?? "";
  // svelte-ignore state_referenced_locally
  const from = event;
  const key = record ? `policy:${record.id}` : `policy:new:${opened}${from ? `:${from.id}` : ""}`;
  const shared = {
    customer_id: record?.customer_id ?? opened,
    sale_date: record ? (record.sale_date ?? "") : todayText(),
    effective_date: record?.effective_date ?? "",
    end_date: record?.end_date ?? "",
    policy_number: record?.policy_number ?? "",
    commission: moneyInput(record?.commission),
    residual: moneyInput(original?.amount),
    notes: record?.notes ?? "",
    unmatched_reason: record?.unmatched_reason ?? "",
  };
  const form = new Form(key, record ? shared : { ...shared, plan_id: "", status: "pending", ...(from ? { event_kind: "direct" } : {}) });
  // Where "New plan" returns to, with this draft.
  const newPlan = `/plans/new?for=policy&customer=${opened}${from ? `&event=${from.id}` : ""}`;

  let year = $state(salesYear(todayText()));
  let showAll = $state(false);
  const customer = $derived(String(form.values.customer_id));
  const matches = new Loaded(() => plans.matches(String(form.values.customer_id) || null, year));
  $effect(() => {
    void [customer, year];
    if (!record) void matches.reload();
  });
  // The plan year follows the effective date until the user picks another.
  $effect(() => {
    const date = String(form.values.effective_date);
    if (date) year = salesYear(todayText(), date);
  });
  const years = $derived([...new Set([year, ...[-1, 0, 1].map((n) => Number(todayText().slice(0, 4)) + n)])].sort((a, b) => b - a));
  const picked = $derived(matches.data?.plans.find((p) => p.id === form.values.plan_id));
  const visible = $derived(matches.data?.plans.filter((p) => showAll || p.match.state === "available" || p.id === form.values.plan_id) ?? []);
  const needsReason = $derived(!!picked && picked.match.state !== "available");
  const blank = $derived(!!picked && (unchecked(picked, "default_commission") || unchecked(picked, "default_residual")));
  const suggestions = ["Carrier confirmed it", "CMS data doesn't cover this type", "Customer is moving"];

  function pick(plan: MatchedPlan) {
    form.values.plan_id = plan.id;
    form.values.commission = moneyInput(startingAmount(plan, "default_commission"));
    form.values.residual = moneyInput(startingAmount(plan, "default_residual"));
  }

  // Coming back from "New plan": wait for the draft, then choose the plan that was added.
  let wanted = record ? null : page.url.searchParams.get("plan");
  $effect(() => {
    const plan = matches.data?.plans.find((p) => p.id === wanted);
    if (!plan) return;
    wanted = null;
    void call("draft_load", { key }).catch(() => null).then(tick).then(() => pick(plan));
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    // A new policy sends every field, so a cleared amount stays unknown.
    const patch: Row = record ? form.patch() : Object.fromEntries(Object.entries(form.values).map(([k, v]) => [k, v === "" ? null : String(v)]));
    const kind = String(patch.event_kind ?? "");
    delete patch.event_kind;
    if (!record && !needsReason) patch.unmatched_reason = null;
    if (!toCents(form, patch, ["commission", "residual"])) return;
    const receipt = await form.submit(() => (from ? events.createPolicy(from.id, patch, kind) : policies.save(record?.id ?? null, patch, record?.version ?? null)), "Policy saved");
    if (!receipt) return;
    await goto(`/policies/${receipt.id}`);
  }
  const back = record ? `/policies/${record.id}` : from ? `/events/${from.id}?tab=policies` : "/policies";
  const person = $derived(people.find((p) => p.id === customer));
  const before = $derived(people.find((p) => p.id === record?.customer_id));
  const moving = $derived(!!record && customer !== "" && customer !== record.customer_id);
  const places = new Loaded(counties);
</script>

<form class="contents" onsubmit={save}>
  <Hero title={record ? "Edit policy" : person ? `New policy for ${person.name}` : "New policy"} detail={record?.plan_name ?? (from ? `From ${from.name}` : "")}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save policy"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <section class="card two items-start">
    <Picker label="Customer" required hint={record ? "Moving a policy moves its tasks and activities too, and updates both customers." : ""} error={form.errors.customer_id} bind:value={form.values.customer_id as string}
      items={people.map((p) => ({ id: p.id, name: p.name, detail: p.phone ?? p.email ?? "", note: consent(p) }))} />
    {#if !record}<Field {form} name="status" label="Status" type="select" options={[["pending", "Pending"], ["active", "Active"]]} hint="Active needs an effective date." />{/if}
    {#if from}<Field {form} name="event_kind" label="How it came about" type="select" options={linkKinds} hint="{from.name} becomes the policy's main event." />{/if}
    {#if !record && people.length === 0}<p class="self-end">Add a customer first. <a class="underline" href="/customers/new">New customer</a></p>{/if}
  </section>
  {#if moving}<p class="note" role="status">This policy's tasks and activities move to {person?.name ?? "the new customer"} too. If the same task is already open there, the old one stays with {before?.name ?? "the earlier customer"} and loses its link to this policy.</p>{/if}
  {#if !record}
    <section class="card grid gap-3">
      <div class="flex flex-wrap items-center gap-2">
        <h2 class="flex-1">Plan</h2>
        <label class="flex items-center gap-2 text-sm font-semibold">Plan year<select class="select w-auto" bind:value={year}>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select></label>
        <div class="flex gap-1" role="group" aria-label="Plans shown">
          <button type="button" class="pill" aria-pressed={!showAll} onclick={() => (showAll = false)}>Matches</button>
          <button type="button" class="pill" aria-pressed={showAll} onclick={() => (showAll = true)}>Show all</button>
        </div>
        <Button variant="secondary" href={newPlan}>New plan</Button>
      </div>
      {#if form.errors.plan_id}<p class="text-destructive text-sm" role="alert">Choose a plan that can be sold.</p>{/if}
      <Section from={matches}>
        {#snippet children(m)}
          {#if !m.dataset}<p class="note">There is no CMS data for {year}, so matches are unknown. <a class="underline" href="/settings/plan-data">Import CMS data</a></p>
          {:else}<p class="text-muted-foreground text-sm">Matched on this Mac{m.county_fips ? ` for ${countyText(places.data, m.county_fips)}` : ""}. <a class="underline" href="/plans/cms?year={year}&customer={customer}">Look in CMS data</a></p>{/if}
          {#if customer && !m.county_fips}<p class="note">{matchReason("no_county")} <a class="underline" href="/customers/{customer}/edit">Edit customer</a></p>{/if}
          {#if m.plans.length === 0}
            <Empty mood="happy" title="No plans for {year}" detail="Add a plan, or choose another year."><Button href={newPlan}>New plan</Button></Empty>
          {:else if visible.length === 0}
            <Empty mood="happy" title="No plan is known to be available" detail="{m.plans.length} more can be shown with their match."><Button variant="secondary" onclick={() => (showAll = true)}>Show all</Button></Empty>
          {:else}
            <fieldset class="grid max-h-[46vh] gap-3 overflow-auto p-1 sm:grid-cols-2">
              <legend class="sr-only">Choose a plan</legend>
              {#each visible as p (p.id)}
                <label class="choice">
                  <span class="flex items-start gap-2"><input class="mt-1.5" type="radio" name="plan" value={p.id} checked={form.values.plan_id === p.id} onchange={() => pick(p)} /><b class="min-w-0 break-words">{p.name}</b></span>
                  <span class="text-muted-foreground text-sm">{p.carrier}, {p.type_name}, {p.premium === null ? "premium unknown" : `${money(p.premium)} premium`}</span>
                  {#if p.plan_year === null}<span><Chip tone="warn">{yearName(null)}</Chip></span>{/if}
                  <MatchInfo match={p.match} />
                </label>
              {/each}
            </fieldset>
          {/if}
        {/snippet}
      </Section>
    </section>
  {/if}
  {#if needsReason && picked}
    <section class="note grid gap-3" role="status">
      <p><b>{picked.match.state === "not_available" ? "This plan isn't sold in the customer's county." : "Availability is unknown."}</b> {matchReason(picked.match.reason)} Say why you are selling it.</p>
      <Field {form} name="unmatched_reason" label="Reason" required />
      <div class="flex flex-wrap gap-1.5">{#each suggestions as s (s)}<button type="button" class="pill" onclick={() => (form.values.unmatched_reason = s)}>{s}</button>{/each}</div>
    </section>
  {/if}
  <section class="card grid gap-4">
    <div class="grid items-start gap-4 sm:grid-cols-3"><Field {form} name="sale_date" label="Sale date" type="date" /><Field {form} name="effective_date" label="Effective date" type="date" /><Field {form} name="end_date" label="Last coverage date" type="date" /></div>
    {#if blank}<p class="note" role="status">This plan has an amount that nobody has checked, so it starts empty here. Check it on the plan to fill it in next time.</p>{/if}
    <div class="grid items-start gap-4 sm:grid-cols-3">
      <Field {form} name="commission" label="Expected commission" hint="Empty is unknown, not $0." />
      <Field {form} name="residual" label="Original monthly residual" hint={record ? "To change it from a month on, use the policy page." : "Empty is unknown, not $0."} />
      <Field {form} name="policy_number" label="Carrier policy number" />
    </div>
    {#if record}<Field {form} name="unmatched_reason" label="Reason for selling an unmatched plan" />{/if}
    <Field {form} name="notes" label="Notes" type="area" />
  </section>
</form>

<style>
  .choice { display: grid; gap: 6px; align-content: start; padding: 14px 16px; border-radius: 24px; background: var(--secondary); cursor: pointer; }
  .choice:has(input:checked) { outline: 3px solid var(--section); }
  .choice:has(input:focus-visible) { outline: 3px solid var(--ring); }
</style>
