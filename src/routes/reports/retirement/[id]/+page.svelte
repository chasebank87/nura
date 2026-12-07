<script lang="ts">
  import { page } from "$app/state";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { plans } from "$lib/plans/api";
  import { reports } from "$lib/reports/api";
  import EmailReport from "$lib/reports/EmailReport.svelte";
  import { forRetirement } from "$lib/reports/email";
  import ExportPdf from "$lib/reports/ExportPdf.svelte";

  const id = $derived(page.params.id!);
  const loaded = new Loaded(async () => {
    const [plan, affected] = await Promise.all([plans.get(page.params.id!), plans.affected(page.params.id!)]);
    return { plan: plan.record, affected };
  });
  const choices: [string, string, string][] = [
    ["phone", "Phone", ""], ["email", "Email", ""], ["address", "Address", ""], ["birth_date", "Birth date", "Off by default"],
    ["notes", "Notes", "Customer and policy notes. Off by default"], ["activities", "Activities", "Off by default"],
  ];
  let fields = $state(["phone", "email"]);
</script>

<Section from={loaded}>
  {#snippet children({ plan, affected })}
    <Hero title="Choose report fields" trail={[{ label: "Plans", href: "/plans" }, { label: plan.name, href: `/plans/${id}` }, { label: plan.retired_on ? "Follow-up tasks" : "Retire", href: `/plans/${id}/retire` }, { label: "Report fields" }]} detail="Customers affected when {plan.name} retires">
      {#snippet actions()}<Button variant="secondary" href="/plans/{id}/retire">Back</Button><EmailReport base={forRetirement(id)} /><ExportPdf save={() => reports.retirement(id, $state.snapshot(fields))} what="The PDF lists {plural(affected.length, 'customer')} with the fields you chose." />{/snippet}
    </Hero>
    <div class="split">
      <section class="card">
        <h2>Who is in it</h2>
        <p class="text-muted-foreground text-sm">Policies that have ended are left out.</p>
        {#if affected.length === 0}<Empty mood="happy" title="Nobody is affected" detail="No policy on this plan is pending, in force or of unknown date." />{/if}
        <ul class="mt-2 grid gap-2">{#each affected as a (a.customer_id)}<li class="flex flex-wrap items-center gap-2"><a class="flex-1 font-semibold" href="/customers/{a.customer_id}">{a.name}</a><span class="text-muted-foreground text-sm">{plural(a.policies.length, "policy", "policies")}</span>{#if a.do_not_contact}<Chip tone="bad">Do not contact</Chip>{/if}</li>{/each}</ul>
      </section>
      <section class="card">
        <fieldset class="grid gap-3">
          <legend class="mb-2 font-extrabold">Fields</legend>
          {#each choices as [key, label, hint] (key)}<label class="flex items-start gap-2"><input class="mt-1" type="checkbox" value={key} bind:group={fields} /><span><b>{label}</b>{#if hint}<span class="text-muted-foreground block text-sm">{hint}</span>{/if}</span></label>{/each}
        </fieldset>
        <p class="text-muted-foreground mt-4 text-sm">Social Security numbers and Medicare IDs are never in this file.</p>
      </section>
    </div>
  {/snippet}
</Section>
