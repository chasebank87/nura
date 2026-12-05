<script lang="ts">
  import { href, type Figure, type Request } from "./api";
  // What a figure did not count, each with its own list.
  let { figure, request }: { figure: Figure; request: Request } = $props();
</script>

{#if figure.estimated?.length}
  <p class="text-muted-foreground text-sm">Includes {figure.estimated.length.toLocaleString()} {figure.estimated.length === 1 ? "policy" : "policies"} estimated from <a class="underline" href="/settings/plan-types">stand-in amounts</a>.</p>
{/if}
{#if figure.left_out.length}
  <p class="text-sm font-semibold text-[var(--warn)]">Left out: {#each figure.left_out as l, i (l.reason)}{i ? ", " : ""}<a class="underline" href={href(request, figure, l.reason)} aria-label="Open the {l.ids.length} {l.label} left out of {figure.label}">{l.ids.length.toLocaleString()} {l.label}</a>{/each}</p>
{/if}
