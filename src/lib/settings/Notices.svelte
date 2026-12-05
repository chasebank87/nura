<script lang="ts">
  import { here, ios } from "$lib/app/device";
  import { instant } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { ago, backups, say, type BackupStatus } from "./api";
  import { enrolledChanged, vault } from "$lib/vault/api";
  import Passphrase from "./Passphrase.svelte";
  import { prefs } from "./prefs.svelte";
  import { settings } from "./api";
  // Backup warnings and the 30-day passphrase question. Nothing shows when all is well.
  // iPhone and iPad leave backups to the Mac, so they show no backup warning.
  let { action = true }: { action?: boolean } = $props();
  const status = new Loaded(backups.status);
  const locks = new Loaded(vault.status);
  let passphrase = $state("");
  let problem = $state("");
  let busy = $state(false);
  let thanks = $state(false);

  function headline(s: BackupStatus): string {
    if (s.warning === "never") return "You have no verified backup.";
    if (s.warning === "old") return "Your last verified backup is over 7 days old.";
    if (s.warning === "damaged_documents") return "Your newest backup has a damaged document.";
    return `The last backup didn't work. ${say({ code: s.failure?.error ?? "", needed: s.failure?.needed ?? undefined }, "vault")}`;
  }

  async function confirm(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      await settings.confirmPassphrase(passphrase);
      await prefs.load();
      thanks = true;
    } catch (error) {
      problem = say(error);
    } finally {
      passphrase = "";
      busy = false;
    }
  }
</script>

{#if !ios && status.data && status.data.warning !== "none"}
  <section class="note flex flex-wrap items-center gap-4" aria-label="Backup warning">
    <Nura mood="worry" size={64} />
    <div class="min-w-52 flex-1">
      <b>{headline(status.data)}</b>
      <p>{status.data.warning === "damaged_documents" ? "It was already damaged in the vault when the backup was made. An older backup may have a good copy, so scheduled backups don't remove any older ones until this is fixed. " : ""}{status.data.last_verified ? `Last verified backup: ${instant(status.data.last_verified)}, ${ago(status.data.last_verified)}.` : `If ${here} is lost, your records are lost too.`}</p>
    </div>
    {#if action}<Button href="/settings/backup">Open backup settings</Button>{/if}
  </section>
{/if}
{#if action && locks.data?.touch_stale && locks.data.touch_available}
  <section class="note flex flex-wrap items-center gap-4" aria-label={locks.data.biometry}>
    <div class="min-w-52 flex-1">
      <b>{locks.data.biometry} must be set up again.</b>
      <p>{enrolledChanged(locks.data.biometry).replace(/^y/, "Y")}, or this vault came from a backup. Until then only your passphrase opens it.</p>
    </div>
    <Button href="/settings/security">Set up {locks.data.biometry}</Button>
  </section>
{/if}
{#if prefs.loaded && prefs.passphrase_due}
  <section class="note grid gap-3" aria-label="Passphrase check">
    <div>
      <b>Do you still know your passphrase?</b>
      <p>{prefs.passphrase_confirmed ? `You last typed it ${ago(prefs.passphrase_confirmed)}.` : "You haven't typed it yet on this vault."} Type it now, or set a new one while you can.</p>
    </div>
    <form class="flex flex-wrap items-end gap-2" onsubmit={confirm}>
      <div class="min-w-52 flex-1"><Passphrase bind:value={passphrase} {problem} /></div>
      <Button type="submit" disabled={busy || !passphrase}>Confirm</Button>
      <Button variant="secondary" href="/settings/security">Set a new one</Button>
    </form>
  </section>
{:else if thanks}
  <p class="note" role="status">Thanks. That's your passphrase.</p>
{/if}
