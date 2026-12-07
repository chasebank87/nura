<script lang="ts">
  // The web research dialog (spec §8.3). Nura proposed a topic and a public scope; the user can change each field with a
  // picker, then Search or Cancel. Search sends only these words, in a request of its own. Cancel sends nothing.
  import { untrack } from "svelte";
  import { asError, call, explain } from "$lib/app/call";
  import Pick from "$lib/app/Pick.svelte";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Label } from "$lib/components/ui/label";
  import { counties, type State } from "$lib/customers/api";
  import type { Pending } from "./action";
  import { CARRIERS, EXA_SEES, ONLY_SOURCES, TOPICS, picked, named, question, scopeOf, years, type Picked } from "./research";

  let { conversation, pending, onanswered }: { conversation: string; pending: Pending; onanswered: (turn: string | null) => void } = $props();
  const uid = $props.id();

  // The dialog opens once per proposal, so the model's scope is only where the pickers start.
  let scope = $state<Picked>(untrack(() => picked(pending.args)));
  let states = $state.raw<State[]>([]);
  let busy = $state(false);
  let problem = $state("");

  void counties().then((all) => (states = all)).catch((error) => (problem = explain(asError(error))));

  const chosen = $derived(states.find((s) => s.abbr === scope.state));
  const countyName = $derived(chosen?.counties.find(([fips]) => fips === scope.county)?.[1] ?? "");
  const place = $derived(chosen ? (countyName ? `${countyName}, ${chosen.name}` : chosen.name) : "");
  // Search sends only words the question shows: a state or county waits until its name has loaded.
  const shown = $derived(named(scope, chosen?.name ?? "", countyName));
  const yearList = $derived([...new Set([...years(), ...(scope.year ? [scope.year] : [])])].sort());

  function pickState(abbr: string) {
    scope.state = abbr;
    // A county stays only inside its state.
    if (!abbr || !scope.county.startsWith(states.find((s) => s.abbr === abbr)?.fips ?? "--")) scope.county = "";
  }

  async function answer(search: boolean) {
    if (busy || (search && !shown)) return;
    busy = true;
    problem = "";
    try {
      const turn = search
        ? await call<string>("ai_research", { conversation, scope: scopeOf($state.snapshot(scope)), epoch: pending.epoch })
        : await call<string | null>("ai_confirm", { conversation, confirmed: false, epoch: pending.epoch });
      onanswered(turn);
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }
</script>

<Dialog.Root bind:open={() => true, (open) => { if (!open) void answer(false); }}>
  <Dialog.Content class="sm:max-w-lg" aria-describedby="{uid}-question">
    <Dialog.Header>
      <Dialog.Title>Search the web</Dialog.Title>
      <Dialog.Description id="{uid}-question">{question(scope, place)} {EXA_SEES}</Dialog.Description>
    </Dialog.Header>
    <div class="fields">
      <div class="field">
        <Label for="{uid}-topic">Topic</Label>
        <Pick id="{uid}-topic" bind:value={scope.topic} options={TOPICS.map(([id, words]) => [id, words[0].toUpperCase() + words.slice(1)] as const)} />
      </div>
      <div class="field">
        <Label for="{uid}-state">State</Label>
        <Pick id="{uid}-state" value={scope.state} onchange={pickState} options={[["", "Any state"], ...states.map((s) => [s.abbr, s.name] as const)]} />
      </div>
      <div class="field">
        <Label for="{uid}-county">County</Label>
        <Pick id="{uid}-county" bind:value={scope.county} disabled={!chosen} options={[["", "Any county"], ...(chosen?.counties ?? []).map(([fips, name]) => [fips, name] as const)]} />
      </div>
      <div class="field">
        <Label for="{uid}-carrier">Carrier</Label>
        <Pick id="{uid}-carrier" bind:value={scope.carrier} options={[["", "Any carrier"], ...CARRIERS]} />
      </div>
      <div class="field">
        <Label for="{uid}-year">Year</Label>
        <Pick id="{uid}-year" bind:value={scope.year} options={[["", "Any year"], ...yearList.map((y) => [y, y] as const)]} />
      </div>
    </div>
    <p class="text-muted-foreground text-xs">{ONLY_SOURCES}</p>
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
    <Dialog.Footer>
      <Button variant="secondary" disabled={busy} onclick={() => answer(false)}>Cancel</Button>
      <Button disabled={busy || !shown} onclick={() => answer(true)}>{busy ? "Searching" : "Search"}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<style>
  .fields { display: grid; gap: 10px; padding: 12px 14px; border-radius: var(--pebble-2); background: var(--section-soft); }
  .field { display: grid; grid-template-columns: 6rem minmax(0, 1fr); align-items: center; gap: 10px; }
  @media (max-width: 420px) { .field { grid-template-columns: 1fr; gap: 4px; } }
</style>
