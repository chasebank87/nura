<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { dataAge, matchName, matchReason, matchTone, type Match } from "./api";
  let { match }: { match: Match } = $props();
</script>

<span><Chip tone={matchTone(match.state)}>{matchName(match.state)}</Chip></span>
<span class="text-muted-foreground text-sm">{matchReason(match.reason)}{#if match.dataset}{" "}<span class={match.dataset.old ? "text-[var(--warn)] font-semibold" : ""}>{dataAge(match.dataset)}.</span>{/if}</span>
