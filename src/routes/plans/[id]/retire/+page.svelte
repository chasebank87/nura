<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { addDays, day, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { plans, type Affected } from "$lib/plans/api";
  import { stateName, stateTone } from "$lib/policies/api";

  const id = $derived(page.params.id!);
  const loaded = new Loaded(async () => {
    const [plan, affected] = await Promise.all([plans.get(page.params.id!), plans.affected(page.params.id!)]);
    return { plan: plan.record, affected };
  });
  const uid = $props.id();
  let on = $state(todayText());
  let reason = $state("");
  let tasks = $state(true);
  let due = $state(addDays(todayText(), 30));
  // Do Not Contact customers start left out.
  let choice = $state<Record<string, boolean>>({});
  let busy = $state(false);
  let problem = $state("");
  const wanted = (a: Affected) => !a.has_task && (choice[a.customer_id] ?? !a.do_not_contact);

  async function run(event: SubmitEvent, plan: { version: number; retired_on: string | null }, affected: Affected[]) {
    event.preventDefault();
    const customers = tasks ? affected.filter(wanted).map((a) => a.customer_id) : [];
    problem = "";
    if (!plan.retired_on && (!on || !reason.trim())) problem = "Add a date and a reason.";
    else if (tasks && customers.length > 0 && (!due || due < todayText())) problem = "Choose a task date of today or later.";
    if (problem) return;
    busy = true;
    const receipt = await act(
      () => plan.retired_on
        ? plans.followUp(id, customers, due)
        : plans.retire(id, { retired_on: on, retired_reason: reason }, customers, due || null, plan.version),
      plan.retired_on ? "Follow-up tasks added" : "Plan retired");
    busy = false;
    if (receipt) await goto(`/plans/${id}`);
  }
</script>

<Section from={loaded}>
  {#snippet children({ plan, affected })}
    {@const count = tasks ? affected.filter(wanted).length : 0}
    <form class="contents" onsubmit={(e) => run(e, plan, affected)}>
      <Hero title={plan.retired_on ? `Follow up on ${plan.name}` : `Retire ${plan.name}?`} trail={[{ label: "Plans", href: "/plans" }, { label: plan.name, href: `/plans/${id}` }, { label: plan.retired_on ? "Follow-up tasks" : "Retire" }]} detail={plan.retired_on ? "Add tasks for customers who still have this plan." : "It will stop appearing for new policies. Current policies stay."}>
        {#snippet actions()}
          <Button variant="secondary" href="/reports/retirement/{id}">Report PDF</Button>
          <Button variant="secondary" href="/plans/{id}">Cancel</Button>
          <Button type="submit" disabled={busy || (!!plan.retired_on && count === 0)}>{plan.retired_on ? "Add tasks" : "Retire plan"}</Button>
        {/snippet}
      </Hero>
      {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
      <div class="split">
        <section class="card">
          <h2>Who is affected</h2>
          <p class="text-muted-foreground text-sm">Policies that have ended are left out.</p>
          {#if affected.length === 0}<Empty mood="happy" title="Nobody is affected" detail="No policy on this plan is pending, in force or of unknown date." />{/if}
          <ul class="mt-2 grid gap-3">
            {#each affected as a (a.customer_id)}
              <li class="flex flex-wrap items-center gap-2">
                <label class="flex min-w-40 flex-1 items-center gap-2 font-semibold">
                  <input type="checkbox" disabled={!tasks || a.has_task} checked={tasks && wanted(a)} onchange={(e) => (choice[a.customer_id] = e.currentTarget.checked)} />{a.name}
                </label>
                <span class="text-muted-foreground text-sm">{plural(a.policies.length, "policy", "policies")}</span>
                {#each a.policies as p (p.id)}<Chip tone={stateTone(p)}>{p.in_force === null ? "Needs a date" : stateName(p.state)}</Chip>{/each}
                {#if a.do_not_contact}<Chip tone="bad">Do not contact</Chip>{/if}
                {#if a.has_task}<Chip>Open task exists</Chip>{/if}
              </li>
            {/each}
          </ul>
        </section>
        <section class="card grid gap-4">
          {#if !plan.retired_on}
            <div class="grid gap-1.5"><Label for="{uid}-on">Retire on</Label><Input id="{uid}-on" type="date" bind:value={on} required /></div>
            <div class="grid gap-1.5"><Label for="{uid}-reason">Reason</Label><Input id="{uid}-reason" bind:value={reason} maxlength={500} required /></div>
          {/if}
          <label class="flex items-center gap-2 font-semibold"><input type="checkbox" bind:checked={tasks} />Add a service task for each chosen customer</label>
          <div class="grid gap-1.5"><Label for="{uid}-due">Task due date</Label><Input id="{uid}-due" type="date" min={todayText()} bind:value={due} disabled={!tasks} /></div>
          <p role="status">{plural(count, "task")}{count ? `, due ${day(due)}` : ""}. One per customer, even with several policies.</p>
          {#if tasks && affected.some((a) => a.do_not_contact && wanted(a))}<p class="note">You included someone marked Do not contact. Service tasks are allowed, but check why they asked.</p>{/if}
        </section>
      </div>
    </form>
  {/snippet}
</Section>
