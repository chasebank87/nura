<script lang="ts">
  import { act, call, type Receipt } from "./call";
  import { Button } from "$lib/components/ui/button";

  // Values that still need a check. `marks` is the record's own list.
  let { table, id, marks, names = {} }: { table: "customer" | "policy" | "event"; id: string; marks: unknown; names?: Record<string, string> } = $props();
  // These are answered where they are shown.
  const elsewhere = ["permission", "commission_unverified", "residual_unverified"];
  const open = $derived((JSON.parse(String(marks ?? "[]")) as string[]).filter((m) => !elsewhere.includes(m)));
</script>

{#if open.length}
  <div class="note flex flex-wrap items-center gap-3"><span class="min-w-40 flex-1">Please check: {open.map((m) => names[m] ?? m.replaceAll("_", " ")).join(", ")}.</span>
    <Button variant="secondary" onclick={() => act(() => call<Receipt>("record_reviewed", { table, id }), "Marked as reviewed")}>Mark reviewed</Button></div>
{/if}
