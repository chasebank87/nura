<script lang="ts">
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, changed, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { here, ios } from "$lib/app/device";
  import { bytes, day, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { cms, cmsDownload, cmsFiles, figureNames, salesYear, type ChosenFiles, type CmsFilesPreview, type Dataset, type Files, type ImportPreview } from "$lib/plans/api";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  import { Switch } from "$lib/components/ui/switch";
  import { failureText, FILES, HOST, lossText, outcomeText, PAGES, progressText, when, type DownloadStatus, type Progress, type Review } from "$lib/plans/download";
  import { page } from "$app/state";
  import { counties, type State } from "$lib/customers/api";

  const sets = new Loaded(cms.datasets);
  const uid = $props.id();
  const thisYear = Number(todayText().slice(0, 4));
  let year = $state(salesYear(todayText()));
  let release = $state("");
  let chosen = $state<{ plans?: FileList; areas?: FileList; regions?: FileList }>({});
  // The checked text is what gets imported, even if the file on disk changes meanwhile.
  let files = $state.raw<Files>();
  let preview = $state.raw<ImportPreview>();
  let checkedYear = $state(0);
  let busy = $state(false);
  let problem = $state("");
  let asking = $state(false);
  const MAX = 64 * 1024 * 1024;

  const fileNames: Record<string, string> = { plans: "Plan file", areas: "Service area file", regions: "Region file" };
  const reasons: Record<string, string> = {
    other_year: "a different plan year", plan_id: "a contract, plan or segment ID that isn't valid", empty_name: "no plan name or carrier", long_name: "a name that is too long",
    kind: "a kind other than advantage or drug", premium: "a premium that isn't an amount", repeated_plan: "a plan listed twice, so neither row is used",
    column_count: "the wrong number of columns", text_encoding: "text that isn't saved as CSV UTF-8", unreadable: "text that couldn't be read",
    plan_not_listed: "a plan that isn't in the plan file", county: "a county code that isn't valid", region: "a region that isn't in the region file", county_and_region: "both a county and a region",
  };

  /** The stored files with their sizes, or the source names when no file list was kept. */
  function sourceText(d: Dataset) {
    const files = Array.isArray(d.files) ? d.files : [];
    if (files.length === 0) return d.source;
    return files.map((f) => (typeof f.size === "number" ? `${f.name} (${bytes(f.size)})` : f.name)).join(", ");
  }

  // The opt-in download. It stays off until the user agrees to what it requests.
  let download = $state.raw<DownloadStatus>();
  let downloadAsking = $state(false);
  let downloadBusy = $state(false);
  let downloadNote = $state("");
  let downloadProblem = $state("");
  let reviewAsking = $state(false);
  let reviewing = $state.raw<Review>();

  async function loadDownload() {
    try {
      download = await cmsDownload.status();
    } catch (error) {
      downloadProblem = explain(asError(error));
    }
  }
  void loadDownload();

  async function turnDownload(on: boolean) {
    if (on) return void (downloadAsking = true);
    try {
      download = await cmsDownload.turn(false);
      downloadNote = "The download is off. Your plan data stays.";
    } catch (error) {
      downloadProblem = explain(asError(error));
    }
  }

  // The check runs in the foreground, so the page says what it is doing.
  let step = $state.raw<Progress | null>(null);
  let stepTimer: ReturnType<typeof setInterval> | undefined;
  function follow(on: boolean) {
    clearInterval(stepTimer);
    step = null;
    if (on) stepTimer = setInterval(() => void cmsDownload.progress().then((p) => (step = p)).catch(() => {}), 1000);
  }
  $effect(() => () => clearInterval(stepTimer));

  // iPhone and iPad keep the plans of some states only (owner decision 8).
  let states = $state.raw<State[]>([]);
  let adding = $state("");
  if (ios) void counties().then((all) => (states = all)).catch(() => {});
  const stateName = (fips: string) => states.find((s) => s.fips === fips)?.name ?? fips;
  const listed = (codes: string[]) => (codes.length === 0 ? "none yet" : codes.map(stateName).join(", "));
  async function keepStates(more: string[]) {
    try {
      download = await cmsDownload.states(more);
      return true;
    } catch (error) {
      downloadProblem = explain(asError(error));
      return false;
    }
  }
  async function addState(fips: string) {
    if (!fips || !download || download.more.includes(fips)) return;
    if (!(await keepStates([...download.more, fips]))) return;
    adding = "";
    if (download.on) void checkNow(true);
  }
  // Compare plans sends ?add=<state> when it has no plans for a county in another state.
  const asked = page.url.searchParams.get("add");
  if (ios && asked) {
    void (async () => {
      await loadDownload();
      if (!download) return;
      if (!download.more.includes(asked) && !download.states?.includes(asked)) await keepStates([...download.more, asked]);
      if (download.on) void checkNow(true);
      else downloadAsking = true;
    })();
  }

  async function checkNow(manual: boolean) {
    downloadBusy = true;
    downloadNote = downloadProblem = "";
    follow(true);
    try {
      const done = await cmsDownload.check(manual);
      download = done.status;
      downloadNote = outcomeText(done);
      if (done.imported.length > 0) changed.dispatchEvent(new Event("change"));
    } catch (error) {
      downloadProblem = explain(asError(error));
    } finally {
      downloadBusy = false;
      follow(false);
    }
  }

  async function agree() {
    try {
      download = await cmsDownload.turn(true);
    } catch (error) {
      downloadProblem = explain(asError(error));
      return true;
    }
    // A phone asked for plan data now, so it doesn't wait for the weekly check.
    void checkNow(ios);
    return true;
  }

  async function acceptReview() {
    const year = reviewing?.year;
    if (!year) return true;
    downloadBusy = true;
    downloadNote = downloadProblem = "";
    try {
      const done = await cmsDownload.accept(year);
      download = done.status;
      downloadNote = outcomeText(done);
      changed.dispatchEvent(new Event("change"));
    } catch (error) {
      downloadProblem = `${explain(asError(error))} Your earlier data is still there.`;
    } finally {
      downloadBusy = false;
    }
    return true;
  }

  async function dismissReview(year: number) {
    try {
      download = await cmsDownload.dismiss(year);
      downloadNote = "Nura kept your current data.";
    } catch (error) {
      downloadProblem = explain(asError(error));
    }
  }

  // CMS files. Rust keeps the paths, and the page only holds tokens.
  let cmsYear = $state(salesYear(todayText()));
  let landscape = $state<ChosenFiles | null>(null);
  let pbp = $state<ChosenFiles | null>(null);
  let cmsPreview = $state.raw<CmsFilesPreview>();
  let cmsBusy = $state(false);
  let cmsProblem = $state("");
  let cmsAsking = $state(false);
  const SHOWN = 12;

  const fileLabel = { landscape: "The Landscape file", pbp: "The PBP benefits file" } as const;
  const refusals: Record<string, string> = {
    unreadable: "couldn't be read. Download it again and try once more.",
    too_large: "is larger than 200 MB, so Nura didn't open it.",
    unzips_too_large: "would unzip to more than 1.5 GB, so Nura didn't open it.",
    unsafe_path: "has a file that would unzip outside its folder, so Nura didn't open it.",
    too_many_files: "has too many files, so Nura didn't open it.",
  };
  const leftOutReasons: Record<string, string> = {
    employer: "employer plans", other_year: "another plan year", plan_id: "a contract, plan or segment ID that isn't valid",
    empty_name: "no plan name or carrier", long_name: "a name that is too long", column_count: "the wrong number of columns",
    unreadable: "text that couldn't be read",
  };

  function refusedText(r: CmsFilesPreview["refused"][number]) {
    if (r.reason === "wrong_year") return `${fileLabel[r.file]} is for ${r.year}, not ${cmsPreview?.year}. Choose the ${cmsPreview?.year} files or change the plan year.`;
    if (r.reason === "not_found" && r.file === "landscape") return "This isn't a CMS Landscape zip. Nura looked for a Landscape CSV file in it.";
    if (r.reason === "not_found") return "This isn't a CMS PBP benefits zip. Nura looked for pbp_Section_A.txt in it.";
    if (r.reason === "year_unknown") return "Nura can't tell which plan year this PBP benefits file is for. Choose the zip as CMS publishes it, or a folder that still has its dictionary file with the year in its name.";
    if (r.reason === "missing_columns") return `${fileLabel[r.file]} is missing these columns: ${r.columns.join(", ")}.`;
    return `${fileLabel[r.file]} ${refusals[r.reason] ?? "can't be used."}`;
  }

  function resetCms() {
    cmsPreview = undefined;
    cmsProblem = "";
  }

  async function choose(which: "landscape" | "pbp", folder: boolean) {
    try {
      const picked = await cmsFiles.pick(folder);
      if (!picked) return;
      if (which === "landscape") landscape = picked;
      else pbp = picked;
      resetCms();
    } catch (error) {
      cmsProblem = explain(asError(error));
    }
  }

  async function checkCms() {
    resetCms();
    if (!landscape) return void (cmsProblem = ios ? "Choose a Landscape zip." : "Choose a Landscape zip or folder.");
    cmsBusy = true;
    try {
      cmsPreview = await cmsFiles.preview(cmsYear, landscape.token, pbp?.token ?? null);
    } catch (error) {
      cmsProblem = explain(asError(error));
    } finally {
      cmsBusy = false;
    }
  }

  async function runCms() {
    if (!cmsPreview || !landscape) return false;
    try {
      const done = await cmsFiles.run(cmsPreview.year, landscape.token, pbp?.token ?? null);
      resetCms();
      landscape = pbp = null;
      changed.dispatchEvent(new Event("change"));
      toast.success(`${done.year} plan data imported, ${plural(done.plans, "plan")}`);
      return true;
    } catch (error) {
      cmsProblem = `${explain(asError(error))} Your earlier data is still there.`;
      return true;
    }
  }

  function reset() {
    files = preview = undefined;
    problem = "";
  }

  async function check(event: SubmitEvent) {
    event.preventDefault();
    reset();
    const [p, a, r] = [chosen.plans?.[0], chosen.areas?.[0], chosen.regions?.[0]];
    if (!p || !a) return void (problem = "Choose a plan file and a service area file.");
    if (p.size + a.size + (r?.size ?? 0) > MAX) return void (problem = "These files are larger than 64 MB together.");
    busy = true;
    try {
      const read = async (f: File) => ({ name: f.name, text: await f.text() });
      const loaded = { plans: await read(p), areas: await read(a), regions: r ? await read(r) : null };
      preview = await cms.preview(loaded, year);
      checkedYear = year;
      files = loaded;
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  async function run() {
    if (!files) return false;
    try {
      const done = await cms.run(files, checkedYear, release);
      reset();
      changed.dispatchEvent(new Event("change"));
      toast.success(`${checkedYear} plan data imported, ${plural(done.plans, "plan")}`);
      return true;
    } catch (error) {
      problem = `${explain(asError(error))} Your earlier data is still there.`;
      return true;
    }
  }
</script>

<Hero title="Plan data" />
<SettingsNav />
<Section from={sets}>
  {#snippet children(rows)}
    <section class="card">
      <h2>On {here}</h2>
      {#if rows.length === 0}<Empty mood="happy" title="No plan data yet" detail="Import CMS data so Nura can match plans to customers' counties." />{/if}
      <ul class="mt-2 grid gap-3">
        {#each rows as s (s.plan_year)}
          <li class="flex flex-wrap items-center gap-2">
            <span class="min-w-56 flex-1"><b>{s.plan_year} plan data</b>
              <span class="text-muted-foreground block text-sm break-words">{#if s.dataset.origin === "download"}Downloaded from cms.gov on {day(s.dataset.imported_on)}: {sourceText(s.dataset)}.{:else}Imported {day(s.dataset.imported_on)} from {sourceText(s.dataset)}.{/if} Release: {s.dataset.release ?? "not set"}. {plural(s.plans, "plan")}, {plural(s.counties, "county", "counties")}.{#if s.dataset.origin === "csv"} Only names, carriers and premiums.{:else if !s.dataset.pbp} No PBP data, so benefit figures are unknown.{/if}</span></span>
            <Chip tone={s.dataset.old ? "warn" : "good"}>{s.dataset.old ? `${plural(s.dataset.months, "month")} old` : "Ready"}</Chip>
          </li>
        {/each}
      </ul>
      {#if rows.length > 0 && !rows.some((s) => s.plan_year === salesYear(todayText()))}<p class="note mt-3">There is no data for {salesYear(todayText())}.</p>{/if}
    </section>
  {/snippet}
</Section>
<section class="card grid grid-cols-1 gap-4" aria-labelledby="{uid}-download">
  <div class="flex items-start gap-3">
    <div class="flex-1">
      <h2 id="{uid}-download">Download from cms.gov</h2>
      <p>Nura can get the public Medicare plan files from {HOST} itself. It is off until you turn it on. Nothing about your customers is sent.</p>
    </div>
    <Switch id="{uid}-download-on" aria-label="Download Medicare plan files from cms.gov" checked={download?.on ?? false} disabled={!download || downloadBusy} onCheckedChange={turnDownload} />
  </div>
  {#if download?.on}
    <p class="text-muted-foreground text-sm">Nura checks once a week when it opens. It looks for this year's files, and from September 1 for next year's too. A new release is imported only if it keeps everything your current data has. Otherwise Nura asks you first.</p>
    <p class="text-sm" aria-live="polite">Last checked: {when(download.checked_at)}. Last successful check: {when(download.succeeded_at)}.</p>
    {#if download.failure}<p class="note bad" role="alert">{failureText(download.failure)} Your plan data is unchanged.</p>{/if}
    <div class="flex flex-wrap items-center gap-3">
      <Button variant="secondary" disabled={downloadBusy} onclick={() => checkNow(true)}>{downloadBusy ? "Checking" : "Check now"}</Button>
      {#if downloadBusy}<span class="text-muted-foreground text-sm" role="status">{step ? `${progressText(step)}. ` : ""}Downloading can take a few minutes. Keep Nura open until it is done.</span>{/if}
    </div>
  {/if}
  {#if download?.states}
    {@const d = download}
    <div class="grid gap-2">
      <p>On {here}, Nura downloads the full files and keeps only the plans sold in the states where your customers live, so they take less room. States kept: {listed(d.states ?? [])}.</p>
      {#if d.more.length}
        <ul class="flex flex-wrap gap-2" aria-label="States you added">{#each d.more as fips (fips)}<li class="flex items-center gap-1"><Chip>{stateName(fips)}</Chip><Button variant="ghost" size="sm" disabled={downloadBusy} aria-label="Stop adding {stateName(fips)}" onclick={() => keepStates(d.more.filter((m) => m !== fips))}>Remove</Button></li>{/each}</ul>
        <p class="text-muted-foreground text-sm">Plans already downloaded stay until the next release.</p>
      {/if}
      <div class="flex flex-wrap items-end gap-2">
        <div class="grid gap-1.5"><Label for="{uid}-state">Also keep a state</Label>
          <Pick id="{uid}-state" bind:value={adding} disabled={downloadBusy} options={[["", "Choose a state"], ...states.filter((s) => !d.states?.includes(s.fips)).map((s) => [s.fips, s.name] as const)]} /></div>
        <Button variant="secondary" disabled={!adding || downloadBusy} onclick={() => addState(adding)}>Add state</Button>
      </div>
    </div>
  {/if}
  {#if downloadNote}<p role="status">{downloadNote}</p>{/if}
  {#if downloadProblem}<p class="note bad" role="alert">{downloadProblem}</p>{/if}
  {#if download?.on}
    {#each download.reviews as r (r.year)}
      <div class="grid gap-2 rounded-xl border p-3" role="status">
        <h3>The {r.year} release {r.release} needs your review</h3>
        <p>{lossText(r.losses)} Your current {r.year} data is still in use.</p>
        <p class="text-muted-foreground text-sm">The new release has {plural(r.preview.plans, "plan")} in {plural(r.preview.counties, "county", "counties")}.{#if !r.preview.pbp} It has no PBP benefit figures.{/if}</p>
        <div class="flex flex-wrap gap-2">
          <Button variant="secondary" disabled={downloadBusy} onclick={() => { reviewing = r; reviewAsking = true; }}>Use the new release</Button>
          <Button variant="ghost" disabled={downloadBusy} onclick={() => dismissReview(r.year)}>Keep current data</Button>
        </div>
      </div>
    {/each}
  {/if}
  {#if reviewing}
    {@const r = reviewing}
    <Ask bind:open={reviewAsking} title="Use the {r.year} release {r.release}?" detail="Nura downloads it again and replaces your {r.year} data as a whole. {lossText(r.losses)}" action="Replace data" onconfirm={acceptReview} />
  {/if}
</section>
<Ask bind:open={downloadAsking} title="Download plan files from cms.gov?" action="Turn on" onconfirm={agree}>
  <div class="grid gap-2 text-sm">
    <p>Nura will connect only to <b>{HOST}</b> over HTTPS, and ask for:</p>
    <ul class="list-disc pl-5">{#each [...PAGES, ...FILES] as item (item)}<li>{item}</li>{/each}</ul>
    <p>The requests hold no customer data: no names, ZIP codes, counties or plan choices. Nura checks once a week when it opens, and when you select Check now. You can turn it off at any time, and your plan data stays.</p>
  </div>
</Ask>
<section class="card grid grid-cols-1 gap-4">
  <div>
    <h2>Import CMS files</h2>
    <p>Use the Landscape zip and the PBP benefits zip that CMS publishes for a plan year. {ios ? "Pick each zip as downloaded." : "You can pick each zip as downloaded or a folder with its files unzipped."} The PBP file is optional. Without it, benefit figures like copays and extras are unknown.</p>
  </div>
  <div class="grid gap-1.5 sm:max-w-56"><Label for="{uid}-cms-year">Plan year</Label>
    <Pick id="{uid}-cms-year" bind:value={() => String(cmsYear), (v) => (cmsYear = Number(v))} onchange={resetCms} options={[-1, 0, 1].map((n) => [String(thisYear + n), String(thisYear + n)] as const)} /></div>
  <div class="grid gap-4 grid-cols-[repeat(auto-fit,minmax(min(100%,260px),1fr))]">
    {#each [["landscape", "Landscape file", landscape], ["pbp", "PBP benefits file (optional)", pbp]] as const as [which, label, chosen] (which)}
      <div class="grid content-start gap-2">
        <span class="font-bold">{label}</span>
        <span class="text-muted-foreground text-sm break-words" aria-live="polite">{chosen ? `${chosen.folder ? "Folder" : "File"}: ${chosen.name}` : "Nothing chosen"}</span>
        <div class="flex flex-wrap gap-2">
          <Button variant="secondary" size="sm" disabled={cmsBusy} onclick={() => choose(which, false)}>Choose zip</Button>
          <!-- iPhone and iPad have no folder picker, so they take a zip only. -->
          {#if !ios}<Button variant="secondary" size="sm" disabled={cmsBusy} onclick={() => choose(which, true)}>Choose folder</Button>{/if}
          {#if which === "pbp" && chosen}<Button variant="ghost" size="sm" disabled={cmsBusy} onclick={() => { pbp = null; resetCms(); }}>Remove</Button>{/if}
        </div>
      </div>
    {/each}
  </div>
  {#if cmsProblem}<p class="note bad" role="alert">{cmsProblem}</p>{/if}
  <div class="flex flex-wrap items-center gap-3">
    <Button variant="secondary" disabled={cmsBusy || !landscape} onclick={checkCms}>{cmsBusy ? "Reading files" : "Check files"}</Button>
    {#if cmsBusy}<span class="text-muted-foreground text-sm" role="status">This can take a minute for a full year.</span>{/if}
  </div>
</section>
{#if cmsPreview}
  {@const p = cmsPreview}
  <section class="card grid gap-3" role="status">
    <h2>{p.ready ? `Ready to import for ${p.year}` : "These files can't be imported"}</h2>
    {#each p.refused as r (r.file + r.reason)}<p class="note bad">{refusedText(r)}</p>{/each}
    {#if p.refused.length === 0}
      <p>{p.files.map((f) => `${f.name} (${bytes(f.size)})`).join(", ")}. {p.year_found ? `Plan year ${p.year_found}.` : ""} {p.release ? `Release ${p.release}.` : ""}</p>
      {#if p.plans === 0}<p class="note bad">No plan row passed the checks.</p>{/if}
      <p>{plural(p.plans, "plan")} in {plural(p.counties, "county", "counties")}. {plural(p.snp_plans, "is a Special Needs Plan", "are Special Needs Plans")}. {plural(p.drug_plans, "is a drug plan", "are drug plans")}.</p>
      {#if p.types.length > 0}
        <ul class="flex flex-wrap gap-2">{#each p.types as t (t.plan_type)}<li><Chip>{t.plan_type}: {t.plans.toLocaleString()}</Chip></li>{/each}</ul>
      {/if}
      {#if !p.pbp}<p class="note">No PBP file, so deductibles, copays, drug tiers and extras will be unknown.</p>
      {:else}<p>The PBP file has benefits for {plural(p.pbp_plans, "of these plans", "of these plans")}.</p>{/if}
      {#if p.plans_without_area > 0}<p class="note">{plural(p.plans_without_area, "plan")} will show as unknown, because none of its counties matched.</p>{/if}
      {#if p.left_out.length > 0}
        <h3>Left out</h3>
        <ul class="grid gap-1">{#each p.left_out as x (x.file + x.reason)}<li>{x.file === "pbp" ? plural(x.count, x.reason === "column_count" ? "PBP row" : "plan") : plural(x.count, "Landscape row")} with {leftOutReasons[x.reason] ?? "another problem"}.</li>{/each}</ul>
      {/if}
      {#if p.unmatched.length > 0}
        <h3>Counties that didn't match</h3>
        <p class="text-muted-foreground text-sm">Nura never guesses a county. Plans keep their other counties.{#if p.unmatched.some((u) => u.territory)} Nura has no county list for Puerto Rico or the other territories.{/if}</p>
        <ul class="grid gap-1">{#each p.unmatched.slice(0, SHOWN) as u (u.state + u.county)}<li>{u.county}, {u.state}: {plural(u.rows, "row")}{u.territory ? ", a territory" : ""}</li>{/each}</ul>
        {#if p.unmatched.length > SHOWN}<p class="text-muted-foreground text-sm">And {plural(p.unmatched.length - SHOWN, "more county", "more counties")}.</p>{/if}
      {/if}
      {#if p.missing.length > 0}
        <h3>Figures that will be unknown</h3>
        <p class="text-muted-foreground text-sm">The files don't have the columns these need.</p>
        <ul class="grid gap-1 break-words">{#each p.missing as m (m.figure)}<li>{figureNames[m.figure] ?? m.figure}: {m.file} has no {m.columns.join(", ")}</li>{/each}</ul>
      {/if}
      {#if p.windows_1252.length > 0}<p class="text-muted-foreground text-sm break-words">Read as Windows-1252 text: {p.windows_1252.join(", ")}.</p>{/if}
    {/if}
    {#if p.ready}<div><Button onclick={() => (cmsAsking = true)}>Import</Button></div>{:else}<p>Your data is unchanged.</p>{/if}
  </section>
  <Ask bind:open={cmsAsking} title={p.replaces ? `Replace ${p.year} plan data?` : `Import ${p.year} plan data?`}
    detail={p.replaces ? `The current data has ${plural(p.replaces, "plan")}. It will be replaced as a whole. This can't be undone, but you can import the old files again.` : "Nothing in your catalog changes."}
    action={p.replaces ? "Replace data" : "Import data"} onconfirm={runCms} />
{/if}
<form class="card grid grid-cols-1 gap-4" onsubmit={check}>
  <div>
    <h2>Import CSV files in Nura's layout</h2>
    <p>Use spreadsheets saved as CSV with the columns listed below. These hold only plan names, carriers and premiums. For files from CMS, use Import CMS files above.</p>
  </div>
  <div class="two">
    <div class="grid gap-1.5"><Label for="{uid}-year">Plan year</Label>
      <Pick id="{uid}-year" bind:value={() => String(year), (v) => (year = Number(v))} onchange={reset} options={[-1, 0, 1].map((n) => [String(thisYear + n), String(thisYear + n)] as const)} /></div>
    <div class="grid gap-1.5"><Label for="{uid}-release">Release <span class="text-muted-foreground font-normal">(optional)</span></Label><Input id="{uid}-release" bind:value={release} maxlength={100} placeholder="October release" /></div>
  </div>
  <div class="grid gap-4 grid-cols-[repeat(auto-fit,minmax(min(100%,220px),1fr))]">
    <div class="grid content-start gap-1.5"><Label for="{uid}-plans">Plan file</Label><input id="{uid}-plans" class="max-w-full rounded-full text-sm focus-visible:outline-2 file:mr-2 file:rounded-full file:bg-secondary file:px-3 file:py-1.5 file:font-bold" type="file" accept=".csv,text/csv" bind:files={chosen.plans} onchange={reset} />
      <details class="text-muted-foreground text-sm"><summary>Columns</summary>plan_year, contract_id, plan_id, segment_id, plan_name, carrier, kind, monthly_premium</details></div>
    <div class="grid content-start gap-1.5"><Label for="{uid}-areas">Service area file</Label><input id="{uid}-areas" class="max-w-full rounded-full text-sm focus-visible:outline-2 file:mr-2 file:rounded-full file:bg-secondary file:px-3 file:py-1.5 file:font-bold" type="file" accept=".csv,text/csv" bind:files={chosen.areas} onchange={reset} />
      <details class="text-muted-foreground text-sm"><summary>Columns</summary>contract_id, plan_id, segment_id, county_fips, and region_code for regional drug plans</details></div>
    <div class="grid content-start gap-1.5"><Label for="{uid}-regions">Region file <span class="text-muted-foreground font-normal">(optional)</span></Label><input id="{uid}-regions" class="max-w-full rounded-full text-sm focus-visible:outline-2 file:mr-2 file:rounded-full file:bg-secondary file:px-3 file:py-1.5 file:font-bold" type="file" accept=".csv,text/csv" bind:files={chosen.regions} onchange={reset} />
      <details class="text-muted-foreground text-sm"><summary>Columns</summary>region_code, county_fips</details></div>
  </div>
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  <div><Button type="submit" variant="secondary" disabled={busy}>{busy ? "Checking" : "Check files"}</Button></div>
</form>
{#if preview}
  <section class="card grid gap-3" role="status">
    <h2>{preview.ready ? `Ready to import for ${checkedYear}` : "These files can't be imported"}</h2>
    {#each preview.missing as m (m.file)}<p class="note bad">{fileNames[m.file]} has a layout this app doesn't know. Missing or repeated columns: {m.headers.join(", ")}.</p>{/each}
    {#if preview.missing.length === 0 && preview.plans === 0}<p class="note bad">No plan row passed the checks.</p>
    {:else if preview.missing.length === 0 && preview.areas === 0}<p class="note bad">No service area row passed the checks.</p>{/if}
    {#if preview.missing.length === 0}<p>{plural(preview.plans, "plan")}, {plural(preview.counties, "county", "counties")}, {plural(preview.areas, "service area entry", "service area entries")}.</p>{/if}
    {#if preview.plans_without_area > 0}<p class="note">{plural(preview.plans_without_area, "plan")} will show as unknown, because no complete service area is in the files.</p>{/if}
    {#if preview.problems.length > 0}
      <h2>Rows left out</h2>
      <ul class="grid gap-1">{#each preview.problems as x (x.file + x.reason)}<li>{fileNames[x.file]}: {plural(x.count, "row")} with {reasons[x.reason] ?? "another problem"}. {x.lines[0] ? `${x.count > x.lines.length ? "First lines" : "Lines"} ${x.lines.join(", ")}.` : ""}</li>{/each}</ul>
    {/if}
    {#if preview.ready}<div><Button onclick={() => (asking = true)}>Import</Button></div>{:else}<p>Your data is unchanged.</p>{/if}
  </section>
  <Ask bind:open={asking} title={preview.replaces ? `Replace ${checkedYear} plan data?` : `Import ${checkedYear} plan data?`}
    detail={preview.replaces ? `The current data has ${plural(preview.replaces, "plan")}. It will be replaced as a whole. This can't be undone, but you can import the old files again.` : "Nothing in your catalog changes."}
    action={preview.replaces ? "Replace data" : "Import data"} onconfirm={run} />
{/if}
