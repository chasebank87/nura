<script lang="ts">
  import type { Form } from "$lib/app/form.svelte";
  import { Label } from "$lib/components/ui/label";
  import { untrack } from "svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import { counties, countyText, zipCounties } from "./api";
  import { suggest } from "./county";
  // The state comes first, so two counties with one name can't be confused.
  let { form }: { form: Form } = $props();
  const uid = $props.id();
  const states = new Loaded(counties);
  let picked = $state<string>();
  const saved = $derived(String(form.values.county_fips ?? ""));
  const state_ = $derived(picked ?? saved.slice(0, 2));
  const options = $derived(states.data?.find((s) => s.fips === state_)?.counties ?? []);
  const place = (fips: string) => countyText(states.data, fips);

  let found = $state<{ zip: string; codes: string[] }>();
  // The county this form filled in by itself, which a new ZIP may replace.
  let suggested = "";
  const zip = $derived(String(form.values.zip ?? "").trim());
  const first = untrack(() => zip);
  let typed = false;
  $effect(() => {
    const asked = zip;
    typed ||= asked !== first;
    if (!/^\d{5}(-\d{4})?$/.test(asked)) { found = undefined; return; }
    const timer = setTimeout(async () => {
      const codes = await zipCounties(asked).catch(() => null);
      if (!codes || asked !== String(form.values.zip ?? "").trim()) return;
      found = { zip: asked, codes };
      // Opening a saved customer changes nothing. Only a typed ZIP fills the county in.
      if (!typed) return;
      const next = suggest(codes, String(form.values.county_fips ?? ""), suggested);
      if (next === null) return;
      suggested = next;
      picked = undefined;
      form.values.county_fips = next;
    }, 150);
    return () => clearTimeout(timer);
  });
  const others = $derived(found?.codes.filter((c) => c !== saved) ?? []);
  const told = $derived.by(() => {
    if (!found) return "Choose the state, then the county. A five-digit ZIP suggests one.";
    if (found.codes.length === 0) return `No county is known for ${found.zip}. Choose the state, then the county, or leave it unknown.`;
    if (found.codes.length === 1) return saved === found.codes[0] ? `${found.zip} is in ${place(saved)}. You can change it. ZIP areas come from the 2010 census.` : `${found.zip} is in ${place(found.codes[0])}.`;
    return `${found.zip} can be in ${found.codes.length} counties. ${found.codes.includes(saved) ? "You can change it." : "Choose one."}`;
  });
  const error = $derived(form.errors.county_fips);
</script>

<div class="two">
  <div class="grid gap-1.5">
    <Label for="{uid}-state">State</Label>
    <select id="{uid}-state" class="select" value={state_} disabled={!states.data} onchange={(e) => { picked = e.currentTarget.value; form.values.county_fips = ""; }}>
      <option value="">Unknown</option>
      {#each states.data ?? [] as s (s.fips)}<option value={s.fips}>{s.name}</option>{/each}
    </select>
  </div>
  <div class="grid gap-1.5">
    <Label for="{uid}-county">County</Label>
    <select id="{uid}-county" class="select" bind:value={form.values.county_fips} disabled={!state_ || !states.data} aria-invalid={!!error} aria-describedby="{uid}-note">
      <option value="">Unknown</option>
      {#if saved && !options.some(([code]) => code === saved)}<option value={saved}>Saved code {saved}</option>{/if}
      {#each options as [code, name] (code)}<option value={code}>{name}</option>{/each}
    </select>
    <p id="{uid}-note" class="text-sm" class:text-destructive={error || states.problem} class:text-muted-foreground={!error && !states.problem}>
      {error || (states.problem && `The county list didn't load. ${states.problem}`) || told}
    </p>
  </div>
</div>
{#if others.length}
  <div class="flex flex-wrap gap-1.5" role="group" aria-label="Counties for {found?.zip}">
    {#each others as code (code)}<button type="button" class="pill bg-secondary!" onclick={() => { picked = undefined; suggested = ""; form.values.county_fips = code; }}>Use {place(code)}</button>{/each}
  </div>
{/if}
