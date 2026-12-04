<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { instant } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { history, type Change } from "./api";
  // The change history of one record. It holds names of fields, never their values.
  let { table, id }: { table: string; id: string } = $props();
  const changes = new Loaded(() => history(table, id));
  let first = true;
  $effect(() => {
    void id;
    if (first) first = false;
    else void changes.reload();
  });

  const words: Record<Change["action"], string> = { create: "Added", update: "Changed", trash: "Moved to Trash", restore: "Restored" };
  // Bookkeeping that the app keeps for itself, and columns whose name isn't plain.
  const hidden = ["had_in_force", "was_client", "ever_active", "snapshot_is_current", "source_ref", "source_kind", "permission_refused"];
  const plain: Record<string, string> = { county_fips: "county", cms_contract: "CMS contract", cms_plan: "CMS plan", cms_segment: "CMS segment", zip: "ZIP", is_primary: "main event", review: "review marks", due_date: "due date", document_url: "document link", allowance: "Healthy Options Allowance" };

  function fields(change: Change): string {
    if (change.action !== "update") return "";
    const names = (JSON.parse(change.fields) as string[]).filter((f) => !hidden.includes(f)).map((f) => plain[f] ?? f.replace(/_id$/, "").replaceAll("_", " "));
    return names.length ? names.join(", ") : "no visible field";
  }
</script>

<details class="card">
  <summary class="cursor-pointer font-extrabold">Change history</summary>
  <Section from={changes}>
    {#snippet children(list)}
      {#if list.length === 0}
        <p class="text-muted-foreground mt-3">No changes are recorded for this yet.</p>
      {:else}
        <ol class="mt-3 grid gap-2">
          {#each list as c, i (i)}
            <li>
              <b>{words[c.action]}</b>{#if fields(c)}: {fields(c)}{/if}
              {#if c.undone}<Chip>Undone</Chip>{/if}
              <span class="text-muted-foreground block text-sm">{instant(c.at)}, {c.label}</span>
            </li>
          {/each}
        </ol>
        {#if list.length === 200}<p class="text-muted-foreground mt-3 text-sm">Showing the newest 200 changes.</p>{/if}
      {/if}
    {/snippet}
  </Section>
</details>
