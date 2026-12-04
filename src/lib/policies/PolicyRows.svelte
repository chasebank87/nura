<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import { day, money } from "$lib/app/format";
  import { stateText, stateTone, type ListedPolicy } from "./api";
  // A short table for a plan or customer page. `name` says which page, so its own column is left out.
  let { policies, name }: { policies: ListedPolicy[]; name: "plan" | "customer" } = $props();
</script>

{#if policies.length === 0}<p class="text-muted-foreground mt-2">No policies yet.</p>
{:else}
  <div class="mt-2 max-h-96 overflow-auto">
    <table class="w-full">
      <thead><tr class="text-muted-foreground text-left text-sm"><th class="py-1 pr-3 font-semibold">{name === "plan" ? "Customer" : "Plan"}</th><th class="pr-3 font-semibold">Status</th><th class="pr-3 font-semibold">Effective</th><th class="text-right font-semibold">Monthly</th></tr></thead>
      <tbody>
        {#each policies as p (p.id)}
          <tr class="border-t"><td class="py-2 pr-3"><a class="font-bold break-words" href="/policies/{p.id}">{name === "plan" ? p.customer_name : p.plan_name}</a></td>
            <td class="pr-3"><Chip tone={stateTone(p)}>{stateText(p)}</Chip></td><td class="pr-3 whitespace-nowrap">{day(p.effective_date)}</td><td class="text-right tabular-nums">{money(p.residual)}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
