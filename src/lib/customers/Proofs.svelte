<script lang="ts">
  import { act, type Row } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { day } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { contact, list, type PlanType } from "./api";
  let { customer, proofs, planTypes }: { customer: string; proofs: Row[]; planTypes: PlanType[] } = $props();
  const scope = (json: unknown) => list(json).map((id) => planTypes.find((t) => t.id === id)?.name ?? "Removed plan type").join(", ");
</script>

<section class="card grid gap-3">
  <div class="flex items-center gap-2"><h2 class="flex-1">Scope of Appointment (SOA)</h2><Button size="sm" variant="secondary" href="/customers/{customer}/proof">Add SOA</Button></div>
  {#if proofs.length === 0}<p class="text-muted-foreground">None recorded.</p>{/if}
  <ul class="grid gap-3">
    {#each proofs as p (p.id)}
      <li class="grid gap-1">
        <span class="flex flex-wrap items-center gap-2"><b>{p.date ? day(String(p.date)) : "Date unknown"}</b>{#if !p.date}<Chip tone="warn">Needs review</Chip>{/if}</span>
        <span class="text-muted-foreground text-sm">{scope(p.plan_type_ids) || "Plan types unknown"}{#if p.document_id}, <a class="underline" href="/documents/{p.document_id}">{p.document_name}</a>{/if}</span>
        <span class="flex gap-2"><Button size="sm" variant="ghost" href="/customers/{customer}/proof?id={p.id}">{p.date ? "Edit" : "Review"}</Button><Button size="sm" variant="ghost" onclick={() => act(() => contact.removeProof(String(p.id)), "SOA moved to Trash")}>Delete</Button></span>
      </li>
    {/each}
  </ul>
</section>
