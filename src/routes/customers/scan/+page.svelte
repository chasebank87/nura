<script lang="ts">
  import { tick } from "svelte";
  import { page } from "$app/state";
  import Ask from "$lib/app/Ask.svelte";
  import { changed, offerUndo, type Receipt } from "$lib/app/call";
  import { here, phone } from "$lib/app/device";
  import { sync } from "$lib/settings/api";
  import { plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { explainScan, scan, type Mode, type Outcome, type Page, type Plan } from "$lib/scan/api";
  import Fill from "$lib/scan/Fill.svelte";
  import { fieldLine } from "$lib/scan/fill";
  import Confirm from "$lib/scan/Confirm.svelte";
  import Counts from "$lib/scan/Counts.svelte";
  import Finish from "$lib/scan/Finish.svelte";
  import Mark from "$lib/scan/Mark.svelte";
  import Match from "$lib/scan/Match.svelte";
  import Pages from "$lib/scan/Pages.svelte";
  import People from "$lib/scan/People.svelte";
  import Review from "$lib/scan/Review.svelte";
  import Working from "$lib/scan/Working.svelte";
  import { policyChoices } from "$lib/scan/words";
  import { burst } from "$lib/today/burst";

  type Step = "pages" | "match" | "review" | "finish";
  const status = new Loaded(scan.status);
  // "Fill in missing info" comes here from Customers with ?mode=fill.
  const wanted: Mode = page.url.searchParams.get("mode") === "fill" ? "fill" : "add";
  let chosenMode = $state<Mode>(wanted);
  const mode = $derived<Mode>(status.data?.mode ?? chosenMode);
  const filling = $derived(mode === "fill");
  const steps = $derived<[Step, string][]>(filling ? [["pages", "Pages"], ["match", "Columns"], ["review", "Review"]] : [["pages", "Pages"], ["match", "Match"], ["review", "Review"], ["finish", "Finish"]]);
  // A scan of the other kind is open. It is one per vault, so the user goes on with it or discards it.
  let goOn = $state(false);
  const other = $derived(!!status.data?.started && !!page.url.searchParams.get("mode") && status.data.mode !== wanted);
  const clash = $derived(!goOn && other && !!status.data?.pages.length);
  // A scan of the other kind with no pages yet just becomes the kind the user chose.
  let switched = false;
  $effect(() => {
    if (other && !goOn && !switched && status.data?.pages.length === 0) {
      switched = true;
      void begin(wanted);
    }
  });
  let filled = $state.raw<{ outcome: Outcome; summary: Plan["summary"] }>();
  let chosen = $state<Step>();
  let reading = $state(false);
  let busy = $state(false);
  let problem = $state("");
  let dropping = $state(false);
  let marking = $state<Page>();
  let done = $state.raw<Outcome>();
  let party = $state<HTMLElement>();

  const data = $derived(status.data);
  // Where a scan that was left goes on.
  const step = $derived<Step>(chosen ?? (!data || data.totals.waiting || data.totals.found === 0 ? "pages" : data.groups.some((g) => !g.confirmed) ? "match" : "review"));
  // A printout of policies is reviewed by person, with the lines of each.
  const byPerson = $derived(!!data?.groups.some((g) => g.mapping.some((f) => policyChoices.some(([field]) => field === f))));
  // A line that nobody could read still has to be decided.
  const anything = $derived(!!data && (data.totals.found > 0 || data.totals.lines.unread + data.totals.lines.dismissed > 0));
  // Many lines are reviewed here, so the page gives its room to them.
  const slim = $derived(!done && !marking && !filling && !!data?.started && step === "review" && byPerson);
  const usable = (s: Step) => s === "pages" || (!!data && (s === "match" ? data.totals.read > 0 : anything));
  const details: Record<Step, string> = {
    pages: "Add the pages and put them in order.", match: "Say which column is which field.", review: "Compare each record with what is printed. Nothing is added before you approve it.", finish: "Add what you approved.",
  };
  const fillDetails: Record<Step, string> = { pages: "Add the pages.", match: "Say which column is which.", review: "Check what Nura will fill.", finish: "" };

  async function run(work: () => Promise<unknown>) {
    if (busy) return false;
    busy = true;
    problem = "";
    try {
      await work();
      return true;
    } catch (error) {
      problem = explainScan(error);
      return false;
    } finally {
      busy = false;
    }
  }

  async function begin(kind: Mode = mode) {
    done = undefined;
    filled = undefined;
    chosen = undefined;
    chosenMode = kind;
    if (await run(() => scan.start(true, kind))) await status.reload();
  }

  async function read() {
    reading = true;
    const ok = await run(scan.read);
    reading = false;
    await status.reload();
    if (ok && status.data && !status.data.totals.waiting && status.data.totals.read) chosen = "match";
  }

  async function add(kind: string, keep: boolean, end: boolean) {
    let outcome: Outcome | undefined;
    await run(async () => (outcome = await scan.finish(kind, keep, end)));
    await status.reload();
    if (!outcome) return;
    const { receipt, reopened, totals } = outcome;
    if (reopened) {
      problem = `${plural(reopened, "record")} changed meanwhile or now ${reopened === 1 ? "matches" : "match"} someone. Nothing was added. Look at ${reopened === 1 ? "it" : "them"} again.`;
      chosen = "review";
      return;
    }
    if (receipt) {
      changed.dispatchEvent(new Event("change"));
      offerUndo(receipt, totals.updated ? `${plural(totals.added, "customer")} added, ${totals.updated.toLocaleString()} updated` : `${plural(totals.added, "customer")} added`, "Add scanned customers");
    }
    if (outcome.finished) {
      done = outcome;
      chosen = undefined;
      if (totals.added + totals.updated) { await tick(); burst(party, 40); }
    } else chosen = "review";
  }

  async function discard() {
    if (!(await run(scan.discard))) return false;
    chosen = undefined;
    marking = undefined;
    goOn = true;
    await status.reload();
  }

  async function fillDone(outcome: Outcome, summary: Plan["summary"]) {
    filled = { outcome, summary };
    chosen = undefined;
    await status.reload();
    await tick();
    burst(party, 40);
  }

  function mark(page: Page) { marking = page; }

  // iPhone: pages and reading happen here, then the pages go to an iPad or Mac as one document for
  // matching and review (owner decision 10). A scan itself stays on the device that made it.
  // Fill in missing info runs whole on the iPhone (owner decision 5 of that mode).
  const handoff = $derived(phone && !filling && !!data?.started && step !== "pages");
  let syncing = $state(true);
  let sent = $state("");
  if (phone) void sync.status().then((s) => (syncing = s.enabled)).catch(() => {});
  async function send() {
    const name = `Scan ${todayText()}`;
    let receipt: Receipt | undefined;
    if (await run(async () => (receipt = await scan.send(name)))) {
      sent = name;
      if (receipt) offerUndo(receipt, `${name} saved to Documents`, "Save scan to Documents");
    }
  }
</script>

{#snippet away()}
  {#if !phone}<Button variant="secondary" size={slim ? "sm" : undefined} href="/customers">{data?.started ? "Leave for later" : "Back to customers"}</Button>{/if}
  {#if data?.started}<Button variant="ghost" size={slim ? "sm" : undefined} disabled={busy} onclick={() => (dropping = true)}>Discard scan</Button>{/if}
{/snippet}
{#if slim}<h1 class="sr-only">Scan printouts</h1>{:else}
<Hero title={filling ? "Fill in missing info" : "Scan printouts"} trail={[{ label: "Customers", href: "/customers" }, { label: filling ? "Fill in missing info" : "Scan printouts" }]} detail={done || filled ? "Finished." : filling ? (data?.started ? fillDetails[step] : "Scan a printed list of your customers. Nura fills only what is empty.") : phone ? "Scan a printed list with the camera here. Matching and review happen on your iPad or Mac." : data?.started ? details[step] : "Scan a printed list, then review each customer before Nura adds them."}>
  <!-- On a phone the fill review has Discard in its own bar, so the top stays short. -->
  {#snippet actions()}{#if !(phone && filling && step === "review" && !filled)}{@render away()}{/if}{/snippet}
</Hero>
{/if}
{#if reading}<Working title="Reading the pages" unit="Page" detail="The text is read on {here}. Stopping keeps the pages that were read." />{/if}
{#if problem && step !== "finish"}<p class="note bad" role="alert">{problem}</p>{/if}
{#if clash && data}
  <section class="card grid justify-items-center gap-3 px-6 py-8 text-center">
    <Nura mood="think" size={100} />
    <h2 class="text-xl">You have a scan in progress for {data.mode === "fill" ? "filling in missing info" : "adding customers"}</h2>
    <p class="max-w-sm">It has {plural(data.pages.length, "page")}. One scan can be open at a time, so finish it or discard it to start {wanted === "fill" ? "filling in missing info" : "adding customers"}.</p>
    <div class="flex flex-wrap justify-center gap-2"><Button disabled={busy} onclick={() => (dropping = true)}>Discard it and {wanted === "fill" ? "fill in missing info" : "add customers"}</Button><Button variant="secondary" disabled={busy} onclick={() => (goOn = true)}>Go on {data.mode === "fill" ? "filling in missing info" : "adding customers"}</Button></div>
  </section>
{:else if filled}
  <section class="card grid justify-items-center gap-4 px-6 py-8 text-center">
    <span bind:this={party}><Nura mood="joy" size={130} /></span>
    <h2 class="text-xl">{plural(filled.summary.customers, "customer")} filled.</h2>
    {#if filled.summary.by_field.length}<p>{fieldLine(filled.summary.by_field)}</p>{/if}
    {#if !filled.outcome.complete}<p class="text-muted-foreground max-w-md">Rows that still had a question or a value to check weren't filled.</p>{/if}
    <p class="note max-w-md">Your printouts still have customer details on them. Store them safely or shred them. Nura didn't move the files you chose.</p>
    <div class="flex flex-wrap justify-center gap-2"><Button href="/customers">See customers</Button><Button variant="secondary" disabled={busy} onclick={() => begin("fill")}>Scan another list</Button></div>
  </section>
{:else if handoff && data && !done}
  <!-- Owner decision 10: matching and review need more room than an iPhone has. -->
  <section class="card grid justify-items-center gap-3 px-6 py-8 text-center">
    <Nura mood="wave" size={110} />
    <h2 class="text-xl">Finish on iPad or Mac</h2>
    <p class="max-w-sm">{plural(data.totals.read, "page")} read{data.totals.found ? `, with ${plural(data.totals.found, "record")} found` : ""}. Matching columns and checking each customer against the printout needs a bigger screen.</p>
    <div class="w-full max-w-sm text-left"><Counts totals={data.totals} /></div>
    {#if sent}
      <p class="note max-w-md" role="status">{sent} is in Documents. On your iPad or Mac, open Scan printouts, choose From Documents and add its pages.</p>
    {:else}
      <p class="max-w-sm">Save the pages to Documents.{syncing ? " Your iPad and Mac get them with your other records." : " Turn on sync in Settings so they reach your iPad or Mac."} Protected numbers are covered.</p>
    {/if}
    <div class="flex flex-wrap justify-center gap-2">
      {#if !sent}<Button disabled={busy} onclick={send}>Save to Documents</Button>{/if}
      <Button variant="secondary" disabled={busy} onclick={() => (chosen = "pages")}>Back to pages</Button>
      <Button variant="ghost" disabled={busy} onclick={() => (dropping = true)}>Discard scan</Button>
    </div>
  </section>
{:else if done}
  <section class="card grid justify-items-center gap-4 px-6 py-8 text-center">
    <span bind:this={party}><Nura mood={done.totals.added + done.totals.updated ? "joy" : "wave"} size={130} /></span>
    <h2 class="text-xl">{!done.complete ? "Scan finished, with some left out" : done.totals.added || done.totals.updated ? "Your printout is in Nura" : "The scan is finished"}</h2>
    {#if !done.complete}<p>Nura didn't add the lines or records that had no decision.</p>{/if}
    <div class="w-full max-w-sm text-left"><Counts totals={done.totals} /></div>
    <p class="note max-w-md">Your printouts still have customer details on them. Store them safely or shred them. Nura didn't move the files you chose.</p>
    <div class="flex flex-wrap justify-center gap-2"><Button href="/customers">See customers</Button><Button variant="secondary" disabled={busy} onclick={() => { done = undefined; }}>Scan more</Button></div>
  </section>
{:else}
  <Section from={status}>
    {#snippet children(s)}
      {#if !s.started}
        <Confirm {busy} bind:mode={chosenMode} choose={!page.url.searchParams.get("mode")} onstart={begin} />
      {:else if marking}
        <Mark page={marking} number={s.pages.findIndex((p) => p.id === marking?.id) + 1} onclose={() => (marking = undefined)} ondone={async () => { marking = undefined; await status.reload(); chosen = "match"; }} />
      {:else}
        <div class="flex flex-wrap items-center gap-2" class:slim class:hidden={phone && !filling}><nav class="steps" class:compact={phone} aria-label="Scan steps">{#each steps as [key, label], i (key)}<button type="button" aria-current={step === key ? "step" : undefined} disabled={!usable(key)} onclick={() => { problem = ""; chosen = key; void status.reload(); }}><i>{i + 1}</i>{label}</button>{/each}</nav>{#if slim}<span class="ml-auto flex gap-2">{@render away()}</span>{/if}</div>
        {#if step === "pages"}
          <Pages status={s} reload={status.reload} onread={read} onmark={mark} />
          {#if s.totals.found && !s.totals.waiting}<div><Button onclick={() => (chosen = "match")}>{phone && !filling ? "Finish on iPad or Mac" : `Go on with ${plural(s.totals.found, "record")}`}</Button></div>{/if}
        {:else if step === "match"}
          <Match status={s} {mode} reload={status.reload} onmark={mark} ondone={() => (chosen = "review")} />
        {:else if filling}
          <Fill status={s} ondone={fillDone} ondiscard={() => (dropping = true)} />
        {:else if step === "review" && byPerson}
          <People status={s} reload={status.reload} onmatch={() => (chosen = "match")} onfinish={async () => { await status.reload(); chosen = "finish"; }} />
        {:else if step === "review"}
          <Review status={s} reload={status.reload} onmatch={() => (chosen = "match")} onfinish={async () => { await status.reload(); chosen = "finish"; }} />
        {:else}
          <Finish status={s} {busy} {problem} onadd={add} onback={() => { problem = ""; chosen = "review"; }} />
        {/if}
      {/if}
    {/snippet}
  </Section>
{/if}

<Ask bind:open={dropping} title="Discard this scan?" detail={filling ? "The page pictures, the read text and your answers are removed. Values Nura already filled stay. You can't undo this." : "The page pictures, the read text and your decisions are removed. Customers that were already added stay. You can't undo this."} action="Discard" danger onconfirm={discard} />

<style>
  .steps { display: flex; flex-wrap: wrap; gap: 6px; padding: 6px; border-radius: 99px; background: var(--card); justify-self: start; }
  .steps button:nth-child(3n + 2) i { border-radius: var(--pebble-3); }
  .steps button:nth-child(3n) i { border-radius: var(--pebble-4); }
  .steps button { display: flex; align-items: center; gap: 8px; padding: 6px 16px 6px 7px; border-radius: 99px; font-weight: 700; color: var(--muted-foreground); }
  .steps button:disabled { opacity: 0.6; }
  .slim .steps { padding: 4px; }
  .slim .steps button { padding: 3px 14px 3px 5px; font-size: 14px; }
  .steps i { display: grid; place-items: center; width: 24px; height: 24px; border-radius: var(--pebble-1); background: var(--secondary); font-style: normal; font-size: 13px; }
  .steps [aria-current] { background: var(--section); color: var(--primary-foreground); }
  .steps [aria-current] i { background: var(--primary-foreground); color: var(--section); }
  /* On a phone the steps are one row of three, so the user can go back. */
  .steps.compact { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); width: 100%; gap: 4px; padding: 4px; }
  .steps.compact button { justify-content: center; min-height: 44px; padding: 4px 8px; font-size: 15px; }
  .steps.compact i { display: none; }
</style>
