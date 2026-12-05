<script lang="ts">
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { statuses } from "$lib/customers/api";
  import Nura from "$lib/nura/Nura.svelte";
  import Counts from "./Counts.svelte";
  import type { Status } from "./api";

  let { status, busy, problem, onadd, onback }: {
    status: Status; busy: boolean; problem: string; onadd: (status: string, keep: boolean, end: boolean) => void; onback: () => void;
  } = $props();

  const uid = $props.id();
  let kind = $state("lead");
  let keep = $state(false);
  const t = $derived(status.totals);
  const left = $derived(t.open);
  const unclear = $derived(status.pages.filter((p) => p.unclear).length);
  // Pages that gave no records yet must not go away unasked.
  const lines = $derived(t.lines.unread);
  const pending = $derived(t.waiting + t.unread + unclear + lines);
  const people = $derived(t.people < t.found);
  let rest = $state<"later" | "end">("later");
  const end = $derived((left === 0 && pending === 0) || rest === "end");
</script>

<div class="split">
  <section class="card grid gap-4">
    <h2>{t.approved ? (people ? `Add ${plural(t.people_approved, "approved person", "approved people")} on ${plural(t.approved, "line")}` : `Add ${plural(t.approved, "approved record")}`) : "Nothing is approved yet"}</h2>
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
    <label class="grid gap-1.5 font-semibold" for="{uid}-status">New customers start as
      <select id="{uid}-status" class="select" bind:value={kind}>{#each statuses as [key, label] (key)}<option value={key}>{label}</option>{/each}</select></label>
    <p class="text-muted-foreground text-sm">A status that was read from the page stays. Permission to Contact (PTC) starts as unknown. Amounts of policies stay unknown, and coverage that is in force makes its customer a client. Adding is one step, and you can undo it until Nura locks.</p>
    {#if left || pending}
      <fieldset class="grid gap-2"><legend class="mb-2 font-semibold">{[left ? `${plural(left, "record")} with no decision` : "", lines ? `${plural(lines, "printed line")} that couldn't be read` : "", t.waiting ? `${plural(t.waiting, "page")} not read yet` : "", t.unread ? `${plural(t.unread, "page")} with no text` : "", unclear ? `${plural(unclear, "page")} that ${unclear === 1 ? "is" : "are"} unclear` : ""].filter(Boolean).join(", ")}</legend>
        <label class="choice"><input type="radio" name="{uid}-rest" value="later" bind:group={rest} /><span><b>Keep the rest for later</b><br /><span class="text-muted-foreground text-sm">The scan stays here, encrypted.</span></span></label>
        <label class="choice"><input type="radio" name="{uid}-rest" value="end" bind:group={rest} /><span><b>Finish without the rest</b><br /><span class="text-muted-foreground text-sm">Nothing more is added, the pages go away, and the scan is not complete.</span></span></label></fieldset>
    {/if}
    {#if end}
      <label class="choice" for="{uid}-keep"><input id="{uid}-keep" type="checkbox" class="tick" bind:checked={keep} /><span><b>Keep the pages as documents</b><br /><span class="text-muted-foreground text-sm">They are kept encrypted. Numbers that look like a Social Security number or Medicare ID, and the Healthy Options Allowance column, are painted over where the app found them, so look through pages that weren't read. Otherwise the pictures and the read text are removed.</span></span></label>
    {/if}
    <div class="flex flex-wrap gap-2">
      <Button disabled={busy || (!end && t.approved === 0)} onclick={() => onadd(kind, end && keep, end)}>{t.approved ? `Add ${(people ? t.people_approved : t.approved).toLocaleString()}${end ? " and finish" : ""}` : "Finish without adding"}</Button>
      <Button variant="secondary" onclick={onback}>Back to review</Button>
    </div>
  </section>
  <section class="card grid gap-3"><div class="flex items-center gap-3"><Nura mood={left ? "think" : "happy"} size={64} /><h2>So far</h2></div><Counts totals={t} /></section>
</div>

<style>
  .choice { display: flex; gap: 12px; align-items: start; padding: 12px 14px; border-radius: 20px; background: var(--background); }
  .choice input[type="radio"] { width: 20px; height: 20px; margin-top: 2px; flex: none; accent-color: var(--section); }
</style>
