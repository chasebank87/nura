<script lang="ts">
  // Settings › Nura assistant › Draft details (spec §10.6): the agent's own name, phone, email and website for drafts,
  // and the TPMO counts per county for the disclaimer (42 CFR 422.2267(e)(41)). Both sync to every device. Nura never
  // invents the counts: a draft to someone in a county without them waits until they are here.
  import { asError, call, explain } from "$lib/app/call";
  import { Loaded } from "$lib/app/load.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { counties } from "$lib/customers/api";
  import { countLine, countOk, type Details } from "./draft";

  const uid = $props.id();
  const states = new Loaded(counties);
  let details = $state.raw<Details>();
  let problem = $state("");
  let note = $state("");
  let agent = $state({ name: "", phone: "", email: "", website: "" });
  let state_ = $state("");
  let county = $state("");
  let organizations = $state("");
  let plans = $state("");
  let all = $state(false);

  async function load() {
    try {
      show(await call<Details>("ai_draft_details"));
    } catch (error) {
      problem = explain(asError(error));
    }
  }
  void load();

  function show(next: Details) {
    details = next;
    agent = { name: next.name, phone: next.phone, email: next.email, website: next.website };
  }

  async function run(command: string, args: Record<string, unknown>, done: string) {
    problem = "";
    note = "";
    try {
      show(await call<Details>(command, args));
      note = done;
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  async function saveAgent(event: SubmitEvent) {
    event.preventDefault();
    await run("ai_draft_agent_set", { agent: $state.snapshot(agent) }, "Your draft details are saved on all your devices.");
  }

  async function saveCount(event: SubmitEvent) {
    event.preventDefault();
    if (!countOk(county, organizations, plans)) return void (problem = "Pick a county and enter how many organizations and plans.");
    const saved = await run("ai_tpmo_set", { countyFips: county, organizations: Number(organizations), plans: Number(plans), representsAll: all }, "The counts are saved on all your devices.");
    if (saved) {
      organizations = "";
      plans = "";
      all = false;
    }
  }

  const countyOptions = $derived(states.data?.find((s) => s.fips === state_)?.counties ?? []);
</script>

<section id="draft-details" class="card grid gap-4" aria-labelledby="{uid}-draft">
  <div>
    <h2 id="{uid}-draft">Draft details</h2>
    <p class="text-muted-foreground text-sm">Nura fills these into drafts on this device. They are the same on all your devices.</p>
  </div>
  {#if details}
    <form class="grid gap-3" onsubmit={saveAgent}>
      <div class="two">
        <div class="grid gap-1.5"><Label for="{uid}-name">Your name</Label><Input id="{uid}-name" autocomplete="name" bind:value={agent.name} /></div>
        <div class="grid gap-1.5"><Label for="{uid}-phone">Phone</Label><Input id="{uid}-phone" type="tel" autocomplete="tel" bind:value={agent.phone} /></div>
        <div class="grid gap-1.5"><Label for="{uid}-email">Email</Label><Input id="{uid}-email" type="email" autocomplete="email" bind:value={agent.email} /></div>
        <div class="grid gap-1.5"><Label for="{uid}-site">Website</Label><Input id="{uid}-site" type="url" autocomplete="url" bind:value={agent.website} /></div>
      </div>
      <div><Button type="submit" variant="secondary">Save details</Button></div>
    </form>

    <div class="grid gap-2">
      <h3 class="font-bold">TPMO counts by county</h3>
      <p class="text-muted-foreground text-sm">How many organizations you represent in each county, and how many plans they offer there. Emails and marketing letters get the TPMO disclaimer when you represent more than one.</p>
      {#if details.counts.length}
        <ul class="counts">
          {#each details.counts as c (c.county_fips)}
            <li class="flex items-center gap-2">
              <span class="flex-1"><b>{c.county}</b> <span class="text-muted-foreground">{countLine(c)}</span></span>
              <Button size="sm" variant="ghost" onclick={() => run("ai_tpmo_remove", { countyFips: c.county_fips }, `${c.county} is removed.`)}>Remove</Button>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="text-sm">No counties yet.</p>
      {/if}
      <form class="grid gap-3" onsubmit={saveCount}>
        <div class="two">
          <div class="grid gap-1.5">
            <Label for="{uid}-state">State</Label>
            <Pick id="{uid}-state" value={state_} disabled={!states.data} options={[["", "Choose"], ...(states.data ?? []).map((s) => [s.fips, s.name] as const)]} onchange={(v) => { state_ = v; county = ""; }} />
          </div>
          <div class="grid gap-1.5">
            <Label for="{uid}-county">County</Label>
            <Pick id="{uid}-county" bind:value={county} disabled={!state_} options={[["", "Choose"], ...countyOptions]} />
          </div>
          <div class="grid gap-1.5"><Label for="{uid}-orgs">Organizations you represent</Label><Input id="{uid}-orgs" inputmode="numeric" pattern="[0-9]*" bind:value={organizations} /></div>
          <div class="grid gap-1.5"><Label for="{uid}-plans">Plans they offer</Label><Input id="{uid}-plans" inputmode="numeric" pattern="[0-9]*" bind:value={plans} /></div>
        </div>
        <div class="flex items-center gap-2"><Checkbox id="{uid}-all" bind:checked={all} /><Label for="{uid}-all">I represent every organization</Label></div>
        <div><Button type="submit" variant="secondary" disabled={!countOk(county, organizations, plans)}>Save county</Button></div>
      </form>
    </div>
  {/if}
  {#if note}<p class="note" role="status">{note}</p>{/if}
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
</section>

<style>
  .counts { display: grid; gap: 4px; padding: 6px 12px; border-radius: var(--pebble-2); background: var(--section-soft); }
  @media (pointer: coarse) { .counts li { min-height: 44px; } }
</style>
