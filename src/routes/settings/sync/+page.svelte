<script lang="ts">
  import { onDestroy } from "svelte";
  import { toast } from "svelte-sonner";
  import Chip from "$lib/app/Chip.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { device, here, ios } from "$lib/app/device";
  import { instant, plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { say, sayKeys, sync, type SyncStatus } from "$lib/settings/api";
  import Devices from "$lib/settings/Devices.svelte";
  import Passphrase from "$lib/settings/Passphrase.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

  const status = new Loaded(sync.status);
  // Sending and fetching happen in the background, so the page checks again while it is open.
  const timer = setInterval(() => void status.reload(), 10_000);
  onDestroy(() => clearInterval(timer));
  let busy = $state(false);

  const settingsApp = ios ? "Settings" : "System Settings";
  const problems: Record<string, string> = {
    offline: `${device === "Mac" ? "This Mac" : `This ${device}`} is offline. Changes wait here and go out when it reconnects.`,
    busy: "iCloud is busy right now. Nura tries again on its own.",
    full: "Your iCloud storage is full. Free up space so Nura can keep syncing.",
    no_account: `Sign in to iCloud in ${settingsApp} to sync ${here}.`,
    restricted: `iCloud is restricted on ${here}, so Nura can't sync.`,
    account_unavailable: `iCloud needs your attention. Open ${settingsApp} and check your Apple Account.`,
    setup: "This copy of Nura isn't set up for iCloud.",
    deleted: `Nura's data in iCloud was deleted. Turn sync on again to upload the records on ${here}.`,
    update_needed: `Another device uses a newer version of Nura. Update Nura on ${here} to keep sending changes.`,
    failed: "The last sync didn't work. Nura tries again on its own.",
    other_vault: `The vault you restored isn't the one ${here} synced before, so sync is off. Turn it on to sync this vault.`,
    pair_again: `The encryption keys were reset on another device while ${here} was offline, so it can't sync anymore. Pair ${here} again.`,
  };

  // After a key reset elsewhere: this copy goes aside and the app starts over at Setup, to join by pairing.
  let again = $state("");
  let againProblem = $state("");

  async function pairAgain(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    againProblem = "";
    try {
      await sync.pairAgain(again);
    } catch (raw) {
      againProblem = sayKeys(raw);
    } finally {
      again = "";
      busy = false;
    }
  }

  function look(s: SyncStatus): { chip: string; tone: "good" | "warn" | "bad" | "plain" } {
    const t = s.transport;
    if (!t.on && t.problem === "pair_again") return { chip: "Needs attention", tone: "bad" };
    if (!t.on) return { chip: "Off", tone: "plain" };
    if (t.problem && t.problem !== "offline" && t.problem !== "busy") return { chip: "Needs attention", tone: "bad" };
    if (t.problem) return { chip: "Waiting", tone: "warn" };
    if (t.restoring) return { chip: "Restoring", tone: "warn" };
    if (t.rekeying) return { chip: "Moving to new keys", tone: "warn" };
    if (s.pending > 0 || t.waiting > 0) return { chip: "Sending", tone: "warn" };
    return { chip: "Up to date", tone: "good" };
  }

  async function turnOn() {
    busy = true;
    try {
      await sync.turnOn();
      toast.success("Sync is on");
    } catch (raw) {
      toast.error(say(raw));
    } finally {
      await status.reload();
      busy = false;
    }
  }
</script>

<Hero title="Sync" detail="iCloud only holds records that Nura encrypted on {here}. Apple can't read them." />
<SettingsNav />
<Section from={status}>
  {#snippet children(s)}
    {@const t = s.transport}
    {@const shown = look(s)}
    <section class="card grid gap-3">
      <div class="flex flex-wrap items-center gap-3">
        <h2 class="min-w-52 flex-1">iCloud sync</h2>
        <Chip tone={shown.tone}>{shown.chip}</Chip>
      </div>
      {#if t.problem}<p role="status"><b>{problems[t.problem] ?? problems.failed}</b></p>{/if}
      {#if t.on}
        {#if t.restoring}<p role="status">Getting the latest records from iCloud for the restore. Records added on your other devices are kept. Changes made here go out once this is done.</p>{/if}
        {#if t.rekeying}<p role="status">Uploading everything under the new encryption keys. Your other devices switch to them once this is done.</p>{/if}
        <dl class="facts">
          <dt>Last sync</dt><dd>{t.last_sync ? instant(t.last_sync) : "Not yet"}</dd>
          <dt>Changes waiting to send</dt><dd>{s.pending.toLocaleString()}</dd>
          {#if s.parked.length > 0}<dt>Changes from other devices on hold</dt><dd>{s.parked.length.toLocaleString()}</dd>{/if}
          {#if t.files_up > 0}<dt>Document parts to upload</dt><dd>{t.files_up.toLocaleString()}</dd>{/if}
          {#if t.files_down > 0}<dt>Document parts to download</dt><dd>{t.files_down.toLocaleString()}</dd>{/if}
        </dl>
        {#if s.parked.some((p) => p.reason === "ahead")}<p class="text-sm">A device's clock is wrong. Changes it made more than a day ahead of now wait until the clocks agree.</p>{/if}
        {#if s.skew}<p class="text-sm">A device's clock is ahead. Check the date and time on your other devices.</p>{/if}
        {#if t.too_large > 0}<p class="text-sm">{plural(t.too_large, "record")} can't sync because {t.too_large === 1 ? "it is" : "they are"} too large. Shorten long notes to send {t.too_large === 1 ? "it" : "them"}.</p>{/if}
        {#if t.damaged > 0}<p class="text-sm">{plural(t.damaged, "record")} from iCloud couldn't be opened and {t.damaged === 1 ? "was" : "were"} skipped.</p>{/if}
        {#if t.damaged_files > 0}<p class="text-sm">{plural(t.damaged_files, "document")} from iCloud didn't match what the other device sent, so {t.damaged_files === 1 ? "it wasn't" : "they weren't"} kept. Open {t.damaged_files === 1 ? "it" : "them"} on the device that added {t.damaged_files === 1 ? "it" : "them"}.</p>{/if}
        <p class="text-muted-foreground text-sm">Nura checks for changes when you unlock, when you come back to it and every minute while it is open. Changes made while {here} is locked go out right away and arrive here after the next unlock.</p>
      {:else if t.problem === "pair_again"}
        <form class="grid gap-3" onsubmit={pairAgain}>
          <p>Pairing again keeps this copy of the vault aside for 30 days, under Replaced vaults in Settings &gt; Backup. Then Nura starts over, and you join the vault with a pairing code from one of your other devices. Changes made here that never reached iCloud stay only in the copy set aside.</p>
          <Passphrase bind:value={again} label="Passphrase for this vault" problem={againProblem} />
          <div><Button type="submit" disabled={busy || !again}>{busy ? "Setting it aside…" : "Pair this device again"}</Button></div>
        </form>
      {:else}
        <p>Turn on sync to keep your records the same on every Mac, iPhone and iPad that holds this vault. Each change goes to your iCloud account as encrypted data.</p>
        <p class="text-muted-foreground text-sm">Once sync is on, add another device here with a pairing code. A device can also join by restoring a backup of this vault and turning on sync there.</p>
        <div><Button disabled={busy || !t.available} onclick={turnOn}>{busy ? "Turning on…" : "Turn on sync"}</Button></div>
      {/if}
    </section>
    {#if t.on}<Devices />{/if}
  {/snippet}
</Section>
