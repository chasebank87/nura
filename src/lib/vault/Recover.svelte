<script lang="ts">
  import { onMount } from "svelte";
  import { Button } from "$lib/components/ui/button";
  import Passphrase from "$lib/settings/Passphrase.svelte";
  import { asError } from "$lib/app/call";
  import { say, sayKeys, sync } from "$lib/settings/api";

  // Restores the vault from the iCloud recovery record with the passphrase alone (ticket 19). Only offered
  // when the owner turned recovery on and iCloud holds the record.
  let { done, cancel }: { done: () => void; cancel: () => void } = $props();

  let passphrase = $state("");
  let problem = $state("");
  let busy = $state(false);
  let heading: HTMLElement;
  onMount(() => heading.focus());

  async function restore(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      await sync.recoveryRestore(passphrase);
      passphrase = "";
      done();
    } catch (raw) {
      const code = asError(raw).code;
      problem = code === "key_reset" || code === "cloud" ? sayKeys(raw) : say(raw);
    } finally {
      busy = false;
    }
  }
</script>

<form class="panel grid gap-3" onsubmit={restore} aria-live="polite">
  <h2 bind:this={heading} tabindex="-1">Restore from iCloud</h2>
  <p>Your iCloud account holds a recovery copy of your vault's keys. Enter your vault's passphrase to get the vault back here. Your records download from iCloud next.</p>
  <p class="text-muted-foreground text-sm">Opening the copy takes a few seconds on purpose, to slow down anyone guessing.</p>
  <Passphrase bind:value={passphrase} label="Vault passphrase" />
  <p class="problem" role="alert">{problem}</p>
  <div class="flex flex-wrap gap-2">
    <Button type="submit" disabled={busy || !passphrase}>{busy ? "Opening" : "Restore my vault"}</Button>
    <Button variant="ghost" type="button" onclick={cancel}>Back</Button>
  </div>
</form>
