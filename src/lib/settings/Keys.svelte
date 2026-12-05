<script lang="ts">
  import { toast } from "svelte-sonner";
  import { here } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { Label } from "$lib/components/ui/label";
  import Passphrase from "./Passphrase.svelte";
  import { asError } from "$lib/app/call";
  import { say, sayKeys, sync, type Recovery, type SyncStatus } from "./api";
  import { strength, strengthWords } from "./strength";

  // Resetting the encryption keys (owner decision 13) and the iCloud recovery record (owner decision 1,
  // off unless turned on here). Shown on Security once sync is on.
  let { status, biometry, refresh }: { status: SyncStatus; biometry: string; refresh: () => Promise<void> } = $props();

  let panel = $state<"none" | "reset" | "recovery">("none");
  let passphrase = $state("");
  let understood = $state(false);
  let busy = $state(false);
  let problem = $state("");
  let missingFiles = $state(false);
  let recovery = $state<Recovery | null>(null);
  const meter = $derived(strength(passphrase));
  const rekeying = $derived(status.transport.rekeying);

  async function loadRecovery() {
    try {
      recovery = await sync.recovery();
    } catch {
      recovery = null;
    }
  }
  void loadRecovery();

  function show(which: typeof panel) {
    panel = which;
    passphrase = problem = "";
    understood = missingFiles = false;
  }

  async function reset(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      await sync.resetKeys(passphrase);
      show("none");
      toast.success("The keys are reset. Everything is uploading under the new keys.");
      await refresh();
      await loadRecovery();
    } catch (raw) {
      missingFiles = (asError(raw) as { problem?: string }).problem === "files";
      problem = asError(raw).code === "key_reset" || asError(raw).code === "cloud" ? sayKeys(raw) : say(raw);
    } finally {
      passphrase = "";
      busy = false;
    }
  }

  async function downloadAll() {
    busy = true;
    try {
      const asked = await sync.downloadAll();
      missingFiles = false;
      problem = asked > 0
        ? `Downloading ${asked === 1 ? "1 document" : `${asked.toLocaleString()} documents`}. Settings > Sync shows the parts left. Try the reset again once they're done.`
        : "Every document is already here or on its way. Try the reset again once Settings > Sync shows nothing left to download.";
    } catch (raw) {
      problem = say(raw);
    } finally {
      busy = false;
    }
  }

  async function turnOn(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      recovery = await sync.recoveryOn(passphrase);
      show("none");
      toast.success("Recovery is on");
    } catch (raw) {
      problem = asError(raw).code === "key_reset" || asError(raw).code === "cloud" ? sayKeys(raw) : say(raw);
    } finally {
      passphrase = "";
      busy = false;
    }
  }

  async function turnOff() {
    busy = true;
    problem = "";
    try {
      recovery = await sync.recoveryOff();
      toast.success("Recovery is off, and its copy in iCloud is deleted");
    } catch (raw) {
      problem = sayKeys(raw);
    } finally {
      busy = false;
    }
  }
</script>

<section class="card grid gap-3">
  <h2>Encryption keys</h2>
  {#if rekeying === "upload"}
    <p role="status"><b>Uploading every record and document under the new keys.</b> Your other devices switch to them once this is done. Keep {here} open and online until then.</p>
  {:else if rekeying === "delete"}
    <p role="status"><b>Removing the copies under the old keys from iCloud.</b></p>
  {/if}
  {#if panel === "reset"}
    <form class="panel bg-background grid gap-3" onsubmit={reset}>
      <h3>Reset encryption keys</h3>
      <p>Use this if a device with your vault was lost or stolen. First remove that device from your Apple Account, then from the device list in Settings &gt; Sync.</p>
      <ul class="grid list-disc gap-1 pl-5 text-sm">
        <li>Nura makes new keys, encrypts your records again on {here} and uploads everything to iCloud again. With many documents this can take a while.</li>
        <li>Your other devices that connect within a day switch to the new keys on their own. {biometry} has to be set up again on each of them.</li>
        <li>A device that stays offline longer than a day must be paired again.</li>
        <li>Your passphrase stays the same. Backups made before the reset still open with it, but restoring one turns sync off on that device.</li>
        <li>A lost device that is still signed in to your Apple Account, and that someone unlocks with your passphrase, can still follow the reset. Removing it from your Apple Account is what stops it.</li>
      </ul>
      <Passphrase bind:value={passphrase} />
      <div class="flex items-center gap-2">
        <Checkbox id="reset-understood" bind:checked={understood} />
        <Label for="reset-understood">I've read this and want new keys</Label>
      </div>
      <p class="problem" role="alert">{problem}</p>
      {#if missingFiles}<div><Button type="button" variant="secondary" disabled={busy} onclick={downloadAll}>Download all documents</Button></div>{/if}
      <div class="flex flex-wrap gap-2">
        <Button type="submit" variant="destructive" disabled={busy || !passphrase || !understood}>{busy ? "Resetting…" : "Reset keys"}</Button>
        <Button type="button" variant="ghost" onclick={() => show("none")}>Cancel</Button>
      </div>
    </form>
  {:else}
    <p class="text-sm">If a device with your vault is lost or stolen, reset the keys so iCloud only holds data the lost device can't read.</p>
    <div><Button variant="secondary" disabled={!!rekeying} onclick={() => show("reset")}>Reset encryption keys</Button></div>
  {/if}
</section>

<section class="card grid gap-3">
  <h2>iCloud recovery</h2>
  {#if recovery?.on}
    <p>On. A new device can get your vault back from iCloud with your passphrase alone.</p>
    {#if recovery.stale}<p class="problem" role="alert">The copy in iCloud still opens with your previous passphrase, because updating it didn't work. Turn recovery off and on again.</p>{/if}
    <p class="text-muted-foreground text-sm">Anyone who gets that copy, Apple included, can try to guess your passphrase without a device.</p>
    <p class="problem" role="alert">{panel === "none" ? problem : ""}</p>
    <div><Button variant="secondary" disabled={busy} onclick={turnOff}>Turn off recovery</Button></div>
  {:else if panel === "recovery"}
    <form class="panel bg-background grid gap-3" onsubmit={turnOn}>
      <p>With recovery on, iCloud keeps a copy of your vault's keys, locked with your passphrase. If you lose every device, a new one gets your vault back with the passphrase alone.</p>
      <p><b>The catch:</b> anyone who gets that copy, Apple included, can try to guess your passphrase on their own computers, as many times as they like. Nura makes each guess slow, but the copy is only as safe as your passphrase is hard to guess. With recovery off, you need a backup file instead.</p>
      <Passphrase bind:value={passphrase} label="Your passphrase" />
      {#if passphrase}
        <div class="grid gap-1" aria-live="polite">
          <div class="meter" role="meter" aria-label="Passphrase strength" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.min(meter.bits, 100)}>
            <i class={meter.label} style="width: {Math.min(100, Math.max(8, meter.bits))}%"></i>
          </div>
          <p class="text-sm">{strengthWords[meter.label]}</p>
        </div>
      {/if}
      <p class="problem" role="alert">{problem}</p>
      <div class="flex flex-wrap gap-2">
        <Button type="submit" disabled={busy || !passphrase || meter.label === "weak"}>{busy ? "Turning on…" : "Turn on recovery"}</Button>
        <Button type="button" variant="ghost" onclick={() => show("none")}>Cancel</Button>
      </div>
    </form>
  {:else}
    <p>Off. If you lose every device, you need a backup file to get your vault back.</p>
    <div><Button variant="secondary" disabled={!recovery} onclick={() => show("recovery")}>Turn on recovery</Button></div>
  {/if}
</section>

<style>
  .meter { height: 8px; border-radius: 99px; background: var(--muted); overflow: hidden; }
  .meter i { display: block; height: 100%; border-radius: 99px; transition: width 0.2s; }
  .meter .weak { background: var(--destructive); }
  .meter .fair { background: var(--warn); }
  .meter .good, .meter .strong { background: var(--good); }
  @media (prefers-reduced-motion: reduce) { .meter i { transition: none; } }
</style>
