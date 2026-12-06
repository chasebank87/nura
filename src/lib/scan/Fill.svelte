<script lang="ts">
  import { ChevronDown } from "@lucide/svelte";
  import { onMount, tick } from "svelte";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, changed, offerUndo } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { phone } from "$lib/app/device";
  import Nura from "$lib/nura/Nura.svelte";
  import { explainScan, scan, type Diff, type Entry, type Fill, type Outcome, type Plan, type Spot, type Status } from "./api";
  import Crop from "./Crop.svelte";
  import { applyDetail, candidateLine, checkedAs, differLine, fieldLine, fieldName, fillLine, headline, nuraLine, openItems, parts, questionLabel, ready, replaced, replaceLine, skippedLine, title, toggled, unreadLine, usedOf } from "./fill";
  import { Pictures } from "./pictures.svelte";
  import { markText } from "./words";

  let { status, ondone, ondiscard }: {
    status: Status; ondone: (outcome: Outcome, summary: Plan["summary"]) => void; ondiscard: () => void;
  } = $props();

  const uid = $props.id();
  const pictures = new Pictures(6);
  let plan = $state.raw<Plan>();
  let busy = $state(false);
  let problem = $state("");
  let said = $state("");
  let shown = $state(50);
  let asking = $state(false);
  let more = $state(false);
  let rest = $state<"later" | "end">("later");
  let keep = $state(false);
  let drafts = $state<Record<string, string>>({});
  let root = $state<HTMLElement>();

  const p = $derived(plan ? parts(plan) : undefined);
  const s = $derived(plan?.summary);
  const left = $derived(s ? s.questions + s.checks + s.changed : 0);
  const finishing = $derived(left === 0 || rest === "end");
  /** The whole printed name: a name in two cells, such as last and first, is one picture. Only cells on the line
   * of the first one count. */
  function around(spots: Spot[]): Spot | undefined {
    const [first] = spots;
    if (!first) return undefined;
    const line = spots.filter((s) => s.page === first.page && Math.abs(s.y + s.h / 2 - (first.y + first.h / 2)) < first.h);
    const x = Math.min(...line.map((s) => s.x));
    const y = Math.min(...line.map((s) => s.y));
    return { page: first.page, x, y, w: Math.max(...line.map((s) => s.x + s.w)) - x, h: Math.max(...line.map((s) => s.y + s.h)) - y };
  }
  const pageOf = (spot: Spot | undefined) => (spot ? status.pages.find((page) => page.id === spot.page) : undefined);
  // The sentence about Medicare IDs only matters when the paper has a column of them.
  const secret = $derived(status.groups.some((g) => g.secret.some(Boolean)));
  // Customers who have every field this list fills, and some differences to look at.
  const differing = $derived(p ? p.nothing.filter((e) => e.differences.length) : []);

  // Pictures of the printed name for questions, and of the value for checks. Six at most are held.
  $effect(() => {
    if (!p) return;
    const spots = [...p.questions.map((e) => e.spots[0]), ...p.checks.flatMap((e) => e.fills.filter((f) => !ready(f)).map((f) => f.spots[0]))];
    for (const spot of spots.slice(0, 6)) {
      const page = pageOf(spot);
      if (page) void pictures.want(page);
    }
  });

  onMount(() => { void load(); });

  async function load() {
    try {
      plan = await scan.fillReview();
    } catch (error) {
      problem = explainScan(error);
    }
  }

  /** Runs one answer and keeps the place. An answer that returns the plan needs no second call. `next` gets
   * focus when it is there. */
  async function act(work: () => Promise<Plan | void>, done: string, next?: string) {
    if (busy) return;
    busy = true;
    problem = "";
    const top = root?.closest(".page")?.scrollTop;
    try {
      const after = await work();
      if (after) plan = after;
      else await load();
      said = done;
    } catch (error) {
      problem = explainScan(error);
      await load();
    } finally {
      busy = false;
    }
    await tick();
    const page = root?.closest(".page");
    if (page && top !== undefined) page.scrollTop = top;
    if (next) document.getElementById(next)?.focus();
  }

  const nextQuestion = (after: Entry) => {
    const all = p?.questions ?? [];
    const at = all.findIndex((e) => e.id === after.id);
    const next = all[at + 1] ?? all[at - 1];
    return next && next.id !== after.id ? `${uid}-q-${next.id}` : undefined;
  };

  /** `version` is the customer's version on screen, so a customer who changed since is shown again first. */
  function same(entry: Entry, target: string, name: string, version: number | null) {
    void act(() => scan.fillDecide([{ id: entry.id, target, state: "approved", version }]), `${title(entry.paper_name)} is ${name}.`, nextQuestion(entry));
  }

  /** Every row of the person in one call. */
  function skip(entry: Entry) {
    const steps = [entry.id, ...entry.rows].map((id) => ({ id, target: null, state: "skipped" as const }));
    void act(() => scan.fillDecide(steps), `${title(entry.paper_name)} skipped.`, entry.kind === "question" ? nextQuestion(entry) : undefined);
  }

  function useField(entry: Entry, row: string, field: string) {
    if (!plan || !entry.customer) return;
    const used = toggled(usedOf(plan, row), field);
    void act(() => scan.fillDecide([{ id: row, target: entry.customer!.id, state: "approved", used, version: entry.version }]), used.includes(field) ? `${fieldName(field)} from paper. It replaces the value in Nura.` : `${fieldName(field)} stays as it is.`);
  }

  function choose(entry: Entry, field: string, row: string, chosen: string | null) {
    if (!plan || !entry.customer) return;
    const target = entry.customer.id;
    const version = entry.version;
    // The other row gives the value back first, so only one row writes this field. Both go in one call.
    const steps = [
      ...(chosen && chosen !== row ? [{ id: chosen, target, state: "approved" as const, used: usedOf(plan, chosen).filter((f) => f !== field), version }] : []),
      { id: row, target, state: "approved" as const, used: toggled(usedOf(plan, row), field), version },
    ];
    void act(() => scan.fillDecide(steps), `${fieldName(field)} chosen.`);
  }

  function looksRight(fill: Fill) {
    void act(() => scan.settle(fill.row, checkedAs(fill), true), `${fieldName(fill.field)} looks right.`);
  }

  function fix(fill: Fill) {
    const value = drafts[`${fill.row}:${fill.field}`]?.trim() ?? "";
    void act(() => scan.edit(fill.row, fill.field, value), value ? `${fieldName(fill.field)} changed.` : `${fieldName(fill.field)} left empty.`);
  }

  function leaveEmpty(fill: Fill) {
    void act(() => scan.edit(fill.row, fill.field, ""), `${fieldName(fill.field)} left empty.`);
  }

  async function jump(key: string) {
    await tick();
    const part = document.getElementById(`${uid}-${key}`);
    part?.scrollIntoView({ behavior: "smooth", block: "start" });
    part?.querySelector<HTMLElement>("button, input")?.focus({ preventScroll: true });
  }

  async function apply() {
    if (!plan || busy) return false;
    busy = true;
    problem = "";
    const summary = plan.summary;
    try {
      const outcome = await scan.fillApply(summary.customers, finishing && keep, finishing);
      if (outcome.reopened) {
        problem = `${plural(outcome.reopened, "customer")} changed since you checked. Look at ${outcome.reopened === 1 ? "it" : "them"} again. Nothing was filled.`;
        await load();
        void jump("changed");
        return true;
      }
      if (outcome.receipt) {
        changed.dispatchEvent(new Event("change"));
        offerUndo(outcome.receipt, `${plural(summary.customers, "customer")} filled`, "Fill in missing info");
      }
      if (outcome.finished) ondone(outcome, summary);
      else await load();
      return true;
    } catch (error) {
      problem = asError(error).code === "conflict" ? "The list changed. Look at it again." : explainScan(error);
      await load();
      return true;
    } finally {
      busy = false;
    }
  }

  /** Why a difference can't be taken from paper. */
  const unsure = (d: Diff) => (d.field === "name" ? "Nura isn't sure it read this name right." : "Nura isn't sure it read this right. Fix it on the customer's page if the paper is right.");

  function onkey(event: KeyboardEvent, entry: Entry) {
    // Return on a question with one person confirms that person.
    if (event.key !== "Enter" || event.target !== event.currentTarget || entry.candidates.length !== 1) return;
    event.preventDefault();
    same(entry, entry.candidates[0].id, entry.candidates[0].name, entry.candidates[0].version);
  }
</script>

{#snippet differences(e: Entry, open = false)}
  {#if e.differences.length}
    <details class="differ" {open}>
      <summary><ChevronDown size={16} aria-hidden="true" />{plural(e.differences.length, "value differs", "values differ")} from Nura</summary>
      <ul class="grid gap-2 pt-2">
        {#each e.differences as d (`${d.row}:${d.field}`)}
          <li class="flex flex-wrap items-center gap-2"><span class="min-w-0 flex-1 text-sm">{differLine(d)}{#if d.open}<span class="text-muted-foreground block">{unsure(d)}</span>{/if}</span>
            {#if !d.open && e.customer}<Button variant={d.used ? "default" : "secondary"} size="sm" aria-pressed={d.used} disabled={busy} onclick={() => useField(e, d.row, d.field)}>{d.used ? "Using paper" : "Use paper"}</Button>{/if}</li>
        {/each}
      </ul>
    </details>
  {/if}
{/snippet}

{#snippet crop(spot: Spot | undefined, label: string)}
  {@const page = pageOf(spot)}
  {#if spot && page}{@const url = pictures.get(page)}{#if url}<Crop {page} {spot} {url} {label} height={40} />{/if}{/if}
{/snippet}

<p class="sr-only" role="status">{said}</p>
<div class="fill" bind:this={root}>
  {#if !plan || !s || !p}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{:else}<p class="note" role="status">Looking for your customers</p>{/if}
  {:else}
    <section class="card summary" aria-labelledby="{uid}-head">
      <span class="spot"><Nura mood={left ? "think" : "happy"} size={phone ? 48 : 72} /></span>
      <div class="grid min-w-0 gap-2">
        <h2 id="{uid}-head" class="text-xl">{headline(s)}</h2>
        {#if s.by_field.length}<p>{fieldLine(s.by_field)}</p>{/if}
        {#if openItems(s).length}
          <div class="flex flex-wrap gap-2">{#each openItems(s) as o (o.key)}<Button variant="secondary" size="sm" onclick={() => jump(o.key)}>{o.text}</Button>{/each}</div>
        {/if}
        {#if skippedLine(s)}<p class="text-muted-foreground text-sm">{skippedLine(s)}</p>{/if}
        {#if unreadLine(s.skipped.unread_lines)}<p class="text-muted-foreground text-sm">{unreadLine(s.skipped.unread_lines)}</p>{/if}
        <p class="text-muted-foreground text-sm">Only empty fields are filled.{#if secret} Medicare IDs and Social Security numbers are never read from paper. Add them on the customer's page.{/if}</p>
      </div>
    </section>
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}

    <div class="columns">
      <div class="grid content-start gap-4">
        {#if p.questions.length}
          <section id="{uid}-questions" class="grid gap-3" aria-labelledby="{uid}-questions-head">
            <h2 id="{uid}-questions-head" class="part">Is this the same person?</h2>
            {#each p.questions as e (e.id)}
              <!-- Return on a focused question with one person confirms that person, on the Mac. -->
              <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
              <article id="{uid}-q-{e.id}" class="card question" tabindex="0" role="group" aria-label="Is this the same person? {title(e.paper_name)} on paper." onkeydown={(event) => onkey(event, e)}>
                <div class="grid gap-1">
                  <span class="text-muted-foreground text-sm">On paper</span>
                  <b class="text-lg">{title(e.paper_name)}</b>
                  {@render crop(around(e.spots), e.paper_name)}
                  {#if e.paper.length}<p class="text-muted-foreground text-sm">{e.paper.map(([, v]) => v).join(" · ")}</p>{/if}
                </div>
                <ul class="grid gap-2">
                  {#each e.candidates as c (c.id)}
                    <li class="who">
                      <span class="min-w-0" id="{uid}-c-{e.id}-{c.id}"><span class="text-muted-foreground block text-sm">In Nura</span><b class="block">{c.name}</b>
                        {#if c.values.length}<span class="block text-sm">{nuraLine(c)}</span>{/if}
                        <span class="text-muted-foreground block text-sm">{candidateLine(c)}</span></span>
                      <Button disabled={busy} aria-label="Same person: {c.name}" aria-describedby="{uid}-c-{e.id}-{c.id}" title={questionLabel(e, c)} onclick={() => same(e, c.id, c.name, c.version)}>Same person</Button>
                    </li>
                  {/each}
                </ul>
                <Button variant="secondary" disabled={busy} onclick={() => skip(e)}>{e.candidates.length > 1 ? "None of these" : "Not them"}</Button>
              </article>
            {/each}
          </section>
        {/if}

        {#if p.checks.length}
          <section id="{uid}-checks" class="grid gap-3" aria-labelledby="{uid}-checks-head">
            <h2 id="{uid}-checks-head" class="part">Check these values</h2>
            {#each p.checks as e (e.id)}
              {#each e.fills.filter((f) => !ready(f)) as f (`${f.row}:${f.field}`)}
                {@const key = `${f.row}:${f.field}`}
                <article class="card check">
                  <div class="min-w-0"><b>{fieldName(f.field)}</b> <span class="text-muted-foreground">for {e.customer?.name ?? title(e.paper_name)}</span>
                    {#if f.from === "address"}<span class="text-muted-foreground block text-sm">From the end of the address</span>{/if}
                    <span class="text-muted-foreground block text-sm">{f.marks.map((m) => markText(m, f.field)).join(" ")}</span></div>
                  {@render crop(f.spots[0], fieldName(f.field))}
                  <label class="grid gap-1 text-sm font-semibold" for="{uid}-v-{key}">What it says
                    <Input id="{uid}-v-{key}" class="value" value={drafts[key] ?? f.value ?? f.printed} autocomplete="off" oninput={(event) => (drafts[key] = event.currentTarget.value)} /></label>
                  <div class="actions">
                    {#if drafts[key] !== undefined && drafts[key] !== (f.value ?? f.printed)}<Button disabled={busy} onclick={() => fix(f)}>Save</Button>
                    {:else}<Button disabled={busy || f.value === null} onclick={() => looksRight(f)}>Looks right</Button>{/if}
                    <Button variant="secondary" disabled={busy} onclick={() => document.getElementById(`${uid}-v-${key}`)?.focus()}>Fix</Button>
                    <Button variant="ghost" disabled={busy} onclick={() => leaveEmpty(f)}>Leave it empty</Button>
                  </div>
                </article>
              {/each}
              {#if e.differences.length}<div class="card">{@render differences(e)}</div>{/if}
            {/each}
          </section>
        {/if}

        {#if p.changed.length}
          <section id="{uid}-changed" class="grid gap-3" aria-labelledby="{uid}-changed-head">
            <h2 id="{uid}-changed-head" class="part">Changed since you scanned</h2>
            {#each p.changed as e (e.id)}
              <article class="card grid gap-2">
                <b>{e.customer?.name ?? title(e.paper_name)}</b>
                {#if e.kind === "gone"}
                  <p class="text-sm">{e.customer?.name ?? "This customer"} is in Trash now. Restore them to fill them.</p>
                  <div class="actions"><Button variant="secondary" disabled={busy} onclick={() => skip(e)}>Skip</Button></div>
                {:else}
                  <p class="text-sm">Changed in Nura since you scanned. Check it again.</p>
                  {#if e.fills.some(ready)}<ul class="lines">{#each e.fills.filter(ready) as f (f.field)}<li>{fillLine(f)}</li>{/each}</ul>
                  {:else}<p class="text-muted-foreground text-sm">Nothing is empty that this list fills now.</p>{/if}
                  {@render differences(e)}
                  <div class="actions">
                    {#if e.customer && e.fills.some(ready)}<Button disabled={busy} onclick={() => same(e, e.customer!.id, e.customer!.name, e.version)}>Fill this one</Button>{/if}
                    <Button variant="secondary" disabled={busy} onclick={() => skip(e)}>Skip</Button>
                  </div>
                {/if}
              </article>
            {/each}
          </section>
        {/if}
      </div>

      <div class="grid content-start gap-4">
        <section id="{uid}-ready" class="grid gap-3" aria-labelledby="{uid}-ready-head">
          <h2 id="{uid}-ready-head" class="part">Ready to fill</h2>
          {#if !p.ready.length}<p class="text-muted-foreground card">{left ? "No one yet. Answer the questions above, or check the values." : "No one is left to fill from this list."}</p>{/if}
          {#each p.ready.slice(0, shown) as e (e.id)}
            <article class="card ready">
              <div class="flex flex-wrap items-center gap-2"><b class="mr-auto">{e.customer?.name}</b>{#if e.how === "confirmed"}<Chip tone="info">You said same</Chip>{/if}<Button variant="ghost" size="sm" aria-label="Skip {e.customer?.name}" disabled={busy} onclick={() => skip(e)}>Skip</Button></div>
              <ul class="lines">{#each e.fills.filter(ready) as f (`${f.row}:${f.field}`)}<li>{fillLine(f)}</li>{/each}
                {#each e.differences.filter((d) => d.used) as d (`${d.row}:${d.field}`)}<li class="replace">{replaceLine(d)}</li>{/each}</ul>
              {#each e.conflicts as c (c.field)}
                <div class="grid gap-1.5"><span id="{uid}-x-{e.id}-{c.field}" class="text-sm font-semibold">{fieldName(c.field)}: two rows print it differently. Choose one, or leave it.</span>
                  <!-- One of two, or neither: a tap on the chosen one leaves the field as it is. -->
                  <div class="flex flex-wrap gap-2" role="radiogroup" aria-labelledby="{uid}-x-{e.id}-{c.field}">{#each c.values as [row, value] (row)}<Button variant={c.chosen === row ? "default" : "secondary"} role="radio" aria-checked={c.chosen === row} class="min-w-0 max-w-full whitespace-normal break-words" disabled={busy} onclick={() => choose(e, c.field, row, c.chosen)}>{value}</Button>{/each}</div></div>
              {/each}
              {@render differences(e)}
            </article>
          {/each}
          {#if p.ready.length > shown}<Button variant="secondary" onclick={() => (shown += 50)}>Show 50 more</Button>{/if}
        </section>

        {#if p.skipped.length}
          <details class="card">
            <summary class="font-bold">{plural(p.skipped.length, "row")} you skipped</summary>
            <ul class="grid gap-2 pt-3">{#each p.skipped as e (e.id)}<li class="flex flex-wrap items-center gap-2"><span class="min-w-0 flex-1">{e.customer?.name ?? title(e.paper_name)}</span><Button variant="secondary" size="sm" disabled={busy} onclick={() => act(() => scan.fillDecide([{ id: e.id, target: null, state: "open" }]), `${title(e.paper_name)} is back.`)}>Undo skip</Button></li>{/each}</ul>
          </details>
        {/if}
        {#if differing.length}
          <section class="grid gap-3" aria-labelledby="{uid}-differ-head">
            <h2 id="{uid}-differ-head" class="part">Paper and Nura differ</h2>
            {#each differing as e (e.id)}
              <article class="card ready"><b>{e.customer?.name ?? title(e.paper_name)}</b>{@render differences(e, true)}</article>
            {/each}
          </section>
        {/if}
        {#if p.nothing.length}
          <details class="card">
            <summary class="font-bold">Nothing to fill</summary>
            <p class="pt-2 text-sm">{p.nothing.length === 1 ? "1 customer already has" : `${p.nothing.length.toLocaleString()} customers already have`} everything this list shows.</p>
            <ul class="text-muted-foreground grid gap-1 pt-2 text-sm">{#each p.nothing as e (e.id)}<li>{e.customer?.name ?? title(e.paper_name)}</li>{/each}</ul>
          </details>
        {/if}
      </div>
    </div>

    <div class="bar" role="group" aria-label="Fill">
      {#if s.customers === 0 && left === 0}
        <!-- Everything is answered, so the scan can go. -->
        <Button size="lg" disabled={busy} onclick={ondiscard}>Finish and remove the pages</Button>
      {:else}
        <Button size="lg" disabled={busy || s.customers === 0} onclick={() => { rest = "later"; keep = false; asking = true; }}>{s.customers ? `Fill ${plural(s.customers, "customer")}` : "Nothing to fill yet"}</Button>
      {/if}
      <div class="relative">
        <Button variant="secondary" size="lg" aria-expanded={more} aria-controls="{uid}-more" onclick={() => (more = !more)}>More</Button>
        {#if more}
          <div id="{uid}-more" class="menu">
            <Button variant="ghost" href="/customers">Leave for later</Button>
            <Button variant="ghost" class="text-destructive" onclick={() => { more = false; ondiscard(); }}>Discard scan</Button>
          </div>
        {/if}
      </div>
    </div>
  {/if}
</div>

<Ask bind:open={asking} title="Fill {plural(s?.customers ?? 0, 'customer')}?" detail={applyDetail(plan ? replaced(plan) : 0)} action="Fill" disabled={busy} onconfirm={apply}>
  {#if left}
    <fieldset class="grid gap-2"><legend class="mb-2 font-semibold">{[s?.questions ? plural(s.questions, "question") : "", s?.checks ? plural(s.checks, "value to check", "values to check") : "", s?.changed ? `${s.changed.toLocaleString()} changed` : ""].filter(Boolean).join(", ")} left</legend>
      <label class="choice"><input type="radio" name="{uid}-rest" value="later" bind:group={rest} /><span><b>Keep the rest for later</b><br /><span class="text-muted-foreground text-sm">The scan stays here, encrypted.</span></span></label>
      <label class="choice"><input type="radio" name="{uid}-rest" value="end" bind:group={rest} /><span><b>Finish without the rest</b><br /><span class="text-muted-foreground text-sm">Nothing more is filled, and the pages go away.</span></span></label></fieldset>
  {/if}
  {#if finishing}
    <label class="choice" for="{uid}-keep"><input id="{uid}-keep" type="checkbox" class="tick" bind:checked={keep} /><span><b>Keep the pages as documents</b><br /><span class="text-muted-foreground text-sm">They are kept encrypted. Numbers that look like a Social Security number or Medicare ID are painted over where Nura found them, so look through pages that weren't read. Otherwise the pictures and the read text are removed.</span></span></label>
  {/if}
</Ask>

<style>
  .fill { display: grid; gap: 16px; min-width: 0; }
  .summary { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 16px; align-items: start; border-radius: 34px 28px 36px 26px; }
  .spot { display: grid; place-items: center; width: 88px; height: 88px; border-radius: var(--pebble-1); background: var(--section-soft); }
  .columns { display: grid; gap: 16px; min-width: 0; }
  @media (min-width: 900px) { .columns { grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); align-items: start; } }
  .part { font-size: 17px; font-weight: 800; padding-inline: 4px; }
  .question { display: grid; gap: 14px; border-radius: 28px; }
  .question:focus-visible { outline: 3px solid var(--ring); outline-offset: 2px; }
  .question:nth-child(even) { border-radius: 30px 26px 32px 24px; }
  .who { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 10px 12px; border-radius: 20px; background: var(--background); }
  .who > span { flex: 1 1 12rem; }
  .check { display: grid; gap: 10px; }
  .ready { display: grid; gap: 8px; }
  .lines { display: grid; gap: 2px; padding-left: 2px; }
  .lines li::before { content: ""; display: inline-block; width: 7px; height: 7px; margin-right: 8px; border-radius: var(--pebble-3); background: var(--good); vertical-align: middle; }
  /* A value that replaces one in Nura, because the user chose the paper's. */
  .lines li.replace { font-weight: 700; }
  .lines li.replace::before { background: var(--warn); }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .differ summary { display: inline-flex; align-items: center; gap: 6px; min-height: 44px; cursor: pointer; font-size: 14px; font-weight: 700; list-style: none; }
  .differ summary::-webkit-details-marker { display: none; }
  .differ[open] summary :global(svg) { rotate: 180deg; }
  details > summary { cursor: pointer; }
  .choice { display: flex; gap: 12px; align-items: start; padding: 12px 14px; border-radius: 20px; background: var(--background); }
  .choice input[type="radio"] { width: 20px; height: 20px; margin-top: 2px; flex: none; accent-color: var(--section); }
  .fill :global(input.value) { font-size: 16px; min-height: 44px; }
  /* The button that fills stays in reach, above the home indicator and the tab bar on a phone. */
  .bar { position: sticky; z-index: 5; bottom: var(--bar-inset, max(12px, env(safe-area-inset-bottom))); display: flex; flex-wrap: wrap; gap: 10px; align-items: center; padding: 10px 12px; border-radius: 26px; background: color-mix(in srgb, var(--card) 88%, transparent); backdrop-filter: blur(20px) saturate(1.3); -webkit-backdrop-filter: blur(20px) saturate(1.3); box-shadow: var(--shadow-float); }
  .bar > :global(:first-child) { flex: 1 1 auto; }
  .menu { position: absolute; right: 0; bottom: calc(100% + 8px); display: grid; min-width: 12rem; padding: 6px; border-radius: 20px; background: var(--popover); box-shadow: var(--shadow-float); }
  @media (max-width: 700px) {
    /* A phone has little height, so the summary and the bar take less of it. */
    .fill { gap: 12px; }
    .summary { gap: 12px; padding: 16px; }
    .spot { width: 56px; height: 56px; }
    .bar { gap: 8px; padding: 6px; border-radius: 24px; }
    .who { padding: 10px; }
    .who :global([data-slot="button"]) { width: 100%; }
  }
</style>
