<script lang="ts">
  import { here } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  // No page is read before this.
  let { busy, onstart }: { busy: boolean; onstart: () => void } = $props();
  let sure = $state(false);
  const uid = $props.id();
</script>

<section class="card grid justify-items-center gap-4 px-6 py-8 text-center">
  <Nura mood="wave" prop="glass" size={130} />
  <h2 class="text-xl">May you keep what is on these pages?</h2>
  <p class="text-muted-foreground max-w-lg">Printouts can belong to a carrier, an agency or an employer. Nura can't check that, so please be sure before you add one.</p>
  <label class="note flex max-w-lg items-start gap-3 text-left" for="{uid}-sure"><input id="{uid}-sure" type="checkbox" class="tick mt-0.5" bind:checked={sure} /><span>I'm allowed to keep the information on the pages I scan.</span></label>
  <Button size="lg" disabled={!sure || busy} onclick={onstart}>Start scanning</Button>
  <ul class="text-muted-foreground grid max-w-lg gap-1 text-left text-sm">
    <li>The text is read on {here}. Nothing is sent anywhere.</li>
    <li>Pages are kept encrypted, and go away when you finish.</li>
    <li>Every customer waits for your OK. Nothing is corrected for you.</li>
    <li>Social Security numbers and Medicare IDs are never read into a customer.</li>
  </ul>
</section>
