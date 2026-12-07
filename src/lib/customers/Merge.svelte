<script lang="ts">
  import { ios } from "$lib/app/device";
  import { bio } from "$lib/vault/api";
  import { MediaQuery } from "svelte/reactivity";
  import { goto } from "$app/navigation";
  import { act, asError, explain } from "$lib/app/call";
  import { day, plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { explain as explainVault, vault } from "$lib/vault/api";
  import { consent, countyName, customers, fieldNames, secretName, statusName, type MergePreview, type Preview, type Record_, type State } from "./api";
  import FreshCheck from "./FreshCheck.svelte";

  let { preview, states }: { preview: MergePreview; states: State[] } = $props();
  const status = new Loaded(vault.status);
  const touch = $derived(!!status.data?.touch_enabled && !!status.data.touch_available);
  type Side = "keep" | "other" | "both";
  let picked = $state<Record<string, Side>>({});
  let busy = $state(false);
  let problem = $state("");
  const rows = $derived([...preview.fields, ...(preview.permission ? ["permission"] : [])]);
  const strict = (r: Record_) => ["bad", "warn", "good"].indexOf(consent(r as never).tone);

  // An empty side gives way to a filled one, and the stricter permission wins until the user chooses.
  function choice(field: string): Side | undefined {
    if (picked[field]) return picked[field];
    if (field === "permission") return strict(preview.keep) <= strict(preview.other) ? "keep" : "other";
    const secret = preview.protected.find((p) => p.field === field);
    if (secret) return secret.keep === null ? "other" : undefined;
    if (preview.keep[field] === null) return "other";
    if (preview.other[field] === null) return "keep";
    return undefined;
  }
  const all = $derived([...rows, ...preview.protected.map((p) => p.field as string)]);
  const open = $derived(all.filter((f) => !choice(f)));
  // A phone has no room for two columns of values, so each field stacks its two choices.
  const phone = new MediaQuery("max-width: 700px");
  const moves = $derived(preview.protected.some((p) => choice(p.field) === "other"));

  function show(r: Record_, field: string): string {
    if (field === "permission") return consent(r as never).text;
    const value = r[field];
    if (value === null || value === undefined || value === "") return "Not set";
    if (field === "birth_date" || field === "join_date") return day(String(value));
    if (field === "status") return statusName(String(value));
    if (field === "county_fips") return countyName(states, value) ?? `Code ${value}`;
    return String(value);
  }
  const links = (p: Preview) => [plural(p.policies, "policy", "policies"), plural(p.tasks, "task"), plural(p.activities, "activity", "activities"), plural(p.attendance, "event entry", "event entries"), plural(p.documents_kept + p.documents_removed, "document")].join(", ");

  async function merge(passphrase: string | null) {
    if (busy || open.length) return;
    busy = true;
    problem = "";
    const { keep, other } = preview;
    const choices = Object.fromEntries(all.map((f) => [f, choice(f)!]));
    try {
      const receipt = await act(async () => {
        try {
          return await customers.merge(keep, other, choices, passphrase);
        } catch (raw) {
          const error = asError(raw);
          const vaultCodes = ["wrong_passphrase", "wait", "damaged"];
          problem = error.code.startsWith("touch") || vaultCodes.includes(error.code) ? explainVault(error) : explain(error);
          throw raw;
        }
      }, "Customers merged");
      if (receipt) await goto(`/customers/${keep.id}`);
    } finally {
      busy = false;
    }
  }
</script>

<Hero title="Are these the same person?" detail="Pick what to keep. You can undo this until you lock." trail={[{ label: "Customers", href: "/customers" }, { label: preview.keep.name, href: `/customers/${preview.keep.id}` }, { label: "Merge" }]}>
  {#snippet actions()}
    <Button variant="secondary" href="/customers/{preview.other.id}">Not the same</Button>
    {#if !moves}<Button disabled={busy || open.length > 0} onclick={() => merge(null)}>{busy ? "Merging" : "Merge"}</Button>{/if}
  {/snippet}
</Hero>
{#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
{#snippet option(field: string, side: Side, title: string, value: string)}
  <label class="option"><input type="radio" name={field} checked={choice(field) === side} onchange={() => (picked[field] = side)} />
    <span class="min-w-0"><span class="text-muted-foreground block text-xs font-bold">{title}</span><span class="block whitespace-pre-wrap break-words">{value}</span></span></label>
{/snippet}
{#if phone.current}
<section class="card grid gap-4">
  <p class="text-sm">Keeping <a class="font-bold underline" href="/customers/{preview.keep.id}">{preview.keep.name}</a>. Merging in <a class="font-bold underline" href="/customers/{preview.other.id}">{preview.other.name}</a>.</p>
  {#each rows as field (field)}
    <fieldset class="field">
      <legend class="font-bold">{fieldNames[field]}{#if !choice(field)}<span class="text-destructive ml-2 text-sm">Choose one</span>{/if}</legend>
      {@render option(field, "keep", `Keeping, ${preview.keep.name}`, show(preview.keep, field))}
      {@render option(field, "other", `Merging in, ${preview.other.name}`, show(preview.other, field))}
      {#if field === "notes" && preview.keep.notes && preview.other.notes}{@render option("notes", "both", "Both", "Keep both notes")}{/if}
    </fieldset>
  {/each}
  {#each preview.protected as p (p.field)}
    <fieldset class="field">
      <legend class="font-bold">{secretName(p.field)}{#if !choice(p.field)}<span class="text-destructive ml-2 text-sm">Choose one</span>{/if}</legend>
      {@render option(p.field, "keep", `Keeping, ${preview.keep.name}`, p.keep === null ? "Leave empty" : `Ends in ${p.keep}`)}
      {@render option(p.field, "other", `Merging in, ${preview.other.name}`, `Ends in ${p.other}`)}
    </fieldset>
  {/each}
  <div class="field"><b>Linked</b>
    <p class="text-sm"><span class="text-muted-foreground font-bold">{preview.keep.name}:</span> {links(preview.keep_links)}</p>
    <p class="text-sm"><span class="text-muted-foreground font-bold">{preview.other.name}:</span> {links(preview.other_links)}</p>
  </div>
</section>
{:else}
<section class="card overflow-x-auto">
  <table>
    <thead><tr><td></td><th scope="col">Keeping <a class="underline" href="/customers/{preview.keep.id}">{preview.keep.name}</a></th><th scope="col">Merging in <a class="underline" href="/customers/{preview.other.id}">{preview.other.name}</a></th></tr></thead>
    <tbody>
      {#each rows as field (field)}
        <tr><th scope="row">{fieldNames[field]}{#if !choice(field)}<span class="text-destructive block text-sm">Choose one</span>{/if}</th>
          {#each ["keep", "other"] as const as side (side)}<td><label class="flex gap-2"><input type="radio" name={field} checked={choice(field) === side} onchange={() => (picked[field] = side)} /><span class="whitespace-pre-wrap break-words">{show(preview[side], field)}</span></label></td>{/each}
        </tr>
        {#if field === "notes" && preview.keep.notes && preview.other.notes}<tr><td></td><td colspan="2"><label class="flex gap-2"><input type="radio" name="notes" checked={choice("notes") === "both"} onchange={() => (picked.notes = "both")} />Keep both notes</label></td></tr>{/if}
      {/each}
      {#each preview.protected as p (p.field)}
        <tr><th scope="row">{secretName(p.field)}{#if !choice(p.field)}<span class="text-destructive block text-sm">Choose one</span>{/if}</th>
          <td><label class="flex gap-2"><input type="radio" name={p.field} checked={choice(p.field) === "keep"} onchange={() => (picked[p.field] = "keep")} />{p.keep === null ? "Leave empty" : `Ends in ${p.keep}`}</label></td>
          <td><label class="flex gap-2"><input type="radio" name={p.field} checked={choice(p.field) === "other"} onchange={() => (picked[p.field] = "other")} />Ends in {p.other}</label></td></tr>
      {/each}
      <tr><th scope="row">Linked</th><td>{links(preview.keep_links)}</td><td>{links(preview.other_links)}</td></tr>
    </tbody>
  </table>
</section>
{/if}
{#if moves}
  <section class="card grid max-w-lg gap-2"><h2>Confirm it's you</h2><p>This moves a protected value, so it needs {!ios ? "your fingerprint or passphrase" : touch ? `${bio.name} or your passphrase` : "your passphrase"}.</p>
    {#if open.length}<p class="text-muted-foreground">First choose one side for: {open.map((f) => fieldNames[f]).join(", ")}.</p>{:else}<FreshCheck {touch} {busy} problem="" action="Merge" check={merge} />{/if}</section>
{/if}
<div class="note flex items-center gap-3"><Nura mood="happy" size={56} /><p>{preview.keep.name} keeps every linked record from both. {preview.other.name} goes to Trash.{#if preview.keep.do_not_contact || preview.other.do_not_contact} Do Not Contact stays on.{/if}</p></div>

<style>
  table { width: 100%; border-collapse: collapse; }
  th { text-align: left; padding: 10px 8px; vertical-align: top; }
  td { padding: 10px 8px; vertical-align: top; }
  tbody tr { border-top: 1px solid var(--secondary); }
  .field { display: grid; gap: 8px; min-width: 0; }
  .field + .field { padding-top: 14px; border-top: 1px solid var(--secondary); }
  legend { margin-bottom: 8px; }
  .option { display: flex; align-items: flex-start; gap: 10px; padding: 10px 14px; border-radius: 20px; background: var(--background); }
  .option:has(:checked) { background: var(--section-soft); }
  .option input { margin-top: 4px; flex: none; }
</style>
