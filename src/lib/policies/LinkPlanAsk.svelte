<script lang="ts">
  import { untrack } from "svelte";
  import Ask from "$lib/app/Ask.svelte";
  import { act, asError, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { money, plural, todayText } from "$lib/app/format";
  import { Input } from "$lib/components/ui/input";
  import { cmsId, isRetired, linking, plans, type Plan } from "$lib/plans/api";
  import type { ListedPolicy } from "./api";

  // Links the policies picked on the list to one catalog plan. Only those without a plan: changing a plan goes
  // through the policy's own form, which works the amounts out again.
  let { open = $bindable(), policies, ondone }: { open: boolean; policies: ListedPolicy[]; ondone?: () => void } = $props();
  const uid = $props.id();
  const MOST = 60;

  const unlinked = $derived(policies.filter((p) => p.plan_id === null));
  const linked = $derived(policies.length - unlinked.length);
  let catalog = $state.raw<Plan[]>();
  let problem = $state("");
  let text = $state("");
  let chosen = $state("");
  // Plans change elsewhere, so each opening reads them again and starts over. Only the newest answer counts.
  let asked = 0;
  $effect(() => {
    if (!open || !unlinked.length) return;
    untrack(() => {
      [text, chosen, problem, catalog] = ["", "", "", undefined];
      const n = ++asked;
      plans.list().then((found) => n === asked && (catalog = found), (error) => n === asked && (problem = explain(asError(error))));
    });
  });

  const today = todayText();
  // Printouts say "HUMANA" where the catalog says "Humana Insurance Company".
  const word = (carrier: string) => carrier.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  const fits = (plan: Plan) => unlinked.filter((p) => word(p.carrier) === word(plan.carrier) && p.plan_type.toLowerCase() === plan.type_name.toLowerCase() && (p.plan_year === null || p.plan_year === plan.plan_year)).length;
  const words = $derived(text.toLowerCase().split(/\s+/).filter(Boolean));
  // Retired plans stay out of the way until a search asks for them.
  const matching = $derived((catalog ?? [])
    .filter((p) => (words.length ? words.every((w) => `${p.name} ${p.carrier} ${p.type_name} ${p.plan_year ?? ""} ${cmsId(p) ?? ""}`.toLowerCase().includes(w)) : !isRetired(p, today)))
    .map((plan) => ({ plan, fit: fits(plan) }))
    .sort((a, b) => b.fit - a.fit || (b.plan.plan_year ?? 0) - (a.plan.plan_year ?? 0) || a.plan.name.localeCompare(b.plan.name)));
  const shown = $derived(matching.slice(0, MOST));
  const retired = $derived(words.length ? 0 : (catalog ?? []).filter((p) => isRetired(p, today)).length);
  const plan = $derived(catalog?.find((p) => p.id === chosen));
  const amounts = (p: Plan) => (p.default_commission === null && p.default_residual === null ? "No commission or residual" : `${money(p.default_commission)} commission, ${money(p.default_residual)} monthly residual`);

  async function link() {
    if (!plan || !unlinked.length) return false;
    const ids = unlinked.map((p) => p.id);
    const done = await act(() => linking.link([{ policies: ids, plan_id: plan.id, cms: null, county: null }]), `${plural(ids.length, "policy", "policies")} linked to ${plan.name}`);
    if (!done) return false;
    ondone?.();
  }
</script>

{#if unlinked.length}
  <Ask bind:open title="Link {plural(unlinked.length, 'policy', 'policies')} to a plan" detail="Each policy takes the plan's name, carrier, type and year. Commission and residual come from the plan only where the policy has none." action="Link" disabled={!plan} onconfirm={link}>
    {#if linked}<p class="note">{plural(linked, "other selected policy", "other selected policies")} already {linked === 1 ? "has a plan and stays as it is" : "have a plan and stay as they are"}. To change a plan, edit the policy.</p>{/if}
    <fieldset class="grid min-w-0 gap-2">
      <legend class="mb-1 font-semibold">Which plan?</legend>
      <Input id="{uid}-find" type="search" placeholder="Find a plan by name, carrier, year or CMS ID" aria-label="Find a plan" autocomplete="off" bind:value={text} />
      {#if problem}<p class="text-destructive" role="alert">{problem}</p>
      {:else if !catalog}<p class="text-muted-foreground text-sm" role="status">Loading plans</p>
      {:else}
        <p class="text-muted-foreground text-sm" role="status">{#if !matching.length}{words.length ? "No plan has those words." : "Your catalog has no plans yet."}{:else if matching.length > MOST}Showing {MOST} of {matching.length.toLocaleString()} plans. Search to find others.{:else}{plural(matching.length, "plan")}. Plans with the same carrier, type and year come first.{/if}{#if retired} Retired plans show when you search.{/if}</p>
        {#if matching.length}
          <ul class="plans grid gap-2 overflow-y-auto overscroll-contain">
            {#each shown as { plan: p, fit } (p.id)}
              <li>
                <label class="choice">
                  <input type="radio" name="{uid}-plan" value={p.id} bind:group={chosen} />
                  <span class="min-w-0 flex-1">
                    <b class="break-words">{p.name}</b>
                    <span class="text-muted-foreground block text-sm">{p.carrier}, {p.type_name}, {p.plan_year ?? "no year"}</span>
                    <span class="text-muted-foreground block text-sm">{amounts(p)}</span>
                  </span>
                  {#if isRetired(p, today)}<Chip tone="warn">Retired</Chip>
                  {:else if fit}<Chip tone="good">{fit === unlinked.length ? "Matches" : `Matches ${fit} of ${unlinked.length}`}</Chip>{/if}
                </label>
              </li>
            {/each}
          </ul>
        {/if}
      {/if}
    </fieldset>
  </Ask>
{:else}
  <Ask bind:open title="Nothing to link" detail="{policies.length === 1 ? 'The selected policy already has a plan' : `All ${policies.length.toLocaleString()} selected policies already have a plan`}. To change a plan, edit the policy." action="OK" onconfirm={() => {}} />
{/if}

<style>
  /* The list scrolls inside the dialog, so the buttons stay in reach on a phone. */
  .plans { max-height: min(20rem, 42dvh); padding-right: 2px; }
  .choice { display: flex; align-items: flex-start; gap: 0.75rem; padding: 0.75rem; border-radius: 1rem; border: 1px solid var(--border); cursor: pointer; }
  .choice:has(input:checked) { border-color: var(--primary); background: color-mix(in oklab, var(--primary) 8%, transparent); }
  .choice input { flex: none; margin-top: 0.1rem; }
</style>
