<script lang="ts">
  import { goto } from "$app/navigation";
  import { act, asError, explain } from "$lib/app/call";
  import Empty from "$lib/app/Empty.svelte";
  import { plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Button } from "$lib/components/ui/button";
  import { customers, fieldNames, matchText, type CsvPreview } from "$lib/customers/api";

  const uid = $props.id();
  const fields = ["first_name", "last_name", "name", "email", "phone", "address", "zip", "birth_date", "member_id", "join_date", "status", "current_coverage", "notes"];
  let name = $state("");
  let text = $state("");
  let preview = $state<CsvPreview>();
  let also = $state<number[]>([]);
  let problem = $state("");
  let busy = $state(false);
  const count = $derived((preview?.ready ?? 0) + also.length);
  const why: Record<string, string> = { required: "is missing", too_long: "is too long", format: "doesn't look right", future: "is in the future", not_allowed: "isn't a known choice" };

  function explainFile(raw: unknown) {
    const error = asError(raw);
    if (error.code !== "invalid") return explain(error);
    if (error.reason === "too_long") return "This file is too big. Use one up to 10 MB and 20,000 rows.";
    if (error.reason === "required") return "This file has no customer rows.";
    return "This file couldn't be read as CSV. A quoted cell may never end.";
  }

  async function look(mapping: Record<string, number> | null) {
    busy = true;
    problem = "";
    try {
      preview = await customers.csvPreview(text, mapping);
      also = [];
    } catch (raw) {
      problem = explainFile(raw);
      if (!mapping) preview = undefined;
    } finally {
      busy = false;
    }
  }

  async function pick(event: Event & { currentTarget: HTMLInputElement }) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;
    preview = undefined;
    if (file.size > 10 * 1024 * 1024) { problem = "This file is too big. Use one up to 10 MB and 20,000 rows."; return; }
    name = file.name;
    try {
      text = new TextDecoder("utf-8", { fatal: true }).decode(await file.arrayBuffer());
    } catch {
      problem = "This file isn't saved as UTF-8 text. Export it again as CSV UTF-8.";
      return;
    }
    await look(null);
  }

  function map(field: string, column: string) {
    if (!preview) return;
    const next = { ...preview.mapping };
    if (column === "") delete next[field];
    else next[field] = Number(column);
    // A whole name and its parts can't both come from the file.
    if (column !== "") for (const other of field === "name" ? ["first_name", "last_name"] : field.endsWith("_name") ? ["name"] : []) delete next[other];
    void look(next);
  }

  async function run() {
    if (!preview || busy) return;
    busy = true;
    const { mapping } = preview;
    const added = count;
    const receipt = await act(() => customers.csvImport(text, mapping, also), `${plural(added, "customer")} added`);
    busy = false;
    if (receipt) await goto("/customers");
  }
</script>

<Hero title="Import customers" detail={preview ? `${name}, ${plural(preview.total, "row")}` : "Add customers from a CSV file."} trail={[{ label: "Customers", href: "/customers" }, { label: "Import customers" }]}>
  {#snippet actions()}
    <Button variant="secondary" href="/customers">Cancel</Button>
    {#if preview}<Button disabled={busy || count === 0} onclick={run}>Import {plural(count, "row")}</Button>{/if}
  {/snippet}
</Hero>
{#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
<section class="card grid gap-2">
  {#if !preview}<Empty mood="happy" title="Choose a CSV file" detail="The first row must hold column names. Nothing is saved until you check the preview." />{/if}
  <label class="font-semibold" for="{uid}-file">CSV file</label>
  <input id="{uid}-file" type="file" accept=".csv,text/csv" onchange={pick} disabled={busy} />
  <p class="text-muted-foreground text-sm">The file is not changed or kept. Social Security numbers, Medicare IDs and PTC are never read from it, so every new customer starts with PTC unknown.</p>
</section>
{#if preview}
  <div class="split">
    <section class="card grid gap-3">
      <h2>Match columns</h2>
      {#each fields as field (field)}
        <div class="two items-center"><label for="{uid}-{field}">{field === "name" ? "Whole name" : fieldNames[field]}</label>
          <Pick id="{uid}-{field}" value={preview.mapping[field] === undefined ? "" : String(preview.mapping[field])} disabled={busy} onchange={(v) => map(field, v)}
            options={[["", "Not in this file"], ...preview.headers.map((header, i) => [String(i), `${header || `Column ${i + 1}`}${preview!.sample[i] ? `, such as ${preview!.sample[i].slice(0, 30)}` : ""}`] as const)]} /></div>
      {/each}
      <p class="text-muted-foreground text-sm">Each row needs a first or last name, or a whole name. A whole name such as "Abbott, Winifred" or "Winifred Abbott" is split into first and last.</p>
      <p class="text-muted-foreground text-sm">Dates can be 1958-04-12 or 4/12/1958. Status can be lead, prospect, client or inactive.</p>
    </section>
    <section class="card grid gap-4" aria-live="polite">
      <h2>Preview</h2>
      <p class="text-3xl font-extrabold">{preview.ready.toLocaleString()} ready</p>
      {#if preview.duplicates.length}
        <div class="grid gap-2"><h2>{plural(preview.duplicates.length, "likely duplicate")}</h2><p class="text-muted-foreground text-sm">These are left out unless you tick them.</p>
          <div class="flex gap-2"><button type="button" class="pill" onclick={() => (also = preview!.duplicates.map((d) => d.row))}>Tick all</button><button type="button" class="pill" onclick={() => (also = [])}>Untick all</button></div>
          <ul class="grid max-h-72 gap-2 overflow-auto">{#each preview.duplicates as d (d.row)}<li><label class="flex gap-2"><input type="checkbox" checked={also.includes(d.row)} onchange={(e) => (also = e.currentTarget.checked ? [...also, d.row] : also.filter((r) => r !== d.row))} /><span><b>Row {d.row}, {d.name}</b><span class="text-muted-foreground block text-sm">{d.matches[0].id.startsWith("row:") ? `Row ${d.matches[0].id.slice(4)}, ${d.matches[0].name},` : d.matches[0].name} has {matchText(d.matches[0])}.{#if !d.matches[0].id.startsWith("row:")} <a class="underline" href="/customers/{d.matches[0].id}">Open</a>{/if}</span></span></label></li>{/each}</ul></div>
      {/if}
      {#if preview.skipped.length}
        <div class="grid gap-2"><h2>{plural(preview.skipped.length, "row")} skipped</h2>
          <ul class="grid max-h-72 gap-1 overflow-auto text-sm">{#each preview.skipped as s (s.row)}<li>Row {s.row}: {fieldNames[s.field] ?? s.field} {why[s.reason] ?? "needs a check"}.</li>{/each}</ul></div>
      {/if}
    </section>
  </div>
{/if}
