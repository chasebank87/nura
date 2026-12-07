<script lang="ts">
  // Settings › Market news (spec §8.2, §10.6). Off until the user agrees to the hosts in the consent dialog.
  // States the user adds bring their insurance department's domain to web research (ticket 19).
  import Ask from "$lib/app/Ask.svelte";
  import { asError, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { here } from "$lib/app/device";
  import Pick from "$lib/app/Pick.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Label } from "$lib/components/ui/label";
  import { Switch } from "$lib/components/ui/switch";
  import { counties, type State } from "$lib/customers/api";
  import { ASKS, news, staleText, type NewsStatus } from "$lib/ai/news";

  const uid = $props.id();
  let status = $state.raw<NewsStatus>();
  let asking = $state(false);
  let problem = $state("");
  let note = $state("");
  let adding = $state("");
  let states = $state.raw<State[]>([]);

  async function load() {
    try {
      status = await news.status();
    } catch (error) {
      problem = explain(asError(error));
    }
  }
  void load();
  void counties().then((all) => (states = all)).catch(() => {});

  const nameOf = (abbr: string) => states.find((s) => s.abbr === abbr)?.name ?? abbr;
  const stale = $derived((status?.feeds ?? []).map(staleText).filter((t): t is string => t !== null));

  async function turn(on: boolean) {
    if (on) return void (asking = true);
    problem = "";
    try {
      status = await news.turn(false);
      note = "Market news is off. Nura won't check the feeds on " + here + ".";
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function agree() {
    problem = "";
    try {
      status = await news.turn(true);
      note = "";
      void news.check().then(load).catch(() => {});
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  async function keep(list: string[]) {
    problem = "";
    try {
      status = await news.states(list);
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  async function add() {
    if (!status || !adding || status.states.includes(adding)) return;
    if (await keep([...status.states, adding])) adding = "";
  }
</script>

<section class="card grid gap-3" aria-labelledby="{uid}-news">
  <div class="flex items-start gap-3">
    <div class="flex-1">
      <h2 id="{uid}-news">Market news</h2>
      <p class="text-muted-foreground text-sm">CMS news, Federal Register rules and CMS market files, matched to your counties on {here}. It's off until you turn it on, on each device.</p>
    </div>
    <Switch aria-label="Market news on {here}" checked={status?.on ?? false} disabled={!status} onCheckedChange={turn} />
  </div>
  {#if note}<p class="note" role="status">{note}</p>{/if}
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  {#if status?.on && stale.length > 0}
    <ul class="grid gap-1 text-sm" aria-label="Feeds Nura couldn't check">
      {#each stale as line (line)}<li class="note">{line}</li>{/each}
    </ul>
  {/if}
  {#if status}
    {@const s = status}
    <div class="grid gap-2">
      <Label for="{uid}-state">States for web research</Label>
      <p class="text-muted-foreground text-sm">Each state you add lets web research cite its insurance department.</p>
      {#if s.states.length > 0}
        <ul class="flex flex-wrap gap-2" aria-label="States you added">
          {#each s.states as abbr (abbr)}
            <li class="flex items-center gap-1"><Chip>{nameOf(abbr)}</Chip><Button variant="ghost" size="sm" aria-label="Remove {nameOf(abbr)}" onclick={() => keep(s.states.filter((x) => x !== abbr))}>Remove</Button></li>
          {/each}
        </ul>
      {/if}
      <div class="flex flex-wrap items-end gap-2">
        <Pick id="{uid}-state" bind:value={adding} options={[["", "Choose a state"], ...states.filter((st) => !s.states.includes(st.abbr)).map((st) => [st.abbr, st.name] as const)]} />
        <Button variant="secondary" disabled={!adding} onclick={add}>Add state</Button>
      </div>
    </div>
  {/if}
</section>

<Ask bind:open={asking} title="Turn on Market news?" action="Turn on" onconfirm={agree}>
  <div class="grid gap-2 text-sm">
    <p>Nura will connect only to <b>{status?.hosts[0] ?? "www.cms.gov"}</b> and <b>{status?.hosts[1] ?? "www.federalregister.gov"}</b> over HTTPS, and ask for:</p>
    <ul class="list-disc pl-5">{#each ASKS as item (item)}<li>{item}</li>{/each}</ul>
    <p>The requests hold no customer data: no names, ZIP codes, counties or plan choices. They are the same for every Nura user. Nura checks the feeds at most every 6 hours after you unlock, and the CMS files when a new release is due. You can turn it off at any time.</p>
  </div>
</Ask>
