<script lang="ts">
  import { here } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import type { Mode } from "./api";
  // No page is read before this. `choose` is false when the user already said what the list is for.
  let { busy, mode = $bindable("add"), choose = true, onstart }: { busy: boolean; mode?: Mode; choose?: boolean; onstart: (mode: Mode) => void } = $props();
  let sure = $state(false);
  const uid = $props.id();
  const kinds: [Mode, string, string][] = [
    ["add", "Add new customers", "Scan a list of people who aren't in Nura yet."],
    ["fill", "Fill in missing info", "Scan a list of people you have. Nura fills only empty fields."],
  ];
</script>

<section class="card grid justify-items-center gap-4 px-6 py-8 text-center">
  <Nura mood="wave" prop="glass" size={130} />
  {#if choose}
    <fieldset class="kinds">
      <legend class="sr-only">What is the list for?</legend>
      {#each kinds as [key, label, detail] (key)}
        <label class="kind" class:on={mode === key}><input type="radio" name="{uid}-mode" value={key} bind:group={mode} /><span><b>{label}</b><span class="text-muted-foreground block text-sm">{detail}</span></span></label>
      {/each}
    </fieldset>
  {/if}
  <h2 class="text-xl">May you keep what is on these pages?</h2>
  <p class="text-muted-foreground max-w-lg">Printouts can belong to a carrier, an agency or an employer. Nura can't check that, so please be sure before you {mode === "fill" ? "scan one" : "add one"}.</p>
  <label class="note flex max-w-lg items-start gap-3 text-left" for="{uid}-sure"><input id="{uid}-sure" type="checkbox" class="tick mt-0.5" bind:checked={sure} /><span>I'm allowed to keep the information on the pages I scan.</span></label>
  <Button size="lg" disabled={!sure || busy} onclick={() => onstart(mode)}>Start scanning</Button>
  <ul class="text-muted-foreground grid max-w-lg gap-1 text-left text-sm">
    <li>The text is read on {here}. Nothing is sent anywhere.</li>
    <li>Pages are kept encrypted, and go away when you finish.</li>
    {#if mode === "fill"}<li>Nura fills only empty fields. A value a customer already has changes only when you tap it.</li>
    {:else}<li>Every customer waits for your OK. Nothing is corrected for you.</li>{/if}
    <li>Social Security numbers and Medicare IDs are never read into a customer.</li>
  </ul>
</section>

<style>
  .kinds { display: grid; gap: 10px; width: min(100%, 36rem); grid-template-columns: repeat(auto-fit, minmax(14rem, 1fr)); }
  .kind { display: flex; gap: 12px; align-items: start; min-height: 44px; padding: 14px 18px; border-radius: 26px; background: var(--background); text-align: left; cursor: pointer; box-shadow: inset 0 0 0 2px transparent; transition: border-radius 0.4s ease-out, box-shadow 0.2s; }
  .kind:nth-child(3) { border-radius: 30px 24px 28px 26px; }
  .kind.on { box-shadow: inset 0 0 0 2px var(--section); }
  .kind input { width: 20px; height: 20px; margin-top: 2px; flex: none; accent-color: var(--section); }
</style>
