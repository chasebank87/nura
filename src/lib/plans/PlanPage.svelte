<script lang="ts">
  import { goto } from "$app/navigation";
  import DeleteAsk from "$lib/app/DeleteAsk.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { day, money, plural } from "$lib/app/format";
  import AskAbout from "$lib/ai/AskAbout.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import PinButton from "$lib/app/PinButton.svelte";
  import { memory } from "$lib/app/recents.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { counties, countyText } from "$lib/customers/api";
  import LinkedDocuments from "$lib/documents/LinkedDocuments.svelte";
  import { cmsId, dataAge, matchReason, plans, reviewMarks, yearName } from "./api";
  import History from "$lib/settings/History.svelte";
  import { stateName } from "$lib/policies/api";
  import PolicyRows from "$lib/policies/PolicyRows.svelte";

  let { id }: { id: string } = $props();
  const plan = new Loaded(() => plans.get(id));
  const places = new Loaded(counties);
  let deleting = $state(false);
  $effect(() => { if (plan.code === "not_found") void memory.forget({ kind: "plan", id }); });

  async function remove() {
    const receipt = await act(() => plans.remove(id), "Moved to Trash");
    if (receipt) {
      await goto("/plans");
      // After leaving, so the page can't record the visit again. Undo brings it back on the next visit.
      void memory.forget({ kind: "plan", id });
    }
    return receipt !== null;
  }
</script>

<Section from={plan}>
  {#snippet children(p)}
    {@const r = p.record}
    {@const marks = reviewMarks(r.review)}
    <Hero title={r.name} trail={[{ label: "Plans", href: "/plans" }, { label: r.name }]} detail="{r.carrier}, {yearName(r.plan_year)}">
      {#snippet actions()}
        <PinButton kind="plan" {id} name={r.name} />
        <Button variant="secondary" href="/plans/{id}/edit">Edit</Button>
        <AskAbout kind="plan" {id} name={r.name} />
        {#if r.retired_on}
          <Button variant="secondary" href="/plans/{id}/retire">Follow-up tasks</Button>
          <Button variant="secondary" onclick={() => act(() => plans.reactivate(id), "Plan can be sold again")}>Reactivate</Button>
        {:else}<Button variant="secondary" href="/plans/{id}/retire">Retire</Button>{/if}
        {#if p.policies.length === 0}<Button variant="ghost" onclick={() => (deleting = true)}>Delete</Button>{/if}
      {/snippet}
    </Hero>
    {#if r.retired_on}<p class="note">{r.retired ? "Retired" : "Retires"} {day(r.retired_on)}. {r.retired_reason}</p>{/if}
    {#if marks.length > 0}
      <div class="note flex flex-wrap items-center gap-3"><span class="flex-1">{marks.includes("copied") ? "This plan was copied from another year. Check its premium, ID and amounts." : "Some of this plan's values aren't checked yet. Check them, then mark the plan reviewed."}</span>
        <Button variant="secondary" onclick={() => act(() => plans.reviewed(id), "Marked as reviewed")}>Mark reviewed</Button></div>
    {/if}
    {#if p.duplicates.length > 0}<p class="note">Same CMS ID, year and type: {#each p.duplicates as d, i (d.id)}{i ? ", " : ""}<a class="underline" href="/plans/{d.id}">{d.name}</a>{/each}.</p>{/if}
    <div class="split">
      <div class="grid gap-3.5">
        <section class="card">
          <h2>Details</h2>
          <dl class="facts">
            <dt>Type</dt><dd>{r.type_name}</dd><dt>Carrier</dt><dd>{r.carrier}</dd><dt>Plan year</dt><dd>{yearName(r.plan_year)}</dd>
            <dt>CMS ID</dt><dd>{cmsId(r) ?? "Not set"}</dd><dt>Monthly premium</dt><dd>{money(r.premium)}</dd>
            <dt>Usual commission</dt><dd>{money(r.default_commission)}</dd><dt>Usual monthly residual</dt><dd>{money(r.default_residual)}</dd>
            <dt>Document link</dt><dd class="select-text">{r.document_url ?? "Not set"}</dd>
          </dl>
          {#if r.coverage}<h2 class="mt-5">Coverage</h2><p class="mt-1 break-words whitespace-pre-wrap">{r.coverage}</p>{/if}
          {#if r.description}<h2 class="mt-5">Description</h2><p class="mt-1 break-words whitespace-pre-wrap">{r.description}</p>{/if}
        </section>
        <section class="card">
          <h2>Policies</h2>
          <dl class="my-3 flex flex-wrap gap-5">
            {#each Object.entries(p.counts) as [state, n] (state)}<div><dt class="text-muted-foreground text-sm">{stateName(state)}</dt><dd class="text-2xl font-extrabold">{n}</dd></div>{/each}
          </dl>
          <PolicyRows policies={p.policies} name="plan" />
        </section>
      </div>
      <div class="grid gap-3.5">
        <section class="card">
          <h2>Service area</h2>
          {#if p.service_area.length > 0}
            <p class="mt-1">{plural(p.service_area.length, "county", "counties")} in the CMS data.</p>
            <details class="mt-2"><summary>Counties</summary><p class="mt-1 text-sm break-words">{p.service_area.map((fips) => countyText(places.data, fips)).sort((a, b) => a.localeCompare(b)).join("; ")}</p></details>
          {:else}<p class="mt-1">Unknown. {matchReason(p.area_reason)}</p>{/if}
          {#if p.dataset}<p class="text-muted-foreground mt-2 text-sm">{dataAge(p.dataset)}.</p>
          {:else if p.area_reason === "no_dataset"}<Button class="mt-3" variant="secondary" href="/settings/plan-data">Import CMS data</Button>{/if}
        </section>
        <section class="card">
          <h2>Interested customers</h2>
          <p class="text-muted-foreground text-sm">People interested in {r.type_name}.</p>
          <ul class="mt-2 grid max-h-72 gap-1.5 overflow-auto">
            {#each p.interested as c (c.id)}<li class="flex flex-wrap items-center gap-2"><a class="font-semibold" href="/customers/{c.id}">{c.name}</a>{#if c.do_not_contact}<Chip tone="bad">Do not contact</Chip>{/if}</li>
            {:else}<li>Nobody yet.</li>{/each}
          </ul>
        </section>
        <LinkedDocuments kind="plan" {id} title={r.name} />
      </div>
    </div>
    <History table="plan" {id} />
    <DeleteAsk bind:open={deleting} table="plan" {id} title="Move {r.name} to Trash?" note="No policy uses this plan." onconfirm={remove} />
  {/snippet}
</Section>
