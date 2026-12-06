<script lang="ts">
  import { ChevronDown } from "@lucide/svelte";
  import { onDestroy, onMount, tick } from "svelte";
  import { MediaQuery, SvelteSet } from "svelte/reactivity";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, call, changed, offerUndo } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { phone } from "$lib/app/device";
  import Nura from "$lib/nura/Nura.svelte";
  import { explainScan, scan, type Diff, type Entry, type Fill, type Outcome, type Plan, type Spot, type Status } from "./api";
  import Crop from "./Crop.svelte";
  import { applyDetail, candidateLine, checkedAs, differLine, fieldLine, fieldName, fillLine, headline, lookLine, nuraLine, openItems, parts, picked, questionLabel, ready, replaceLine, rowLine, skippedLine, title, toggled, unreadLine, usedOf, viewOf, type View } from "./fill";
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
  // Cards or the list, as chosen on this device. The webview keeps no storage between launches, so the choice is
  // a draft, which stays on the device like the last view of a list. Without a choice, the view the review
  // opened with stays.
  const VIEW = "view:fill-review";
  let kept = $state<string | null>(null);
  let asked = false;
  let first = $state<View>();
  // The ready customers the user unticked in the list. They are skipped in one call when filling.
  const off = new SvelteSet<string>();
  const opened = new SvelteSet<string>();
  const folded = new SvelteSet<string>();
  const wide = new MediaQuery("min-width: 900px");

  const p = $derived(plan ? parts(plan) : undefined);
  const s = $derived(plan?.summary);
  const left = $derived(s ? s.questions + s.checks + s.changed : 0);
  const finishing = $derived(left === 0 || rest === "end");
  const view = $derived(kept === "cards" || kept === "list" ? kept : (first ?? "cards"));
  // On a wide Mac window the list reads as a table.
  const table = $derived(view === "list" && wide.current && !phone);
  const pick = $derived(plan ? picked(plan, off) : undefined);
  const count = $derived(pick?.customers ?? 0);
  const ticked = $derived(p ? p.ready.filter((e) => !off.has(e.id)).length : 0);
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
  // Rows unticked and never filled stay skipped when the user leaves, as a Skip would.
  onDestroy(() => {
    const steps = plan ? picked(plan, off).steps : [];
    if (steps.length) void scan.fillDecide(steps).catch(() => {});
  });

  function showAs(next: View) {
    if (next === "cards") skipUnticked();
    kept = next;
    // Without the saved choice, the review opens as before.
    void call("draft_save", { key: VIEW, body: next }).catch(() => {});
  }

  /** Skips the unticked rows now, in one call. Cards have no ticks. */
  function skipUnticked() {
    const steps = plan ? picked(plan, off).steps : [];
    if (!steps.length || busy) return;
    const n = off.size;
    off.clear();
    void act(() => scan.fillDecide(steps), `${plural(n, "customer")} skipped.`);
  }

  const flip = (set: SvelteSet<string>, key: string) => (set.has(key) ? set.delete(key) : set.add(key));

  async function load() {
    try {
      // The saved view comes with the first plan, so the review doesn't open in one view and turn into the other.
      const saved = asked ? null : call<string | null>("draft_load", { key: VIEW }).catch(() => null);
      asked = true;
      const next = await scan.fillReview();
      if (saved && kept === null) kept = await saved;
      plan = next;
      // Questions answered later add to the ready list, so they count toward the view it opens with.
      const now = parts(plan);
      first ??= viewOf(null, now.ready.length + now.questions.length);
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
    folded.delete(key);
    await tick();
    const part = document.getElementById(`${uid}-${key}`);
    part?.scrollIntoView({ behavior: "smooth", block: "start" });
    part?.querySelector<HTMLElement>("button, input")?.focus({ preventScroll: true });
  }

  async function apply() {
    if (!plan || busy) return false;
    busy = true;
    problem = "";
    const { steps, customers } = picked(plan, off);
    let summary = plan.summary;
    try {
      // Unticked rows are skipped in one call first. A count that differs then means the list changed meanwhile.
      if (steps.length) {
        plan = await scan.fillDecide(steps);
        off.clear();
        summary = plan.summary;
        if (summary.customers !== customers) {
          problem = "The list changed. Look at it again. Nothing was filled.";
          return true;
        }
      }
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

<!-- A part of the review that folds away. Its body has the id `${uid}-${key}-body`. -->
{#snippet head(key: string, text: string)}
  <h2 id="{uid}-{key}-head" class="part"><button type="button" class="fold" aria-expanded={!folded.has(key)} aria-controls="{uid}-{key}-body" onclick={() => flip(folded, key)}><ChevronDown size={18} aria-hidden="true" />{text}</button></h2>
{/snippet}

<!-- What a ready customer gets, on a card and in an opened row of the list. -->
{#snippet readyBody(e: Entry, list: boolean)}
  <ul class="lines">{#each e.fills.filter(ready) as f (`${f.row}:${f.field}`)}<li>{fillLine(f)}</li>{/each}
    {#each e.differences.filter((d) => d.used) as d (`${d.row}:${d.field}`)}<li class="replace">{replaceLine(d)}</li>{/each}</ul>
  {#each e.conflicts as c (c.field)}
    <div class="grid gap-1.5"><span id="{uid}-x-{e.id}-{c.field}" class="text-sm font-semibold">{fieldName(c.field)}: two rows print it differently. Choose one, or leave it.</span>
      <!-- One of two, or neither: a tap on the chosen one leaves the field as it is. -->
      <div class="flex flex-wrap gap-2" role="radiogroup" aria-labelledby="{uid}-x-{e.id}-{c.field}">{#each c.values as [row, value] (row)}<Button variant={c.chosen === row ? "default" : "secondary"} role="radio" aria-checked={c.chosen === row} class="min-w-0 max-w-full whitespace-normal break-words" disabled={busy} onclick={() => choose(e, c.field, row, c.chosen)}>{value}</Button>{/each}</div></div>
  {/each}
  {@render differences(e, list)}
{/snippet}

{#snippet tickBox(e: Entry, name: string)}
  <label class="hit"><input type="checkbox" class="tick" checked={!off.has(e.id)} onchange={(event) => (event.currentTarget.checked ? off.delete(e.id) : off.add(e.id))} /><span class="sr-only">Fill {name}</span></label>
{/snippet}

{#snippet dot(i: number)}<span class="dot" style:border-radius="var(--pebble-{(i % 4) + 1})" aria-hidden="true"></span>{/snippet}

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
    {#if p.ready.length > 1}
      <div class="segment" role="group" aria-label="Show ready customers as">
        <button type="button" class="pill" aria-pressed={view === "cards"} disabled={busy} onclick={() => showAs("cards")}>Cards</button>
        <button type="button" class="pill" aria-pressed={view === "list"} disabled={busy} onclick={() => showAs("list")}>List</button>
      </div>
    {/if}

    <div class={["columns", { list: view === "list" }]}>
      <div class="grid content-start gap-4">
        <!-- Questions stay first and open. -->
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
            {@render head("checks", "Check these values")}
            <div id="{uid}-checks-body" class="grid gap-3" hidden={folded.has("checks")}>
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
            </div>
          </section>
        {/if}

        {#if p.changed.length}
          <section id="{uid}-changed" class="grid gap-3" aria-labelledby="{uid}-changed-head">
            {@render head("changed", "Changed since you scanned")}
            <div id="{uid}-changed-body" class="grid gap-3" hidden={folded.has("changed")}>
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
            </div>
          </section>
        {/if}
      </div>

      <div class="grid content-start gap-4">
        <section id="{uid}-ready" class="grid gap-3" aria-labelledby="{uid}-ready-head">
          {@render head("ready", "Ready to fill")}
          <div id="{uid}-ready-body" class="grid gap-3" hidden={folded.has("ready")}>
            {#if !p.ready.length}<p class="text-muted-foreground card">{left ? "No one yet. Answer the questions above, or check the values." : "No one is left to fill from this list."}</p>{/if}
            {#if view === "list" && p.ready.length}
              {@const limit = shown * 4}
              <div class="picker" role="group" aria-label="Choose who to fill">
                <span class="text-muted-foreground mr-auto text-sm" aria-live="polite">{ticked.toLocaleString()} of {p.ready.length.toLocaleString()} chosen</span>
                <Button variant="ghost" size="sm" disabled={busy || ticked === p.ready.length} onclick={() => off.clear()}>Select all</Button>
                <Button variant="ghost" size="sm" disabled={busy || ticked === 0} onclick={() => p.ready.forEach((e) => off.add(e.id))}>Select none</Button>
              </div>
              {#if table}
                <table class="card table">
                  <thead><tr><th scope="col"><span class="sr-only">Fill</span></th><th scope="col">Name</th><th scope="col">What fills</th><th scope="col">Differences</th></tr></thead>
                  <tbody>
                    {#each p.ready.slice(0, limit) as e, i (e.id)}
                      {@const name = e.customer?.name ?? title(e.paper_name)}
                      {@const look = lookLine(e)}
                      <tr class={{ off: off.has(e.id) }}>
                        <td>{@render tickBox(e, name)}</td>
                        <th scope="row"><button type="button" class="open" aria-expanded={opened.has(e.id)} aria-controls="{uid}-d-{e.id}" onclick={() => flip(opened, e.id)}><span class="name">{name}</span><ChevronDown class="chev" size={16} aria-hidden="true" /></button></th>
                        <td class="what">{rowLine(e)}</td>
                        <td class="text-sm">{#if look}{@render dot(i)}{look}{/if}</td>
                      </tr>
                      {#if opened.has(e.id)}
                        <tr class="opened"><td></td><td id="{uid}-d-{e.id}" colspan="3"><div class="more">
                          {#if e.how === "confirmed"}<Chip tone="info">You said same</Chip>{/if}
                          {@render readyBody(e, true)}</div></td></tr>
                      {/if}
                    {/each}
                  </tbody>
                </table>
              {:else}
                <ul class="rows card" aria-labelledby="{uid}-ready-head">
                  {#each p.ready.slice(0, limit) as e, i (e.id)}
                    {@const name = e.customer?.name ?? title(e.paper_name)}
                    {@const look = lookLine(e)}
                    <li class={["row", { off: off.has(e.id) }]}>
                      {@render tickBox(e, name)}
                      <button type="button" class="open" aria-expanded={opened.has(e.id)} aria-controls="{uid}-d-{e.id}" onclick={() => flip(opened, e.id)}>
                        <span class="name">{name}{#if look}{@render dot(i)}{/if}</span>
                        <span class="what">{rowLine(e)}{#if look}<span class="sr-only">. {look}</span>{/if}</span>
                        <ChevronDown class="chev" size={18} aria-hidden="true" />
                      </button>
                      {#if opened.has(e.id)}
                        <div id="{uid}-d-{e.id}" class="more">
                          {#if e.how === "confirmed"}<Chip tone="info">You said same</Chip>{/if}
                          {@render readyBody(e, true)}
                        </div>
                      {/if}
                    </li>
                  {/each}
                </ul>
              {/if}
              {#if p.ready.length > limit}<Button variant="secondary" onclick={() => (shown += 50)}>Show {Math.min(200, p.ready.length - limit)} more</Button>{/if}
            {:else}
              {#each p.ready.slice(0, shown) as e (e.id)}
                <article class="card ready">
                  <div class="flex flex-wrap items-center gap-2"><b class="mr-auto">{e.customer?.name}</b>{#if e.how === "confirmed"}<Chip tone="info">You said same</Chip>{/if}<Button variant="ghost" size="sm" aria-label="Skip {e.customer?.name}" disabled={busy} onclick={() => skip(e)}>Skip</Button></div>
                  {@render readyBody(e, false)}
                </article>
              {/each}
              {#if p.ready.length > shown}<Button variant="secondary" onclick={() => (shown += 50)}>Show 50 more</Button>{/if}
            {/if}
          </div>
        </section>

        {#if p.skipped.length}
          <details class="card">
            <summary class="font-bold">{plural(p.skipped.length, "row")} you skipped</summary>
            <ul class="grid gap-2 pt-3">{#each p.skipped as e (e.id)}<li class="flex flex-wrap items-center gap-2"><span class="min-w-0 flex-1">{e.customer?.name ?? title(e.paper_name)}</span><Button variant="secondary" size="sm" disabled={busy} onclick={() => act(() => scan.fillDecide([{ id: e.id, target: null, state: "open" }]), `${title(e.paper_name)} is back.`)}>Undo skip</Button></li>{/each}</ul>
          </details>
        {/if}
        {#if differing.length}
          <section class="grid gap-3" aria-labelledby="{uid}-differ-head">
            {@render head("differ", "Paper and Nura differ")}
            <div id="{uid}-differ-body" class="grid gap-3" hidden={folded.has("differ")}>
              {#each differing as e (e.id)}
                <article class="card ready"><b>{e.customer?.name ?? title(e.paper_name)}</b>{@render differences(e, true)}</article>
              {/each}
            </div>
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

    <div class="bar" role="group" aria-label="Fill" data-sticky-bar>
      {#if s.customers === 0 && left === 0}
        <!-- Everything is answered, so the scan can go. -->
        <Button size="lg" disabled={busy} onclick={ondiscard}>Finish and remove the pages</Button>
      {:else}
        <Button size="lg" disabled={busy || count === 0} onclick={() => { rest = "later"; keep = false; asking = true; }}>{count ? `Fill ${plural(count, "customer")}` : s.customers ? "No one chosen" : "Nothing to fill yet"}</Button>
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

<Ask bind:open={asking} title="Fill {plural(count, 'customer')}?" detail={applyDetail(pick?.replacing ?? 0)} action="Fill" disabled={busy} onconfirm={apply}>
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
  /* The list takes the whole width, under the questions. */
  @media (min-width: 900px) { .columns:not(.list) { grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); align-items: start; } }
  .part { font-size: 17px; font-weight: 800; padding-inline: 4px; }
  .fold { display: inline-flex; align-items: center; gap: 6px; min-height: 44px; margin-left: -4px; padding-inline: 4px; border-radius: 14px; font: inherit; text-align: left; }
  .fold[aria-expanded="false"] :global(svg) { rotate: -90deg; }
  .fold :global(svg) { flex: none; transition: rotate 0.2s var(--ease-blubber); }
  /* The list: one compact row a customer, twelve or so on a phone screen. */
  .picker { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; padding-inline: 4px; }
  .rows { display: grid; padding: 4px; border-radius: 28px 24px 30px 22px; }
  /* Each row holds its hidden labels. Without a place of their own, WebKit put the checkbox labels far below the
     list, and the page went on blank past the Fill button. */
  .row { position: relative; display: grid; grid-template-columns: 44px minmax(0, 1fr); align-items: center; border-radius: 20px; }
  .row:has(> .open[aria-expanded="true"]) { background: var(--background); }
  .hit { position: relative; display: grid; place-items: center; width: 44px; min-height: 44px; cursor: pointer; }
  .open { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; column-gap: 8px; min-width: 0; min-height: 48px; padding: 4px 10px 4px 2px; border-radius: 16px; text-align: left; }
  .open .name { min-width: 0; overflow: hidden; font-weight: 700; text-overflow: ellipsis; white-space: nowrap; }
  .open .what { grid-column: 1; min-width: 0; overflow: hidden; color: var(--muted-foreground); font-size: 13px; text-overflow: ellipsis; white-space: nowrap; }
  .open :global(.chev) { grid-column: 2; grid-row: 1 / span 2; color: var(--muted-foreground); transition: rotate 0.2s var(--ease-blubber); }
  .open[aria-expanded="true"] :global(.chev) { rotate: 180deg; }
  .off .open, .off .what { color: var(--muted-foreground); }
  .off .name { font-weight: 500; }
  .dot { display: inline-block; flex: none; width: 8px; height: 8px; margin: 0 6px 1px; background: var(--warn); vertical-align: middle; }
  .more { grid-column: 1 / -1; display: grid; gap: 8px; padding: 2px 12px 12px 46px; }
  .more > :global(.chip) { justify-self: start; }
  /* On a wide Mac window: a table. */
  .table { width: 100%; padding: 6px 10px; border-collapse: separate; border-spacing: 0; }
  .table th, .table td { padding: 2px 8px; text-align: left; vertical-align: middle; }
  .table thead th { padding-block: 8px; color: var(--muted-foreground); font-size: 13px; font-weight: 700; }
  .table tbody th { width: 30%; }
  .table td:first-child { width: 44px; padding: 0; }
  .table .open { display: flex; width: 100%; min-height: 40px; padding-inline: 0; gap: 6px; }
  .table .what { color: var(--foreground); font-size: 14px; }
  .table .opened td { padding-bottom: 12px; }
  .table .more { padding: 0; }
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
