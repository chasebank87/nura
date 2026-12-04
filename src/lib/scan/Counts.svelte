<script lang="ts">
  import { plural } from "$lib/app/format";
  import type { Totals } from "./api";
  let { totals: t }: { totals: Totals } = $props();
  const left = $derived(t.open + t.approved);
  const sum = $derived(t.added + t.updated + t.skipped + left);
  const l = $derived(t.lines);
  const lines = $derived(l.records + l.left + l.unclear + l.unread + l.typed + l.dismissed);
  const policies = $derived(t.policies_added + t.policies_updated + t.policies_none);
</script>

<dl class="facts">
  <dt>Pages read</dt><dd>{t.read.toLocaleString()} of {t.pages.toLocaleString()}</dd>
  {#if t.unread}<dt>Pages without text</dt><dd>{t.unread.toLocaleString()}</dd>{/if}
  {#if l.printed}
    <dt class="total">Printed lines</dt><dd class="total">{l.printed.toLocaleString()}</dd>
    <dt>In records</dt><dd>{l.records.toLocaleString()}</dd>
    {#if l.left}<dt>Headings, titles and notes</dt><dd>{l.left.toLocaleString()}</dd>{/if}
    {#if l.typed}<dt>Not read, typed by you</dt><dd>{l.typed.toLocaleString()}</dd>{/if}
    {#if l.dismissed}<dt>Not read, nothing on them</dt><dd>{l.dismissed.toLocaleString()}</dd>{/if}
    {#if l.unread}<dt class="open">Not read, no decision</dt><dd class="open">{l.unread.toLocaleString()}</dd>{/if}
    {#if l.unclear}<dt class="open">On pages that are unclear</dt><dd class="open">{l.unclear.toLocaleString()}</dd>{/if}
  {/if}
  <dt class="total">Records found</dt><dd class="total">{t.found.toLocaleString()}{t.people < t.found ? `, ${plural(t.people, "person", "people")}` : ""}</dd>
  <dt>Added</dt><dd>{t.added.toLocaleString()}</dd>
  <dt>Updated</dt><dd>{t.updated.toLocaleString()}</dd>
  <dt>Skipped</dt><dd>{t.skipped.toLocaleString()}</dd>
  <dt>Left</dt><dd>{left.toLocaleString()}</dd>
  {#if policies}
    <dt class="total">Policies added</dt><dd class="total">{t.policies_added.toLocaleString()}</dd>
    {#if t.policies_updated}<dt>Policies updated</dt><dd>{t.policies_updated.toLocaleString()}</dd>{/if}
    {#if t.policies_none}<dt>Lines without a policy</dt><dd>{t.policies_none.toLocaleString()}</dd>{/if}
  {/if}
</dl>
<p class="text-muted-foreground text-sm" class:problem={sum !== t.found || lines !== l.printed}>{sum !== t.found || lines !== l.printed ? "These numbers don't add up. Go back to review and check." : l.unread || l.unclear ? `Every printed line is listed. ${plural(l.unread + l.unclear, "line")} still ${l.unread + l.unclear === 1 ? "needs" : "need"} a decision.` : l.printed ? "Every printed line is accounted for, and the records add up." : "Added, updated, skipped and left add up to the records found."}</p>

<style>
  .facts { row-gap: 5px; }
  .total { margin-top: 7px; font-weight: 800; }
  dt.total { color: var(--foreground); }
  .open { color: var(--warn); }
</style>
