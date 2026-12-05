<script lang="ts">
  import { untrack } from "svelte";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, money, plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { linking, type LinkCandidate, type LinkGroup } from "$lib/plans/api";

  const uid = $props.id();
  const all = new Loaded(linking.groups);
  // The open group is kept by its key, so a reload or an undo never moves the user to another group.
  let current = $state("");
  let skipped = $state<string[]>([]);
  let found = $state.raw<{ key: string; text: string; rows: LinkCandidate[] }>();
  let busy = $state(false);

  const groups = $derived(all.data ?? []);
  const open = $derived(groups.filter((g) => !skipped.includes(g.key)));
  // Opened from one policy: its group opens, with only that policy checked.
  const only = page.url.searchParams.get("policy");
  const holds = (g: LinkGroup) => !!only && g.policies.some((p) => p.id === only);
  const group = $derived<LinkGroup | undefined>(open.find((g) => g.key === current) ?? open.find(holds) ?? open[0]);
  const key = $derived(group?.key ?? "");
  const total = $derived(groups.reduce((n, g) => n + g.policies.length, 0));
  const keyOf = (c: LinkCandidate) => c.plan_id ?? `cms:${c.cms?.join("-")}`;
  // A new group starts with every policy in it, and with its best plan chosen when that plan fits the product.
  // The user can change both. They reset only when another group opens.
  let chosen = $derived.by(() => {
    void key;
    const best = untrack(() => group?.candidates[0]);
    return best && best.score > 0 ? keyOf(best) : "";
  });
  let left = $derived.by<string[]>(() => {
    void key;
    const g = untrack(() => group);
    return g && holds(g) ? g.policies.filter((p) => p.id !== only).map((p) => p.id) : [];
  });
  let text = $derived.by(() => (void key, ""));
  const wanted = $derived(text.trim());
  const answer = $derived(found && found.key === key && found.text === wanted ? found.rows : undefined);
  const searching = $derived(wanted.length >= 2 && !answer);
  const shown = $derived(wanted.length >= 2 ? (answer ?? []) : (group?.candidates ?? []));
  const plan = $derived([...(group?.candidates ?? []), ...(answer ?? [])].find((c) => keyOf(c) === chosen));
  const picked = $derived(group ? group.policies.filter((p) => !left.includes(p.id)) : []);

  $effect(() => {
    const words = wanted;
    const g = group;
    if (words.length < 2 || !g) return;
    const timer = setTimeout(async () => {
      const rows = await linking.search(g.year, words, g.policies.map((p) => p.id)).catch(() => []);
      found = { key: g.key, text: words, rows };
    }, 150);
    return () => clearTimeout(timer);
  });

  function where(c: LinkCandidate, g: LinkGroup): string {
    if (g.with_county === 0) return "";
    return `Sold in ${c.sold_in} of ${g.with_county} ${g.with_county === 1 ? "customer's county" : "customers' counties"}`;
  }
  const amounts = (c: LinkCandidate) =>
    c.plan_id === null ? "Commission and residual unknown until you add them to the plan" : c.commission === null && c.residual === null ? "Commission and residual unknown" : `${money(c.commission)} commission, ${money(c.residual)} monthly residual`;

  async function link() {
    const g = group;
    const c = plan;
    if (!g || !c || picked.length === 0) return;
    busy = true;
    const cms = c.cms && c.year !== null ? ([c.year, ...c.cms] as [number, string, string, string]) : null;
    const done = await act(() => linking.link([{ policies: picked.map((p) => p.id), plan_id: c.plan_id, cms }]), `${plural(picked.length, "policy", "policies")} linked to ${c.name}`);
    busy = false;
    if (done && only && picked.some((p) => p.id === only)) return void (await goto(`/policies/${only}`));
    if (done) await all.reload();
  }

  function skip() {
    if (!group) return;
    const next = open[open.indexOf(group) + 1]?.key ?? "";
    skipped = [...skipped, group.key];
    current = next;
  }
  const statusName = (s: string) => s[0].toUpperCase() + s.slice(1);
</script>

<Hero title="Link policies to plans" detail={all.data ? (total ? `${plural(total, "policy has", "policies have")} no plan from your catalog yet.` : "") : ""} mood="think" prop="box">
  {#snippet actions()}<Button variant="secondary" href="/plans/cms">Add from CMS data</Button>{#if only}<Button variant="secondary" href="/policies/{only}">Back to the policy</Button>{:else}<Button variant="secondary" href="/policies">Back to policies</Button>{/if}{/snippet}
</Hero>
<Section from={all}>
  {#snippet children(rows)}
    {#if rows.length === 0}
      <section class="card"><Empty mood="joy" prop="box" title="Every policy has a plan" detail="Policies from a printout show up here until they're linked."><Button href="/policies">Back to policies</Button></Empty></section>
    {:else if !group}
      <section class="card"><Empty mood="happy" title="You skipped the rest" detail="They stay here for later."><Button onclick={() => { skipped = []; current = ""; }}>Show them again</Button></Empty></section>
    {:else}
      <nav class="flex flex-wrap gap-1.5" aria-label="Groups">
        {#each open as g (g.key)}<button type="button" class="pill" aria-pressed={g.key === group.key} onclick={() => (current = g.key)}>{g.product || "No product"} <span class="text-muted-foreground">{g.policies.length}</span></button>{/each}
      </nav>
      <section class="card grid gap-4" aria-labelledby="{uid}-group">
        <div>
          <p class="text-muted-foreground text-sm">Group {open.indexOf(group) + 1} of {open.length}</p>
          <h2 id="{uid}-group" class="break-words">{group.carrier || "No carrier"}, {group.product || "no product"}</h2>
          <div class="mt-1 flex flex-wrap gap-1.5"><Chip tone="info">{plural(group.policies.length, "policy", "policies")}</Chip><Chip tone="plain">{group.plan_type || "No plan type"}</Chip><Chip tone="plain">{group.year ?? "Year unknown"}</Chip></div>
        </div>

        <fieldset class="grid gap-2">
          <legend class="mb-1 font-semibold">Which plan is it?</legend>
          <Input type="search" placeholder="Find another plan by name, carrier or CMS ID" aria-label="Find another plan" bind:value={text} />
          {#if group.with_county === 0}<p class="text-muted-foreground text-sm">None of these customers has a county, so Nura can't check where a plan is sold. Linked policies are marked so you can check them later.</p>{/if}
          {#if searching}<p class="text-muted-foreground text-sm" role="status">Searching</p>
          {:else if shown.length === 0}
            <p class="note">{wanted.length >= 2 ? "No plan has those words." : "No plan of this carrier and type was found."} <a class="underline" href="/plans/cms">Add plans from CMS data</a> or <a class="underline" href="/plans/new">add a plan</a>, then come back.</p>
          {/if}
          <ul class="grid gap-2">
            {#each shown as c (keyOf(c))}
              <li>
                <label class="choice">
                  <input type="radio" name="{uid}-plan" value={keyOf(c)} bind:group={chosen} />
                  <span class="min-w-0 flex-1">
                    <b class="break-words">{c.name}</b>
                    <span class="text-muted-foreground block text-sm">{c.carrier}, {c.plan_type || "type unknown"}, {c.year ?? "any year"}{c.cms ? `, ${c.cms.join("-")}` : ""}</span>
                    <span class="text-muted-foreground block text-sm">{amounts(c)}</span>
                    {#if where(c, group)}<span class="text-muted-foreground block text-sm">{where(c, group)}</span>{/if}
                  </span>
                  <Chip tone={c.plan_id ? "good" : "plain"}>{c.plan_id ? "In your plans" : "CMS data, added when linked"}</Chip>
                </label>
              </li>
            {/each}
          </ul>
        </fieldset>

        <details>
          <summary class="cursor-pointer font-semibold">Policies to link: {picked.length} of {group.policies.length}</summary>
          <p class="text-muted-foreground mt-2 text-sm">Uncheck a policy that has another plan. It stays here, so you can link it next.</p>
          <ul class="mt-2 grid max-h-80 gap-1 overflow-auto">
            {#each group.policies as p (p.id)}
              <li><label class="flex items-center gap-2"><input type="checkbox" checked={!left.includes(p.id)} onchange={(e) => (left = e.currentTarget.checked ? left.filter((id) => id !== p.id) : [...left, p.id])} /><span class="flex-1"><a class="font-semibold underline" href="/customers/{p.customer_id}">{p.customer}</a> <span class="text-muted-foreground text-sm">{statusName(p.status)}, starts {day(p.effective_date)}</span></span></label></li>
            {/each}
          </ul>
        </details>

        <div class="flex flex-wrap items-center gap-2">
          <Button disabled={busy || !plan || picked.length === 0} onclick={link}>{busy ? "Linking" : `Link ${plural(picked.length, "policy", "policies")}`}</Button>
          <Button variant="secondary" onclick={skip}>Skip for now</Button>
          {#if !plan}<span class="text-muted-foreground text-sm">No plan is a clear fit, so choose one or search.</span>
          {:else}<span class="text-muted-foreground text-sm">Each policy takes the plan's name, carrier, type and year, and its amounts where the policy has none. You can undo this.</span>{/if}
        </div>
      </section>
    {/if}
  {/snippet}
</Section>

<style>
  .choice { display: flex; align-items: flex-start; gap: 0.75rem; padding: 0.75rem; border-radius: 1rem; border: 1px solid var(--border); cursor: pointer; }
  .choice:has(input:checked) { border-color: var(--primary); background: color-mix(in oklab, var(--primary) 8%, transparent); }
  .choice input { flex: none; width: 1.1rem; height: 1.1rem; margin-top: 0.2rem; accent-color: var(--primary); }
</style>
