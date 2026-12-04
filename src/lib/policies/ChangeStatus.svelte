<script lang="ts">
  import Ask from "$lib/app/Ask.svelte";
  import { act, asError, changed, explain, type Row } from "$lib/app/call";
  import { todayText } from "$lib/app/format";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { policies, stateName, type Policy, type PolicyStatus } from "./api";

  let { policy, open = $bindable() }: { policy: Policy; open: boolean } = $props();
  const uid = $props.id();
  const all: PolicyStatus[] = ["pending", "active", "cancelled", "ended"];
  let to = $state<PolicyStatus | "">("");
  let start = $state("");
  let end = $state("");
  let reason = $state("");
  let problem = $state("");
  const r = $derived(policy.record);
  const corrections = $derived(all.filter((s) => s !== r.status && !policy.moves.includes(s)));
  const correcting = $derived(to !== "" && !policy.moves.includes(to));
  // A policy that hasn't started is cancelled without any coverage.
  const unstarted = $derived(r.status === "pending" || r.state === "scheduled");
  const needsStart = $derived(to === "active" || (to === "ended" && !r.effective_date));
  const needsEnd = $derived(to === "cancelled" || to === "ended");
  const needsReason = $derived(correcting || (to === "cancelled" && !unstarted));
  const missing = $derived(to === "" || (needsStart && !start) || (needsEnd && !end) || (needsReason && !reason.trim()));

  $effect(() => {
    if (!open) return;
    to = "";
    start = r.effective_date ?? "";
    end = r.end_date ?? "";
    reason = problem = "";
  });

  async function save() {
    problem = "";
    const fields: Row = { reason: reason || null };
    if (needsStart) fields.effective_date = start;
    if (needsEnd) fields.end_date = end;
    try {
      const receipt = await policies.status(r.id, to, fields, r.version);
      await act(async () => receipt, `Status is ${stateName(to)}`);
      return true;
    } catch (raw) {
      const error = asError(raw);
      problem = error.code === "invalid" && error.field === "end_date" && error.reason === "order" ? "The last coverage date is before the effective date."
        : error.code === "invalid" && error.reason === "future" ? "That date hasn't come yet. Edit the policy and set its last coverage date, and it will end by itself." : explain(error);
      if (error.code === "conflict") changed.dispatchEvent(new Event("change"));
      return false;
    }
  }
</script>

<Ask bind:open title="Change status" detail="It is {stateName(r.state)} now." action="Change status" danger={to === "cancelled"} disabled={missing} onconfirm={save}>
  <div class="flex flex-wrap gap-1.5" role="group" aria-label="New status">
    {#each policy.moves as s (s)}<button type="button" class="pill" aria-pressed={to === s} onclick={() => (to = s)}>{stateName(s)}</button>{/each}
  </div>
  <details>
    <summary>Correct a mistake</summary>
    <div class="mt-2 flex flex-wrap gap-1.5" role="group" aria-label="Corrections">
      {#each corrections as s (s)}<button type="button" class="pill" aria-pressed={to === s} onclick={() => (to = s)}>{stateName(s)}</button>{/each}
    </div>
  </details>
  {#if needsStart}<div class="grid gap-1.5"><Label for="{uid}-start">Effective date</Label><Input id="{uid}-start" type="date" bind:value={start} required /></div>{/if}
  {#if needsStart && start > todayText()}<p class="text-sm">It will show as Scheduled until then.</p>{/if}
  {#if needsEnd}<div class="grid gap-1.5"><Label for="{uid}-end">{to === "cancelled" && unstarted ? "Cancellation date" : "Last coverage date"}</Label><Input id="{uid}-end" type="date" bind:value={end} required /></div>{/if}
  {#if to === "cancelled" && unstarted}<p class="text-sm">This policy never started, so no coverage period is created.</p>{/if}
  {#if to === "pending"}<p class="text-sm">A pending policy has no coverage, so its last coverage date is cleared.</p>{/if}
  {#if to !== ""}<div class="grid gap-1.5"><Label for="{uid}-reason">{correcting ? "Correction reason" : "Reason"}{#if !needsReason}<span class="text-muted-foreground font-normal">(optional)</span>{/if}</Label><Input id="{uid}-reason" bind:value={reason} maxlength={500} /></div>{/if}
  {#if problem}<p class="text-destructive text-sm" role="alert">{problem}</p>{/if}
</Ask>
