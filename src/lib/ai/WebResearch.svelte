<script lang="ts">
  // Settings › Web research (spec §8.3, §10.6). Off until the user agrees that Exa sees the words of each search they
  // confirm. Each search still waits for its own dialog.
  import Ask from "$lib/app/Ask.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { here } from "$lib/app/device";
  import { Label } from "$lib/components/ui/label";
  import { Switch } from "$lib/components/ui/switch";
  import type { ResearchStatus } from "./research";

  const uid = $props.id();
  let status = $state.raw<ResearchStatus>();
  let asking = $state(false);
  let problem = $state("");

  void call<ResearchStatus>("web_research_status").then((s) => (status = s)).catch((error) => (problem = explain(asError(error))));

  async function set(on: boolean) {
    problem = "";
    try {
      status = await call<ResearchStatus>("web_research_turn", { on });
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  function turn(on: boolean) {
    if (on) asking = true;
    else void set(false);
  }
</script>

<div class="flex items-start gap-3">
  <div class="flex-1">
    <Label for="{uid}-web">Web research</Label>
    <p class="text-muted-foreground text-sm">Nura can offer to search government and carrier websites. You confirm each search first. Off until you turn it on, on {here}.</p>
  </div>
  <Switch id="{uid}-web" checked={status?.on ?? false} disabled={!status} onCheckedChange={turn} />
</div>
{#if problem}<p class="note bad" role="alert">{problem}</p>{/if}

<Ask bind:open={asking} title="Turn on web research?" action="Turn on" onconfirm={() => set(true)}>
  <div class="grid gap-2 text-sm">
    <p>When Nura offers a web search, you see the topic, place, carrier and year first, and can change them. Nothing is searched until you press Search.</p>
    <p>Nura sends only those words to OpenRouter, which passes them to <b>Exa</b>, the search engine. Exa sees these words and keeps them under its own retention policy. No client names or book figures are sent.</p>
    <p>Results come only from government sites, the major Medicare Advantage carriers' sites, and the insurance departments of the states you add under Market news. You can turn this off at any time.</p>
  </div>
</Ask>
