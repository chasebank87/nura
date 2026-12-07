<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { tick } from "svelte";
  import { toast } from "svelte-sonner";
  import Chip from "$lib/app/Chip.svelte";
  import { asError, call, changed, explain, offerUndo, type Row } from "$lib/app/call";
  import Empty from "$lib/app/Empty.svelte";
  import Field from "$lib/app/Field.svelte";
  import { here } from "$lib/app/device";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { money, moneyInput, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { consent, counties, countyText, type Listed } from "$lib/customers/api";
  import { events, linkKinds } from "$lib/events/api";
  import { toCents } from "$lib/plans/amounts";
  import { comparison, matchReason, plans, salesYear, yearName, type MatchedPlan } from "$lib/plans/api";
  import { startingAmount, unchecked } from "$lib/plans/starting";
  import MatchInfo from "$lib/plans/MatchInfo.svelte";
  import { keyOf, keyText, offerEmpty, offerHidden, offerLine, searchOffered, showSearch, OFFERED_TITLE, snpName, type Listed as CmsListed } from "$lib/plans/compare";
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

  // A plan chosen in a comparison brings its year.
  let year = $state(Number(page.url.searchParams.get("year")) || salesYear(todayText()));
  let showAll = $state(false);
  const customer = $derived(String(form.values.customer_id));
  const matches = new Loaded(() => plans.matches(String(form.values.customer_id) || null, year));
  // Loaded already loads once and after every change, so these effects skip their first run.
  // svelte-ignore state_referenced_locally
  let loadedFor = `${customer}|${year}`;
  $effect(() => {
    const now = `${customer}|${year}`;
    if (now === loadedFor) return;
    loadedFor = now;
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
  // CMS plans sold in the customer's county that the catalog doesn't have. "Show all" shows SNPs too.
  const offered = new Loaded(async () => (record ? null : comparison.salePlans(year, String(form.values.customer_id) || null, showAll)));
  let search = $state("");
  // svelte-ignore state_referenced_locally
  let offeredFor = `${customer}|${year}|${showAll}`;
  $effect(() => {
    const now = `${customer}|${year}|${showAll}`;
    if (now === offeredFor) return;
    offeredFor = now;
    search = "";
    if (!record) void offered.reload();
  });
  const searching = $derived(showSearch(offered.data?.plans.length ?? 0, search));
  const offers = $derived(searchOffered(offered.data?.plans ?? [], searching ? search : ""));
  let adding = $state("");

  // Adds the plan to the catalog as its own step, which can be undone, then chooses it.
  // Cancelling the form keeps the catalog plan, and it stays in the list of changes to undo.
  async function addFromCms(p: CmsListed) {
    adding = keyText(keyOf(p));
    const asked = year;
    try {
      const got = await comparison.saleAdd(asked, keyOf(p));
      if (got.batch) offerUndo({ batch: got.batch, id: got.id }, "Plan added to your catalog. Its commission is unknown.", "Add plan from CMS data");
      search = "";
      // This reloads the catalog plans and the CMS group.
      changed.dispatchEvent(new Event("change"));
      await matches.latest;
      const plan = year === asked ? matches.data?.plans.find((x) => x.id === got.id) : undefined;
      if (!plan) {
        toast.error(`The plan is in your catalog for ${asked}, but it can't be chosen here now.`, { action: { label: "Open plan", onClick: () => void goto(`/plans/${got.id}`) } });
        return;
      }
      pick(plan);
      added = plan.id;
    } catch (error) {
      toast.error(explain(asError(error)));
    } finally {
      adding = "";
    }
  }
  // Undoing the add removes the plan, so the form lets go of it too.
  let added = $state("");
  $effect(() => {
    const data = matches.data;
    if (!added || !data || form.values.plan_id !== added || data.plans.some((p) => p.id === added)) return;
    added = "";
    form.values.plan_id = "";
  });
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
  // A new policy sits under the event or customer it was opened from, so the trail follows the URL, not the picker.
  const parent = $derived(people.find((p) => p.id === opened));
  const trail = $derived(policy ? [{ label: "Customers", href: "/customers" }, { label: policy.customer.name, href: `/customers/${policy.customer.id}` }, { label: policy.record.plan_name || "Policy", href: back }, { label: "Edit" }]
    : from ? [{ label: "Events", href: "/events" }, { label: from.name, href: `/events/${from.id}` }, { label: "Policies", href: back }, { label: "New policy" }]
    : parent ? [{ label: "Customers", href: "/customers" }, { label: parent.name, href: `/customers/${parent.id}` }, { label: "New policy" }]
    : [{ label: "Policies", href: "/policies" }, { label: "New policy" }]);
  const before = $derived(people.find((p) => p.id === record?.customer_id));
  const moving = $derived(!!record && customer !== "" && customer !== record.customer_id);
  const places = new Loaded(counties);
</script>

<form class="contents" onsubmit={save}>
  <Hero title={record ? "Edit policy" : person ? `New policy for ${person.name}` : "New policy"} detail={record?.plan_name ?? (from ? `From ${from.name}` : "")} {trail}>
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
        <label class="flex items-center gap-2 text-sm font-semibold">Plan year<Pick class="w-auto" bind:value={() => String(year), (v) => (year = Number(v))} options={years.map((y) => [String(y), String(y)] as const)} /></label>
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
          {:else}<p class="text-muted-foreground text-sm">Matched on {here}{m.county_fips ? ` for ${countyText(places.data, m.county_fips)}` : ""}. <a class="underline" href="/plans/cms?year={year}&customer={customer}">Look in CMS data</a></p>{/if}
          {#if customer && !m.county_fips}<p class="note">{matchReason("no_county")} <a class="underline" href="/customers/{customer}/edit">Edit customer</a></p>{/if}
          {#if m.plans.length === 0}
            <Empty mood="happy" title="No plans for {year}" detail="Add a plan, or choose another year."><Button href={newPlan}>New plan</Button></Empty>
          {:else if visible.length === 0}
            <Empty mood="happy" title="No confirmed matches" detail="No {year} plan is confirmed for this customer's county. Show all to see each plan and its match."><Button variant="secondary" onclick={() => (showAll = true)}>Show all</Button></Empty>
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
      <div class="grid gap-3">
        <h3>{OFFERED_TITLE}</h3>
        {#if offered.problem}<p class="text-destructive text-sm" role="alert">{offered.problem}</p>
        {:else if offered.data}
          {@const o = offered.data}
          {#if o.plans.length === 0}
            <p class="text-muted-foreground text-sm">{offerEmpty(o, year)}{#if o.reason === "no_county" && customer} <a class="underline" href="/customers/{customer}/edit">Edit customer</a>{:else if o.reason === "no_dataset"} <a class="underline" href="/settings/plan-data">Import CMS data</a>{/if}</p>
          {:else}
            <p class="text-muted-foreground text-sm">Sold in {o.county_name}. Choosing one adds it to your catalog with commission unknown.{offerHidden(o) ? ` ${offerHidden(o)}` : ""}</p>
            {#if searching}<Input type="search" placeholder="Search by name, carrier or CMS ID" aria-label="Search CMS plans" bind:value={search} />{/if}
            {#if offers.length === 0}<p class="text-muted-foreground text-sm">No CMS plan matches "{search}".</p>
            {:else}
              <ul class="grid max-h-[46vh] gap-3 overflow-auto p-1 sm:grid-cols-2" aria-label={OFFERED_TITLE}>
                {#each offers as p (keyText(keyOf(p)))}
                  <li class="choice">
                    <b class="min-w-0 break-words">{p.name}</b>
                    <span class="text-muted-foreground text-sm">{offerLine(p)}</span>
                    {#if p.snp_type}<span><Chip tone="warn">{snpName(p.snp_type)}</Chip></span>{/if}
                    <span><Button type="button" variant="secondary" disabled={adding !== ""} onclick={() => addFromCms(p)}>{adding === keyText(keyOf(p)) ? "Adding" : "Add and choose"}</Button></span>
                  </li>
                {/each}
              </ul>
            {/if}
          {/if}
        {/if}
      </div>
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
    {#if blank}<p class="note" role="status">This plan has unchecked amounts, so they start empty here. Check them on the plan page and mark it reviewed to fill them in next time.</p>{/if}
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
