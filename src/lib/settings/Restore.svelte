<script lang="ts">
  import { onMount } from "svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { here } from "$lib/app/device";
  import { instant } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { bio } from "$lib/vault/api";
  import { backups, bytes, say, type Chosen } from "./api";
  import Passphrase from "./Passphrase.svelte";
  import Working from "./Working.svelte";

  // `chosen` starts filled when the user picked a known backup. `hasVault` says that one will be replaced.
  let { chosen = null, hasVault, cancel }: { chosen?: Chosen | null; hasVault: boolean; cancel: () => void } = $props();
  // svelte-ignore state_referenced_locally
  let picked = $state(chosen);
  let passphrase = $state("");
  let problem = $state("");
  let busy = $state(false);
  let heading: HTMLElement;
  onMount(() => heading.focus());

  async function pick() {
    problem = "";
    try {
      picked = (await backups.choose()) ?? picked;
    } catch (error) {
      problem = say(error, "backup");
    }
  }

  async function run(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      // The app locks when this works, which replaces the window.
      await backups.restore(passphrase);
    } catch (error) {
      problem = say(error, "backup");
    } finally {
      passphrase = "";
      busy = false;
    }
  }
</script>

<form class="panel" onsubmit={run} aria-label="Restore a backup">
  <h2 bind:this={heading} tabindex="-1">Restore a backup</h2>
  {#if picked}
    <p><b class="break-words">{picked.name}</b><br /><span class="text-muted-foreground text-sm">Made {instant(picked.created_at)}, {bytes(picked.size)}</span></p>
    {#if hasVault}<p><Chip tone={picked.same_vault ? "info" : "warn"}>{picked.same_vault ? "From this vault" : "From a different vault"}</Chip></p>{/if}
    <Passphrase bind:value={passphrase} label="Passphrase this backup was made with" />
    <p class="text-muted-foreground text-sm">
      The whole backup is checked before anything changes.
      {#if hasVault}The vault on {here} is kept for 30 days.{/if}
      Nura locks when it finishes. Unlock it with this passphrase, then turn on {bio.name} again.
    </p>
  {:else}
    <p>Choose a file that ends in .nurabackup.</p>
  {/if}
  <p class="problem" role="alert">{problem}</p>
  {#if picked}<Button type="submit" disabled={busy || !passphrase}>Restore</Button>{/if}
  <Button variant="secondary" disabled={busy} onclick={pick}>{picked ? "Choose another backup" : "Choose a backup"}</Button>
  <Button variant="ghost" disabled={busy} onclick={cancel}>Cancel</Button>
</form>
{#if busy}<Working title="Restoring" passes={["Unpacking and checking the backup"]} />{/if}
