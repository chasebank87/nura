<script lang="ts">
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { explainScan, scan, type Status, type Unread } from "./api";
  import { Pictures } from "./pictures.svelte";
  import Strip from "./Strip.svelte";
  // Printed lines that the reader saw nothing on. Each one needs a decision.
  let { status, list, ondone, onclose }: { status: Status; list: Unread[]; ondone: (typed: boolean) => Promise<unknown>; onclose: () => void } = $props();

  const pictures = new Pictures(6);
  let busy = $state(false);
  let problem = $state("");
  const open = $derived(list.filter((l) => !l.decision).length);
  const pageOf = (l: Unread) => status.pages.find((p) => p.id === l.spot.page);
  $effect(() => { for (const l of list.slice(0, 60)) { const p = pageOf(l); if (p) void pictures.want(p); } });

  async function decide(line: Unread, decision: Unread["decision"]) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      await scan.decideLine(line.id, decision);
      await ondone(decision === "typed");
    } catch (error) {
      problem = explainScan(error);
    } finally {
      busy = false;
    }
  }
  async function none() {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      for (const line of list.filter((l) => !l.decision)) await scan.decideLine(line.id, "dismissed");
    } catch (error) {
      problem = explainScan(error);
    } finally {
      busy = false;
    }
    await ondone(false);
  }
</script>

<section class="card grid gap-3" aria-label="Lines that were not read">
  <div class="flex flex-wrap items-center gap-3"><Nura mood={open ? "think" : "happy"} size={46} /><div class="min-w-0 flex-1"><h2>{open ? `${plural(open, "printed line")} couldn't be read` : "Every printed line has a decision"}</h2><p class="text-muted-foreground text-sm">Nura found their ink and looked twice. Type a line that is about someone, or say that nothing is on it.</p></div><Button variant="secondary" size="sm" onclick={onclose}>Back to people</Button></div>
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  <ul class="grid gap-2">
    {#each list as l, i (l.id)}
      {@const page = pageOf(l)}
      <li class="line">
        {#if page}<Strip {page} url={pictures.get(page)} spots={[l.spot]} label="Line {i + 1} that was not read" />{/if}
        <div class="flex flex-wrap items-center gap-2 text-sm"><span class="text-muted-foreground flex-1">Page {status.pages.findIndex((p) => p.id === l.spot.page) + 1}</span>
          {#if l.decision}<b>{l.decision === "typed" ? "You type it" : "Nothing to add"}</b><button type="button" class="underline" disabled={busy} onclick={() => decide(l, null)}>Change</button>
          {:else}<Button size="sm" disabled={busy} onclick={() => decide(l, "typed")}>Type it</Button><Button size="sm" variant="secondary" disabled={busy} onclick={() => decide(l, "dismissed")}>Nothing to add</Button>{/if}</div>
      </li>
    {/each}
  </ul>
  {#if open > 1}<div><Button variant="ghost" size="sm" disabled={busy} onclick={none}>Nothing to add on all {open.toLocaleString()}</Button></div>{/if}
</section>

<style>
  .line { display: grid; gap: 6px; padding: 8px; border-radius: 18px; background: var(--background); }
</style>
