<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { day, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { groups, names, reports, standings, type Name, type Request } from "$lib/reports/api";
  import EmailReport from "$lib/reports/EmailReport.svelte";
  import { fromReport } from "$lib/reports/email";
  import ExportPdf from "$lib/reports/ExportPdf.svelte";
  import { chosenYear, isSeason, latest, seasonDays } from "$lib/reports/seasons";
  import View from "$lib/reports/View.svelte";

  const uid = $props.id();
  const query = $derived(page.url.searchParams);
  const name = $derived<Name>(names.find(([key]) => key === query.get("report"))?.[0] ?? "overview");
  const today = todayText();
  const year = Number(today.slice(0, 4));
  function monthsBack(n: number): string {
    const date = new Date(year, Number(today.slice(5, 7)) - 1 - n, 1);
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-01`;
  }
  const presets: [string, string, string][] = [
    ["This year so far", `${year}-01-01`, today], ["Last year", `${year - 1}-01-01`, `${year - 1}-12-31`], ["Last 12 months", monthsBack(11), today],
  ];
  const date = (key: string, other: string) => { const text = query.get(key) ?? ""; return /^\d{4}-\d{2}-\d{2}$/.test(text) ? text : other; };
  // An AEP or OEP is one year's window, never typed dates.
  const season = $derived(isSeason(name) ? name : null);
  const request = $derived<Request>(season ? { report: name, ...seasonDays(season, chosenYear(season, query.get("from"), today)), group: null, status: null } : {
    report: name, from: date("from", presets[0][1]), to: date("to", today),
    group: name === "mix" ? (groups.find(([key]) => key === query.get("group"))?.[0] ?? "plan_type") : null,
    status: name === "mix" ? (standings.find(([key]) => key === query.get("status"))?.[0] ?? "in_force") : null,
  });
  const chosen = $derived(Number(request.from.slice(0, 4)));
  // Moving into a window starts at its latest year. Moving out of one starts at this year so far.
  function choose(key: Name) {
    if (isSeason(key)) set({ report: key, ...seasonDays(key, latest(key, today)) });
    else set(season ? { report: key, from: presets[0][1], to: today } : { report: key });
  }

  function set(change: Partial<Request>) {
    const next = { ...request, ...change };
    const to = new URLSearchParams({ report: next.report, from: next.from, to: next.to });
    if (next.report === "mix") { to.set("group", next.group ?? "plan_type"); to.set("status", next.status ?? "in_force"); }
    void goto(`?${to}`, { replaceState: true, keepFocus: true, noScroll: true });
  }
  // A half-typed date never replaces a whole one.
  const typed = (key: "from" | "to", value: string) => /^\d{4}-\d{2}-\d{2}$/.test(value) && Number(value.slice(0, 4)) > 1900 && set({ [key]: value });
</script>

<Hero title="Reports" detail={season === "aep" ? `AEP ${chosen}. Sold ${day(request.from, "long")} to ${day(request.to, "long")}, starting ${day(`${chosen + 1}-01-01`, "long")}.` : season === "oep" ? `OEP ${chosen}. Sold ${day(request.from, "long")} to ${day(request.to, "long")}.` : `${day(request.from, "long")} to ${day(request.to, "long")}`} mood="think" prop="glass">
  {#snippet actions()}<EmailReport base={fromReport(request)} /><ExportPdf save={() => reports.pdf(request)} what="The PDF has this report's figures and how each is calculated." />{/snippet}
</Hero>

<nav class="flex flex-wrap gap-1.5" aria-label="Reports">
  {#each names as [key, label] (key)}<button type="button" class="pill" aria-pressed={name === key} onclick={() => choose(key)}>{label}</button>{/each}
</nav>
{#if !season}<div class="flex flex-wrap items-end gap-2">
  <div class="flex flex-wrap gap-1.5" role="group" aria-label="Period">
    {#each presets as [label, from, to] (label)}<button type="button" class="pill" aria-pressed={request.from === from && request.to === to} onclick={() => set({ from, to })}>{label}</button>{/each}
  </div>
  <div class="grid gap-1"><Label for="{uid}-from">From</Label><Input id="{uid}-from" type="date" class="w-40" max={today} value={request.from} onchange={(e) => typed("from", e.currentTarget.value)} /></div>
  <div class="grid gap-1"><Label for="{uid}-to">To</Label><Input id="{uid}-to" type="date" class="w-40" value={request.to} onchange={(e) => typed("to", e.currentTarget.value)} /></div>
  {#if name === "mix"}
    <div class="grid gap-1"><Label for="{uid}-group">Group by</Label><Pick id="{uid}-group" class="w-36!" value={request.group ?? ""} options={groups} onchange={(v) => set({ group: v })} /></div>
    <div class="grid gap-1"><Label for="{uid}-status">Policies</Label><Pick id="{uid}-status" class="w-36!" value={request.status ?? ""} options={standings} onchange={(v) => set({ status: v })} /></div>
  {/if}
</div>{/if}

{#key JSON.stringify(request)}<View {request} />{/key}
