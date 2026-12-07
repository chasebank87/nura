<script lang="ts">
  // A plan comparison card (spec §7.6). Rust ranks the plans on this device and writes every line here; the model only
  // knows that the card was shown. The buttons send nothing to Nura: a new conversation for public plan data, Quick Log
  // with template notes, and a draft around the plans' CMS figures.
  import QuickLog from "$lib/activities/QuickLog.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Switch } from "$lib/components/ui/switch";
  import { panel } from "./chat.svelte";
  import { ASK_NEW, DRAFT, LOW_PERFORMING, NOT_SENT, PICK, SNP_SWITCH, assessed, criteriaLine, figureLine, followUp, hiddenLine, quickLog, saveLabel, type Card } from "./comparison";
  import Drafts from "./Drafts.svelte";
  import SourceChip from "./SourceChip.svelte";

  let { id }: { id: string } = $props();
  const uid = $props.id();

  let card = $state.raw<Card | null>(null);
  let problem = $state("");
  let busy = $state(false);
  let county = $state("");
  let checked = $state.raw<Set<string>>(new Set());
  let logging = $state(false);
  let drafting = $state(false);

  $effect(() => void load(id));

  async function load(asked: string) {
    problem = "";
    try {
      const got = await call<Card>("ai_comparison_card", { id: asked });
      if (asked === id) card = got;
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function run(work: () => Promise<Card>) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      card = await work();
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  const pick = () => run(() => call<Card>("ai_comparison_county", { id, countyFips: county }));
  const snp = (on: boolean) => run(() => call<Card>("ai_comparison_snp", { id, on }));

  /** A new conversation for public plan data. Nothing from this card goes into it. */
  async function askNew() {
    try {
      panel.pick(await call<string>("ai_comparison_public"));
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  function tick(topic: string, on: boolean) {
    const next = new Set(checked);
    if (on) next.add(topic);
    else next.delete(topic);
    checked = next;
  }

  const log = $derived(card ? quickLog(card) : null);
  const draft = $derived(card ? followUp(card) : null);
</script>

<section class="card" aria-labelledby="{uid}-title" aria-busy={!card && !problem}>
  {#if !card}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{:else}<p class="text-muted-foreground text-sm" role="status">Loading</p>{/if}
  {:else}
    {@const c = card}
    <h3 id="{uid}-title" class="font-bold">{c.state === "ranked" ? c.header : `Plans for ${c.person || "the client"}, ${c.year}`}</h3>
    {#if c.state === "ranked"}
      <p class="text-muted-foreground text-xs">{c.year} · {criteriaLine(c)}{#if c.current} · Now on {c.current}{/if}</p>
    {/if}
    {#if c.message}<p class="note" role="status">{c.message}</p>{/if}

    {#if c.state === "pick_county"}
      <div class="flex flex-wrap items-end gap-2">
        <label class="grid gap-1 text-sm">
          <span class="font-semibold">County</span>
          <select class="pick" bind:value={county}>
            <option value="" disabled>Pick a county</option>
            {#each c.counties as o (o.fips)}<option value={o.fips}>{o.name}</option>{/each}
          </select>
        </label>
        <Button size="sm" disabled={busy || !county} onclick={pick}>{PICK}</Button>
      </div>
    {/if}

    {#if c.state === "ranked" || c.state === "no_plans"}
      <label class="snp">
        <Switch checked={c.include_snp} disabled={busy} onCheckedChange={(on) => snp(on)} />
        <span>{SNP_SWITCH}</span>
        {#if !c.include_snp && c.hidden_snp}<span class="text-muted-foreground text-xs">{hiddenLine(c.hidden_snp)}</span>{/if}
      </label>
    {/if}

    {#if c.plans.length}
      <ol class="plans">
        {#each c.plans as p, i (p.id)}
          <li class="plan p{(i % 4) + 1}">
            <div class="flex flex-wrap items-baseline gap-x-2">
              <span class="font-bold">{i + 1}. {p.name} ({p.plan_type})</span>
              <span class="text-muted-foreground text-sm">{p.carrier} · {p.id}</span>
              {#if p.low_performing}<span class="flag">{LOW_PERFORMING}</span>{/if}
            </div>
            <dl class="figures">
              {#each p.figures as f (f.key)}
                <div class="figure"><dt class="text-muted-foreground">{f.label}</dt><dd>{f.text} <SourceChip conversation={c.conversation} handle={f.source} year={f.year} /></dd></div>
              {/each}
            </dl>
            {#if p.reasons.length}
              <ul class="reasons">
                {#each p.reasons as r, j (j)}
                  <li>{r.text}{#each r.sources as s (s)} <SourceChip conversation={c.conversation} handle={s} year={r.year} />{/each}</li>
                {/each}
              </ul>
            {/if}
            {#if p.change.length}<p class="text-muted-foreground text-sm">{p.change.join(". ")}.</p>{/if}
          </li>
        {/each}
      </ol>
    {/if}

    {#if c.state !== "unavailable"}
      <p class="text-sm">{c.health}</p>
      <p class="text-muted-foreground text-xs break-all select-all">{c.health_link}</p>
      <section class="strip" aria-labelledby="{uid}-strip">
        <h4 id="{uid}-strip" class="font-bold">{c.strip.preparation}</h4>
        <p class={{ bad: !c.strip.soa_on_file }}>{c.strip.soa}</p>
        <fieldset class="grid gap-1">
          <legend class="text-sm font-semibold">Needs assessment</legend>
          <div class="topics">
            {#each c.strip.checklist as topic (topic)}
              <label class="topic"><Checkbox checked={checked.has(topic)} onCheckedChange={(on) => tick(topic, on === true)} />{topic}</label>
            {/each}
          </div>
          {#if !assessed(checked)}<p class="text-muted-foreground text-xs">{c.strip.checklist_note}</p>{/if}
        </fieldset>
        <p class="text-sm">{c.strip.not_advice}</p>
      </section>
      <div class="flex flex-wrap gap-2">
        <Button variant="secondary" onclick={askNew}>{ASK_NEW}</Button>
        <Button variant="secondary" disabled={!log} onclick={() => (logging = true)}>{saveLabel(c.person)}</Button>
        <Button variant="secondary" disabled={!draft} onclick={() => (drafting = true)}>{DRAFT}</Button>
      </div>
      <p class="text-muted-foreground text-xs">{NOT_SENT}</p>
    {/if}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  {/if}
</section>

{#if logging && log}
  <QuickLog to={log.to} given={log.given} onclose={() => (logging = false)} />
{/if}

<Dialog.Root bind:open={drafting}>
  <Dialog.Content class="drafts sm:max-w-2xl">
    <Dialog.Header>
      <Dialog.Title>{DRAFT}</Dialog.Title>
      <Dialog.Description>The plans' CMS figures, filled in and checked on this device.</Dialog.Description>
    </Dialog.Header>
    {#if drafting && draft}<Drafts request={draft} />{/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  :global([data-slot="dialog-content"].drafts) { max-height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 2rem); overflow: auto; }
  .card { display: grid; gap: 10px; padding: 12px 14px; border-radius: var(--pebble-2); background: var(--card); }
  .pick { min-height: 40px; padding: 0 10px; border-radius: var(--pebble-1); background: var(--section-soft); }
  .snp { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; font-weight: 600; }
  .plans { display: grid; gap: 8px; }
  .plan { display: grid; gap: 6px; padding: 10px 12px; background: var(--section-soft); }
  .p1 { border-radius: var(--pebble-1); } .p2 { border-radius: var(--pebble-2); } .p3 { border-radius: var(--pebble-3); } .p4 { border-radius: var(--pebble-4); }
  .figures { display: grid; grid-template-columns: repeat(auto-fill, minmax(11rem, 1fr)); gap: 4px 12px; font-size: 14px; }
  .figure { display: grid; }
  .reasons { display: grid; gap: 2px; padding-left: 18px; list-style: disc; font-size: 14px; }
  .flag { padding: 0 8px; border-radius: var(--pebble-3); outline: 2px solid var(--section); font-size: 12px; font-weight: 700; }
  .strip { display: grid; gap: 8px; padding: 12px 14px; border-radius: var(--pebble-3); outline: 2px solid var(--section); }
  .topics { display: flex; flex-wrap: wrap; gap: 6px 14px; }
  .topic { display: inline-flex; align-items: center; gap: 6px; min-height: 32px; font-size: 14px; }
  .bad { font-weight: 700; }
  @media (pointer: coarse) { .topic, .pick { min-height: 44px; } }
</style>
