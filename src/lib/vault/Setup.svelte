<script lang="ts">
  import { device, here } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import Nura from "$lib/nura/Nura.svelte";
  import Sea from "$lib/nura/Sea.svelte";
  import Restore from "$lib/settings/Restore.svelte";
  import { sync } from "$lib/settings/api";
  import { asError, explain, vault } from "./api";
  import Join from "./Join.svelte";
  import Recover from "./Recover.svelte";

  let { touchAvailable, biometry = "Touch ID", done }: { touchAvailable: boolean; biometry?: string; done: () => void } = $props();
  const finger = $derived(biometry === "Touch ID");

  let step = $state<"welcome" | "passphrase" | "touch" | "restore" | "join" | "pair" | "recover">("welcome");
  // Joining by pairing code needs a build that can reach iCloud. Without it, only a backup joins.
  let canPair = $state(false);
  void sync.pairAvailable().then((yes) => (canPair = yes), () => {});
  // The iCloud recovery record exists only if the owner turned it on, so the option shows only then.
  let canRecover = $state(false);
  function join() {
    step = "join";
    void sync.recoveryExists().then((yes) => (canRecover = yes), () => {});
  }
  // A device without Touch ID or Face ID has no third step.
  const steps = $derived(touchAvailable ? ["welcome", "passphrase", "touch"] : ["welcome", "passphrase"]);
  let passphrase = $state("");
  let again = $state("");
  let understood = $state(false);
  let busy = $state(false);
  let problem = $state("");

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (passphrase !== again) {
      problem = "The two passphrases don't match.";
      return;
    }
    busy = true;
    problem = "";
    try {
      await vault.create(passphrase);
      again = "";
      if (touchAvailable) step = "touch";
      else finish();
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  async function enableTouch() {
    busy = true;
    problem = "";
    try {
      await vault.enableTouch(passphrase);
      finish();
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  function finish() {
    passphrase = "";
    done();
  }
</script>

<Sea>
  {#if steps.includes(step)}
    <div class="steps" role="img" aria-label="Step {steps.indexOf(step) + 1} of {steps.length}">{#each steps as s (s)}<i class:on={s === step}></i>{/each}</div>
  {/if}
  {#if step === "welcome"}
    <Nura mood="wave" size={190} />
    <h1>Hi, I'm Nura.</h1>
    <p class="max-w-sm">I'm a beluga, and I keep your book of business safe on {here}. Let's set up your vault.</p>
    <Button size="lg" onclick={() => (step = "passphrase")}>Create my vault</Button>
    {#if canPair}
      <Button variant="ghost" onclick={join}>Join a vault</Button>
    {:else}
      <Button variant="ghost" onclick={() => (step = "restore")}>Restore a backup</Button>
    {/if}
  {:else if step === "join"}
    <Nura size={120} />
    <h1>Join a vault</h1>
    <p class="max-w-sm">Use the vault you already have on another Mac, iPhone or iPad.</p>
    <div class="grid gap-2">
      <Button size="lg" onclick={() => (step = "pair")}>Use a pairing code</Button>
      <Button variant="secondary" onclick={() => (step = "restore")}>Restore a backup</Button>
      {#if canRecover}<Button variant="secondary" onclick={() => (step = "recover")}>Restore from iCloud</Button>{/if}
      <Button variant="ghost" onclick={() => (step = "welcome")}>Back</Button>
    </div>
  {:else if step === "recover"}
    <Nura prop="key" size={120} />
    <Recover done={finish} cancel={() => (step = "join")} />
  {:else if step === "pair"}
    <Nura prop="key" size={120} />
    <Join done={finish} cancel={join} />
  {:else if step === "restore"}
    <Nura size={120} />
    <h1>Restore a backup</h1>
    <Restore hasVault={false} cancel={() => (canPair ? join() : (step = "welcome"))} />
  {:else if step === "passphrase"}
    <Nura prop="key" size={120} />
    <h1>Pick a recovery passphrase</h1>
    <form class="panel" onsubmit={create}>
      <Label for="new">Passphrase, 14 characters or more</Label>
      <Input id="new" type="password" autocomplete="new-password" bind:value={passphrase} required />
      <Label for="again">Type it again</Label>
      <Input id="again" type="password" autocomplete="new-password" bind:value={again} required />
      <p class="text-muted-foreground text-sm">
        If you lose both this and {biometry}, nobody can open your vault. Write it down somewhere safe.
      </p>
      <div class="flex items-center gap-2">
        <Checkbox id="understood" bind:checked={understood} />
        <Label for="understood">I understand it can't be reset for me</Label>
      </div>
      <p class="problem" role="alert">{problem}</p>
      <Button type="submit" disabled={busy || !understood || !passphrase || !again}>
        {busy ? "Making your vault" : "Continue"}
      </Button>
    </form>
  {:else}
    <Nura mood="joy" size={160} />
    <h1>{finger ? "Use your fingerprint?" : `Use ${biometry}?`}</h1>
    <p class="max-w-sm">
      Your {device}'s Secure Enclave will hold the key. If {finger ? "your fingerprints change" : `your ${biometry} changes`}, I'll ask for your passphrase.
    </p>
    <p class="problem" role="alert">{problem}</p>
    <div class="flex gap-2">
      <Button disabled={busy} onclick={enableTouch}>Turn on {biometry}</Button>
      <Button variant="secondary" disabled={busy} onclick={finish}>Not now</Button>
    </div>
  {/if}
</Sea>

<style>
  .steps { display: flex; align-items: center; gap: 6px; margin-bottom: 8px; }
  .steps i { width: 10px; height: 10px; border-radius: 99px; background: currentColor; opacity: 0.35; transition: width 0.3s; }
  .steps .on { width: 34px; opacity: 1; background: #a8367f; }
  @media (prefers-color-scheme: dark) { .steps .on { background: #f4b8e4; } }
  @media (prefers-reduced-motion: reduce) { .steps i { transition: none; } }
</style>
