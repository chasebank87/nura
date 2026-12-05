<script lang="ts">
  import { device, here, ios } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { prefs } from "$lib/settings/prefs.svelte";
  import Nura from "$lib/nura/Nura.svelte";
  import { asError, explain, vault, type Status } from "./api";

  let { status, refresh }: { status: Status; refresh: () => Promise<void> } = $props();

  // svelte-ignore state_referenced_locally
  let panel = $state<"none" | "touch" | "passphrase" | "reset">(
    status.touch_stale && status.touch_available ? "touch" : "none",
  );
  const CHANGED = "Your passphrase changed. The old one still opens earlier backups and old copies of the key file, so make a new backup.";
  let current = $state("");
  let next = $state("");
  let again = $state("");
  let busy = $state(false);
  let problem = $state("");
  let message = $state("");


  function show(which: typeof panel) {
    panel = which;
    current = next = again = problem = message = "";
  }

  async function run(work: () => Promise<void>, success: string) {
    busy = true;
    problem = message = "";
    try {
      await work();
      show("none");
      message = success;
      await refresh();
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  function enable(event: SubmitEvent) {
    event.preventDefault();
    run(() => vault.enableTouch(current), `${status.biometry} is on.`);
  }

  function change(event: SubmitEvent) {
    event.preventDefault();
    if (next !== again) {
      problem = "The two new passphrases don't match.";
      return;
    }
    run(
      () => (panel === "reset" ? vault.resetPassphrase(next) : vault.changePassphrase(current, next)),
      CHANGED,
    );
  }
</script>

<section class="card grid justify-items-center gap-3 text-center">
  <Nura mood={problem ? "worry" : "joy"} prop="cape" size={160} />
  <h2>Your vault is open</h2>
  {#if status.touch_stale}<p>{status.biometry} must be set up again on {here}.</p>{/if}
  <p>{status.biometry} is {status.touch_enabled ? "on" : "off"}. The vault locks after {prefs.idle_minutes} idle {prefs.idle_minutes === 1 ? "minute" : "minutes"}{ios ? " and when you leave Nura" : ""}.</p>
  <p role="status">{message}</p>
  {#if message === CHANGED}<Button variant="secondary" href="/settings/backup">Make a new backup</Button>{/if}

  {#if panel === "touch"}
    <form class="panel bg-background" onsubmit={enable}>
      <Label for="current">Passphrase</Label>
      <Input id="current" type="password" autocomplete="current-password" bind:value={current} required />
      <p class="problem" role="alert">{problem}</p>
      <Button type="submit" disabled={busy || !current}>Turn on {status.biometry}</Button>
      <Button variant="ghost" onclick={() => show("none")}>Cancel</Button>
    </form>
  {:else if panel !== "none"}
    <form class="panel bg-background" onsubmit={change}>
      {#if panel === "reset"}
        <p class="text-sm">Your {device} will ask for {status.biometry === "Touch ID" ? "your fingerprint" : status.biometry} twice, once for each key.</p>
      {:else}
        <Label for="current">Current passphrase</Label>
        <Input id="current" type="password" autocomplete="current-password" bind:value={current} required />
      {/if}
      <Label for="next">New passphrase</Label>
      <Input id="next" type="password" autocomplete="new-password" bind:value={next} required />
      <Label for="again">New passphrase again</Label>
      <Input id="again" type="password" autocomplete="new-password" bind:value={again} required />
      <p class="text-muted-foreground text-sm">The old passphrase still opens earlier backups and old copies of the key file. Make a new backup after this.</p>
      <p class="problem" role="alert">{problem}</p>
      <Button type="submit" disabled={busy || (panel === "passphrase" && !current) || !next || !again}>Change passphrase</Button>
      {#if panel === "passphrase" && status.touch_enabled}
        <Button variant="ghost" onclick={() => show("reset")}>I forgot it, use {status.biometry}</Button>
      {/if}
      <Button variant="ghost" onclick={() => show("none")}>Cancel</Button>
    </form>
  {:else}
    <p class="problem" role="alert">{problem}</p>
    <div class="flex flex-wrap justify-center gap-2">
      <Button onclick={() => vault.lock()}>Lock</Button>
      {#if status.touch_enabled}
        <Button variant="secondary" disabled={busy} onclick={() => run(vault.disableTouch, `${status.biometry} is off.`)}>Turn off {status.biometry}</Button>
      {:else if status.touch_available}
        <Button variant="secondary" onclick={() => show("touch")}>Turn on {status.biometry}</Button>
      {/if}
      <Button variant="secondary" onclick={() => show("passphrase")}>Change passphrase</Button>
    </div>
  {/if}
</section>
