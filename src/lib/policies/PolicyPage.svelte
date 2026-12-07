<script lang="ts">
  import Review from "$lib/app/Review.svelte";
  import { goto } from "$app/navigation";
  import DeleteAsk from "$lib/app/DeleteAsk.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { day, instant, money } from "$lib/app/format";
  import AskAbout from "$lib/ai/AskAbout.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import PinButton from "$lib/app/PinButton.svelte";
  import { memory } from "$lib/app/recents.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { counties, countyText } from "$lib/customers/api";
  import LinkedDocuments from "$lib/documents/LinkedDocuments.svelte";
  import { yearName } from "$lib/plans/api";
  import History from "$lib/settings/History.svelte";
  import { monthName, policies, stateName, stateText, stateTone, unverified } from "./api";
  import ChangeStatus from "./ChangeStatus.svelte";
  import ResidualChange from "./ResidualChange.svelte";

  let { id }: { id: string } = $props();
  const policy = new Loaded(() => policies.get(id));
  const places = new Loaded(counties);
  let changing = $state(false);
  let residual = $state(false);
  let deleting = $state(false);
  $effect(() => { if (policy.code === "not_found") void memory.forget({ kind: "policy", id }); });

  async function remove() {
    const receipt = await act(() => policies.remove(id), "Moved to Trash");
    if (receipt) {
      await goto("/policies");
      // After leaving, so the page can't record the visit again. Undo brings it back on the next visit.
      void memory.forget({ kind: "policy", id });
    }
    return receipt !== null;
  }
</script>

<Section from={policy}>
  {#snippet children(p)}
    {@const r = p.record}
    <Hero title={r.plan_name} detail={p.customer.name} trail={[{ label: "Customers", href: "/customers" }, { label: p.customer.name, href: `/customers/${p.customer.id}` }, { label: r.plan_name || "Policy" }]}>
      {#snippet actions()}
        <PinButton kind="policy" {id} name={r.plan_name} customer={p.customer.id} />
        <Button variant="ghost" onclick={() => (deleting = true)}>Delete</Button>
        <Button variant="secondary" href="/policies/{id}/edit">Edit</Button>
        <AskAbout kind="policy" {id} name={r.plan_name} />
        <Button onclick={() => (changing = true)}>Change status</Button>
      {/snippet}
    </Hero>
    <section class="wallet">
      <div class="flex flex-wrap items-center gap-3"><div class="min-w-40 flex-1"><p class="text-muted-foreground">{r.carrier}</p><b class="text-xl break-words">{r.plan_name}</b></div><Chip tone={stateTone(r)}>{stateText(r)}</Chip></div>
      <dl class="mt-8 flex flex-wrap gap-8">
        <div><dt class="text-muted-foreground text-sm">Effective</dt><dd class="font-bold">{day(r.effective_date, "long")}</dd></div>
        <div><dt class="text-muted-foreground text-sm">Last coverage date</dt><dd class="font-bold">{day(r.end_date, "long")}</dd></div>
        <div><dt class="text-muted-foreground text-sm">Plan year</dt><dd class="font-bold">{yearName(r.plan_year)}</dd></div>
        <div><dt class="text-muted-foreground text-sm">Customer</dt><dd class="font-bold"><a class="underline" href="/customers/{p.customer.id}">{p.customer.name}</a></dd></div>
        <div><dt class="text-muted-foreground text-sm">Customer's county now</dt><dd class="font-bold">{countyText(places.data, p.customer.county_fips)}</dd></div>
      </dl>
    </section>
    {#if r.plan_id === null}<div class="note flex flex-wrap items-center gap-3"><span class="flex-1">This policy isn't linked to a plan in your catalog, so its commission and residual can't come from a plan.</span><Button variant="secondary" href="/policies/link?policy={id}">Link to a plan</Button></div>{/if}
    {#if r.in_force === null}<p class="note">A date is missing, so this policy is left out of dated totals. <a class="underline" href="/policies/{id}/edit">Add the date</a></p>{/if}
    <Review table="policy" {id} marks={r.review} />
    {#if unverified(r.review)}
      <div class="note flex flex-wrap items-center gap-3"><span class="flex-1">An amount on this policy isn't confirmed. Reports count it as missing until you confirm it or enter a new one.</span><Button variant="secondary" onclick={() => act(() => policies.confirmAmounts(id), "Amounts confirmed")}>Confirm</Button></div>
    {/if}
    <div class="split">
      <div class="grid gap-3.5">
        <section class="card">
          <h2>At time of sale</h2>
          {#if r.snapshot_is_current}<p class="text-muted-foreground text-sm">The details at the time of sale aren't known. These come from the current plan.</p>{/if}
          <dl class="facts">
            <dt>Plan</dt><dd>{#if r.plan_id}<a class="underline" href="/plans/{r.plan_id}">{r.plan_name}</a>{:else}{r.plan_name}{/if}</dd>
            <dt>Type</dt><dd>{r.plan_type}</dd><dt>Carrier</dt><dd>{r.carrier}</dd><dt>CMS ID</dt><dd>{r.cms_id ?? "Not set"}</dd>
            <dt>Sold</dt><dd>{day(r.sale_date)}</dd><dt>Carrier policy number</dt><dd>{r.policy_number ?? "Not set"}</dd><dt>Expected commission</dt><dd>{money(r.commission)}{r.review.includes("commission_unverified") ? ", not confirmed" : ""}</dd>
            {#if p.allowance.on}<dt>Healthy Options Allowance</dt><dd>{p.allowance.value === "qualified" ? "Qualified" : p.allowance.value === "not_qualified" ? "Not qualified" : "Unknown"}, as printed, scanned {day(p.allowance.on)}</dd>{/if}
            {#if r.unmatched_reason}<dt>Reason for unmatched plan</dt><dd>{r.unmatched_reason}</dd>{/if}
          </dl>
          {#if r.notes}<h2 class="mt-5">Notes</h2><p class="mt-1 break-words whitespace-pre-wrap">{r.notes}</p>{/if}
        </section>
        <section class="card">
          <div class="flex items-center gap-2"><h2 class="flex-1">Expected monthly residual</h2><Button variant="secondary" onclick={() => (residual = true)}>Change from a month</Button></div>
          <ul class="mt-2 grid gap-2">
            {#each p.residuals as change (change.id)}
              {@const first = change.from_month === "0000-00"}
              <li class="flex items-center gap-2"><span class="flex-1">{first ? "From the start" : `From ${monthName(change.from_month)}`}</span><b class="tabular-nums">{money(change.amount)}</b>
                {#if !first}<Button variant="ghost" aria-label="Remove the change from {monthName(change.from_month)}" onclick={() => act(() => policies.removeResidual(id, change.id), "Residual change removed")}>Remove</Button>{/if}</li>
            {:else}<li>Unknown</li>{/each}
          </ul>
          <p class="text-muted-foreground mt-2 text-sm">A month counts when the policy is in force on its first day.</p>
        </section>
      </div>
      <div class="grid gap-3.5">
        <section class="card">
          <h2>Status history</h2>
          <ol class="mt-2 grid gap-3">
            {#each p.history as h (h.id)}<li><b>{stateName(h.new_status)}</b>{h.effective_on ? `, ${day(h.effective_on)}` : ""}{#if h.reason}<span class="block break-words">{h.reason}</span>{/if}<span class="text-muted-foreground block text-sm">Recorded {instant(h.recorded_at)}</span></li>{:else}<li>No status changes are recorded.</li>{/each}
          </ol>
        </section>
        <LinkedDocuments kind="policy" {id} title={r.plan_name} />
      </div>
    </div>
    <History table="policy" {id} />
    <ChangeStatus policy={p} bind:open={changing} />
    <ResidualChange policy={id} bind:open={residual} />
    <DeleteAsk bind:open={deleting} table="policy" {id} title="Move this policy to Trash?" note="The customer's status is checked again." onconfirm={remove} />
  {/snippet}
</Section>

<style>
  .wallet { padding: 24px 28px; border-radius: 32px; background: linear-gradient(135deg, var(--section-soft), var(--card)); }
</style>
