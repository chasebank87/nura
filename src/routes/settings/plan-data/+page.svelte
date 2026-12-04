<script lang="ts">
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, changed, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { cms, salesYear, type Files, type ImportPreview } from "$lib/plans/api";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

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
      <h2>On this Mac</h2>
      {#if rows.length === 0}<Empty mood="happy" title="No plan data yet" detail="Without it, every plan match is unknown." />{/if}
      <ul class="mt-2 grid gap-3">
        {#each rows as s (s.plan_year)}
          <li class="flex flex-wrap items-center gap-2">
            <span class="min-w-56 flex-1"><b>{s.plan_year} plan data</b>
              <span class="text-muted-foreground block text-sm break-words">Imported {day(s.dataset.imported_on)} from {s.dataset.source}. Release: {s.dataset.release ?? "not set"}. {plural(s.plans, "plan")}, {plural(s.counties, "county", "counties")}.</span></span>
            <Chip tone={s.dataset.old ? "warn" : "good"}>{s.dataset.old ? `${plural(s.dataset.months, "month")} old` : "Ready"}</Chip>
          </li>
        {/each}
      </ul>
      {#if rows.length > 0 && !rows.some((s) => s.plan_year === salesYear(todayText()))}<p class="note mt-3">There is no data for {salesYear(todayText())}.</p>{/if}
    </section>
  {/snippet}
</Section>
<form class="card grid gap-4" onsubmit={check}>
  <div>
    <h2>Import files</h2>
    <p>Use spreadsheets saved as CSV with the columns listed below. A file straight from CMS has other columns, so Nura refuses it and names the ones it needs.</p>
  </div>
  <div class="two">
    <div class="grid gap-1.5"><Label for="{uid}-year">Plan year</Label>
      <select id="{uid}-year" class="select" bind:value={year} onchange={reset}>{#each [-1, 0, 1] as n (n)}<option value={thisYear + n}>{thisYear + n}</option>{/each}</select></div>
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
