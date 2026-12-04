<script lang="ts">
  import type { Snippet } from "svelte";
  let { tone = "plain", children }: { tone?: "plain" | "good" | "warn" | "bad" | "info" | "accent"; children: Snippet } = $props();
</script>

<span class="chip {tone}">{@render children()}</span>

<style>
  .chip { display: inline-flex; align-items: center; border-radius: 99px; padding: 2px 10px; font-size: 12.5px; font-weight: 700; white-space: nowrap; background: var(--secondary); }
  .good { color: var(--good); } .warn { color: var(--warn); } .bad { color: var(--destructive); } .info { color: var(--info); } .accent { color: var(--section); }
</style>
