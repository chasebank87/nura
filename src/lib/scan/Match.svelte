<script lang="ts">
  import { ChevronLeft, ChevronRight, Lock } from "@lucide/svelte";
  import { phone } from "$lib/app/device";
  import Chip from "$lib/app/Chip.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { Input } from "$lib/components/ui/input";
  import { explainScan, scan, type Extra, type Group, type Mode, type Page, type Status, type WordView } from "./api";
  import Columns from "./Columns.svelte";
  import Crop from "./Crop.svelte";
  import { Pictures } from "./pictures.svelte";
  import { choices, meanings, policyChoices, whyLeft } from "./words";

  let { status, mode = "add", reload, onmark, ondone }: {
    status: Status; mode?: Mode; reload: () => Promise<unknown>; onmark: (page: Page) => void; ondone: () => void;
  } = $props();
  // Filling never touches policies, so it asks nothing about them.
  const filling = $derived(mode === "fill");
  // A phone shows one page of columns at a time.
  let shownPage = $state(0);

  const uid = $props.id();
  let drafts = $state<Record<string, (string | null)[]>>({});
  let problems = $state<Record<string, string>>({});
  let busy = $state(false);
  const pictures = new Pictures(8);
  let carriers = $state<Record<string, string>>({});
  let typed = $state<Record<string, { meaning?: string; type?: string }>>({});
  const key = (g: Group, kind: string, w: WordView) => `${g.signature}|${kind}|${w.text}`;
  const meaning = (g: Group, kind: string, w: WordView) => typed[key(g, kind, w)]?.meaning ?? w.meaning;
  const planType = (g: Group, w: WordView) => typed[key(g, "product", w)]?.type ?? w.plan_type;
  const carrier = (g: Group) => carriers[g.signature] ?? g.extra.carrier;
  const policyFields = policyChoices.map(([field]) => field as string);
  const makesPolicies = (g: Group) => !filling && mapping(g).some((f) => f && policyFields.includes(f));
  const asked = (g: Group) => makesPolicies(g) && (!carrier(g).trim() || g.statuses.some((w) => !meaning(g, "status", w)));
  const changed = (g: Group) => !!drafts[g.signature] || carriers[g.signature] !== undefined || Object.keys(typed).some((k) => k.startsWith(`${g.signature}|`));
  // Each page with columns has its own place for them.
  const fitted = $derived(status.pages.filter((p) => p.columns));
  const unsure = $derived(fitted.filter((p) => !p.columns!.sure));
  // A County column only helps fill in missing info, and policies are left out there.
  const addChoices = choices.filter(([field]) => field !== "county");
  const leftOut = $derived(filling ? policyFields : ["county"]);
  const fieldGroups = $derived(filling ? [{ label: "Customer", options: choices }] : [{ label: "Customer", options: addChoices }, { label: "Policy", options: policyChoices }]);
  const types = ["Medicare Advantage", "Prescription Drug Plan", "Medicare Supplement", "Dental", "Vision", "Long-Term Care"];
  $effect(() => {
    for (const p of fitted.slice(0, 6)) void pictures.want(p);
    for (const g of status.groups) for (const w of [...g.statuses, ...g.products]) { const page = w.cut && status.pages.find((p) => p.id === w.spot?.page); if (page) void pictures.want(page); }
  });

  function extra(g: Group): Extra {
    return {
      carrier: carrier(g).trim(),
      statuses: Object.fromEntries(g.statuses.map((w) => [w.text, meaning(g, "status", w)])),
      products: Object.fromEntries(g.products.map((w) => [w.text, { name: meaning(g, "product", w), plan_type: planType(g, w) }])),
    };
  }
  async function fits() {
    if (busy) return;
    busy = true;
    try {
      await scan.columns(unsure.map((p) => p.id));
      await reload();
    } catch (error) {
      problems.columns = explainScan(error);
    } finally {
      busy = false;
    }
  }
  const mapping = (g: Group) => drafts[g.signature] ?? g.mapping;
  const unclear = $derived(status.pages.filter((p) => p.unclear));
  const number = (id: string) => status.pages.findIndex((p) => p.id === id) + 1;

  function set(g: Group, column: number, field: string) {
    const next = [...mapping(g)];
    // A field is used once, so it moves here.
    if (field) next.forEach((f, i) => { if (f === field) next[i] = null; });
    next[column] = field || null;
    drafts[g.signature] = next;
    delete problems[g.signature];
  }

  async function use(g: Group) {
    if (busy) return;
    busy = true;
    try {
      await scan.match(g.signature, mapping(g), makesPolicies(g) ? extra(g) : null);
      // A new column of words has to be asked about before the review.
      const fresh = !!drafts[g.signature];
      delete drafts[g.signature];
      delete carriers[g.signature];
      for (const k of Object.keys(typed)) if (k.startsWith(`${g.signature}|`)) delete typed[k];
      delete problems[g.signature];
      await reload();
      const now = status.groups.find((other) => other.signature === g.signature);
      if (now && fresh && asked(now)) return;
      if (status.groups.every((other) => other.confirmed || other.signature === g.signature)) ondone();
    } catch (error) {
      problems[g.signature] = explainScan(error);
    } finally {
      busy = false;
    }
  }
  const what = (g: Group) => (g.kind === "form" ? "label" : "column");
</script>

{#if unclear.length && phone}
  <section class="note grid gap-2" role="status">
    {#each unclear as p (p.id)}<p>Nura couldn't find the rows on page {number(p.id)}. Turn it or take it again.</p>{/each}
  </section>
{:else if unclear.length}
  <section class="note grid gap-3">
    <div class="flex items-center gap-3"><Nura mood="think" size={62} /><div><h2>I can't tell where the records begin on {plural(unclear.length, "page")}</h2><p class="text-sm">Show me the columns and the lines that start a record. Until then, nothing on {unclear.length === 1 ? "this page" : "these pages"} is added.</p></div></div>
    <div class="flex flex-wrap gap-2">{#each unclear as p (p.id)}<Button variant="secondary" size="sm" onclick={() => onmark(p)}>Mark page {number(p.id)} by hand</Button>{/each}</div>
  </section>
{/if}

{#snippet printed(w: WordView, page: Page | undefined)}
  <span class="min-w-0"><b class="block truncate">{w.text}</b><span class="text-muted-foreground flex flex-wrap items-center gap-x-2 text-sm">{plural(w.count, "line")}{#if w.cut}, cut off{/if}</span>
    {#if w.cut && page && w.spot}{@const url = pictures.get(page)}{#if url}<Crop {page} spot={w.spot} {url} label={w.text} height={30} />{/if}{/if}</span>
{/snippet}

{#if fitted.length}
  <section class="card grid gap-3" class:look={unsure.length > 0}>
    <div class="flex flex-wrap items-center gap-2"><h2 class="mr-auto">Columns on {plural(fitted.length, "page")}</h2>{#if unsure.length}<Chip tone="warn">{plural(unsure.length, "page")} to check</Chip>{:else}<Chip tone="good">All fit</Chip>{/if}</div>
    <p class="text-muted-foreground text-sm">Pages without column names use the columns of the page that has them. Check that each line falls between two columns. Using the matching below says that they do.</p>
    {#if phone}
      {@const p = fitted[Math.min(shownPage, fitted.length - 1)]}
      <Columns page={p} url={pictures.get(p)} number={number(p.id)} />
      {#if fitted.length > 1}<div class="flex items-center justify-between gap-2"><Button variant="secondary" disabled={shownPage === 0} aria-label="Page before" onclick={() => (shownPage -= 1)}><ChevronLeft size={18} aria-hidden="true" /></Button><span class="text-sm">{Math.min(shownPage, fitted.length - 1) + 1} of {Math.min(fitted.length, 6)}</span><Button variant="secondary" disabled={shownPage >= Math.min(fitted.length, 6) - 1} aria-label="Next page" onclick={() => (shownPage += 1)}><ChevronRight size={18} aria-hidden="true" /></Button></div>{/if}
    {:else}
      <ul class="pages">{#each fitted.slice(0, 6) as p (p.id)}<li><Columns page={p} url={pictures.get(p)} number={number(p.id)} /></li>{/each}</ul>
    {/if}
    {#if fitted.length > 6}<p class="text-muted-foreground text-sm">The first 6 of {fitted.length} pages are shown.</p>{/if}
    {#if problems.columns}<p class="problem text-destructive" role="alert">{problems.columns}</p>{/if}
    {#if unsure.length}<div class="flex flex-wrap items-center gap-2"><Button variant="secondary" disabled={busy} onclick={fits}>These columns are right</Button>{#if !phone}{#each unsure.slice(0, 4) as p (p.id)}<Button variant="ghost" size="sm" onclick={() => onmark(p)}>Mark page {number(p.id)} by hand</Button>{/each}{/if}</div>{/if}
  </section>
{/if}

{#each status.groups as g, at (g.signature)}
  <section class="card grid gap-4">
    <div class="flex flex-wrap items-center gap-2">
      <h2 class="mr-auto">{g.kind === "form" ? "Form" : g.kind === "sheet" ? "Spreadsheet print" : "Table"}{status.groups.length > 1 ? ` ${at + 1}` : ""} with {plural(g.records, "record")}</h2>
      {#if g.confirmed && !changed(g) && !asked(g)}<Chip tone="good">Matched</Chip>{:else if g.remembered}<Chip tone="info">Remembered from last time</Chip>{/if}
    </div>
    {#if g.remembered && !g.confirmed}<p class="text-muted-foreground text-sm">You matched a printout with these {what(g)}s before. Check that it still fits.</p>{/if}
    {#if filling}<p class="text-sm">Match the columns that identify people (name, birth date, phone, address, ZIP) and the ones you want to fill.</p>{/if}
    <div class="rows">
      {#each g.headings as heading, i (i)}
        <div class="line" class:locked={g.secret[i]}>
          <div class="min-w-0"><label class="font-bold" for="{uid}-{at}-{i}">{heading}</label>
            <p class="text-muted-foreground truncate text-sm">{g.secret[i] ? "Hidden" : g.samples[i].length ? g.samples[i].join(" · ") : "Empty"}</p></div>
          {#if g.secret[i]}
            <p id="{uid}-{at}-{i}" class="secret"><Lock size={15} aria-hidden="true" /><span>Looks like a Social Security number or Medicare ID, so it is not read. Add it on the customer's page.</span></p>
          {:else}
            <Pick id="{uid}-{at}-{i}" class="pick" disabled={busy} value={leftOut.includes(mapping(g)[i] ?? "") ? "" : (mapping(g)[i] ?? "")} options={[["", "Leave this out"]]} groups={fieldGroups} onchange={(v) => set(g, i, v)} />
          {/if}
        </div>
      {/each}
    </div>
    {#if makesPolicies(g)}
      <div class="ask">
        <label class="grid max-w-sm gap-1 font-bold" for="{uid}-{at}-carrier">Carrier of these policies
          <Input id="{uid}-{at}-carrier" value={carrier(g)} maxlength={200} autocomplete="off" placeholder="As it should read on every policy" oninput={(e) => (carriers[g.signature] = e.currentTarget.value)} /></label>
        {#if g.statuses.length}
          <div class="grid gap-1.5"><h3 class="font-bold">What the status words mean</h3>
            <ul class="words">
              {#each g.statuses as w (w.text)}
                {@const page = status.pages.find((p) => p.id === w.spot?.page)}
                <li class="word" class:open={!meaning(g, "status", w)}>
                  {@render printed(w, page)}
                  <Pick aria-label="Meaning of {w.text}" value={meaning(g, "status", w)} options={[["", "Choose"], ...meanings]} onchange={(v) => (typed[key(g, "status", w)] = { ...typed[key(g, "status", w)], meaning: v })} />
                </li>
              {/each}
            </ul>
            <p class="text-muted-foreground text-sm">An active policy whose effective date is still to come shows as Scheduled.</p></div>
        {/if}
        {#if g.products.length}
          <div class="grid gap-1.5"><h3 class="font-bold">Products</h3>
            <ul class="words">
              {#each g.products as w (w.text)}
                {@const page = status.pages.find((p) => p.id === w.spot?.page)}
                <li class="word pair">
                  {@render printed(w, page)}
                  <span class="flex gap-1.5"><Input class="h-8 min-w-0" aria-label="Name of {w.text}" value={meaning(g, "product", w)} maxlength={200} autocomplete="off" oninput={(e) => (typed[key(g, "product", w)] = { ...typed[key(g, "product", w)], meaning: e.currentTarget.value })} />
                  <Pick aria-label="Plan type of {w.text}" value={planType(g, w)} options={[["", "Type not set"], ...[...new Set([...types, planType(g, w)])].filter(Boolean).map((t) => [t, t] as const)]} onchange={(v) => (typed[key(g, "product", w)] = { ...typed[key(g, "product", w)], type: v })} /></span>
                </li>
              {/each}
            </ul>
            <p class="text-muted-foreground text-sm">A cut-off product keeps the text you leave here. It is never completed for you.</p></div>
        {/if}
      </div>
    {/if}
    {#if problems[g.signature]}<p class="problem text-destructive" role="alert">{problems[g.signature]}</p>{/if}
    <div class="use flex flex-wrap items-center gap-3"><Button disabled={busy || (asked(g) && !drafts[g.signature])} onclick={() => use(g)}>{g.confirmed && !changed(g) && !asked(g) ? "Keep this matching" : "Use this matching"}</Button><span class="text-muted-foreground text-sm">A {what(g)} that is left out enters no customer.{g.confirmed && changed(g) ? " A changed matching takes approvals back, so you look at those records again." : ""}</span></div>
  </section>
{/each}

{#if status.left_out.length}
  <details class="card">
    <summary class="font-bold">{plural(status.left_out.length, "line")} made no record</summary>
    <p class="text-muted-foreground mt-2 text-sm">Every line that isn't in a record is here, so nobody gets lost. If a person is in this list, mark that page by hand.</p>
    <ul class="mt-3 grid max-h-80 gap-1.5 overflow-auto text-sm">{#each status.left_out as l, i (i)}<li class="flex flex-wrap gap-x-3"><span class="text-muted-foreground">Page {number(l.page) || "?"}, {whyLeft[l.why]}:</span><span class="break-words">{l.text}</span></li>{/each}</ul>
  </details>
{/if}

<style>
  .rows { display: grid; gap: 6px; }
  .look { box-shadow: inset 0 0 0 2px var(--warn); }
  .line { display: grid; grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr); gap: 16px; align-items: center; padding: 7px 14px; border-radius: 20px; background: var(--background); }
  .ask { display: grid; gap: 16px; padding: 16px; border-radius: 24px; background: var(--section-soft); }
  .words { display: grid; grid-template-columns: repeat(auto-fill, minmax(300px, 1fr)); gap: 6px; }
  .word { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 10px; align-items: center; padding: 7px 10px 7px 14px; border-radius: 18px; background: var(--card); }
  .word.pair { grid-template-columns: minmax(0, 0.7fr) minmax(0, 1.5fr); }
  .word.open { box-shadow: inset 0 0 0 2px var(--warn); }
  .words:has(.pair) { grid-template-columns: repeat(auto-fill, minmax(400px, 1fr)); }
  .pages { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 12px; }
  .secret { display: flex; gap: 8px; align-items: center; font-size: 13px; font-weight: 600; color: var(--warn); }
  summary { cursor: pointer; }
  /* A phone: each column is a card, its choice the whole width, and the button too. */
  @media (max-width: 700px) {
    .line { grid-template-columns: minmax(0, 1fr); gap: 8px; padding: 12px 14px; border-radius: 22px; }
    .line :global(.pick) { min-height: 44px; font-size: 16px; width: 100%; }
    .use :global([data-slot="button"]) { width: 100%; }
    .words, .words:has(.pair) { grid-template-columns: minmax(0, 1fr); }
  }
</style>
