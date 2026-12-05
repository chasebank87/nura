<script lang="ts">
  import { onDestroy } from "svelte";
  import { toast } from "svelte-sonner";
  import Chip from "$lib/app/Chip.svelte";
  import { device as thisKind, here } from "$lib/app/device";
  import { instant } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { sayPairing, sync, type Device, type Offer, type OfferStage } from "./api";

  let devices = $state<Device[]>([]);
  let removing = $state<string | null>(null);
  let offer = $state<Offer | null>(null);
  let stage = $state<OfferStage | null>(null);
  let code = $state("");
  let problem = $state("");
  let busy = $state(false);
  let timer: ReturnType<typeof setInterval> | undefined;

  const kind = (d: Device) => (d.platform === "mac" ? "Mac" : d.platform === "ios" ? "iPhone or iPad" : "Device");
  const until = (at: number) => new Date(at * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

  async function load() {
    try {
      devices = await sync.devices();
    } catch (raw) {
      problem = sayPairing(raw);
    }
  }
  void load();

  function stop() {
    if (timer) clearInterval(timer);
    timer = undefined;
  }
  onDestroy(() => {
    stop();
    // Ends the pairing here. Its records in iCloud go when the code expires.
    if (offer) void sync.cancel();
  });

  async function poll() {
    if (busy) return;
    try {
      stage = await sync.offerPoll();
      if (stage.stage === "done") {
        stop();
        await load();
      }
    } catch (raw) {
      stop();
      problem = sayPairing(raw);
      offer = null;
      stage = null;
    }
  }

  async function start() {
    busy = true;
    problem = "";
    code = "";
    try {
      offer = await sync.offer();
      stage = { stage: "waiting" };
      stop();
      timer = setInterval(() => void poll(), 2000);
    } catch (raw) {
      problem = sayPairing(raw);
    } finally {
      busy = false;
    }
  }

  async function confirm(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      stage = await sync.offerConfirm(code);
    } catch (raw) {
      stop();
      problem = sayPairing(raw);
      offer = null;
      stage = null;
    } finally {
      busy = false;
      code = "";
    }
  }

  async function cancel() {
    stop();
    offer = null;
    stage = null;
    problem = "";
    await sync.cancel().catch(() => {});
  }

  async function copy() {
    if (!offer) return;
    try {
      await navigator.clipboard.writeText(offer.text);
      toast.success("Copied the pairing code");
    } catch {
      toast.error("Couldn't copy. Select the text and copy it instead.");
    }
  }

  async function remove(id: string) {
    try {
      devices = await sync.removeDevice(id);
      toast.success("Removed from the list");
    } catch (raw) {
      toast.error(sayPairing(raw));
    } finally {
      removing = null;
    }
  }
</script>

<section class="card grid gap-3" aria-labelledby="devices">
  <div class="flex flex-wrap items-center gap-3">
    <h2 id="devices" class="min-w-52 flex-1">Devices</h2>
    {#if !offer}<Button variant="secondary" disabled={busy} onclick={start}>Add a device</Button>{/if}
  </div>
  {#if offer && stage}
    <div class="pairing grid gap-3" aria-live="polite">
      {#if stage.stage === "waiting"}
        <p>On the new device, open Nura and choose <b>Join a vault</b>. On an iPhone or iPad, scan this code. On a Mac, paste the text below.</p>
        <svg class="qr" viewBox="0 0 {offer.qr.size} {offer.qr.size}" role="img" aria-label="Pairing code" shape-rendering="crispEdges">
          <rect width={offer.qr.size} height={offer.qr.size} fill="#fff" />
          <path d={offer.qr.path} fill="#000" />
        </svg>
        <Label for="pairing-text">Pairing code as text</Label>
        <textarea id="pairing-text" class="code-text" readonly rows="3" value={offer.text} onfocus={(e) => e.currentTarget.select()}></textarea>
        <div class="flex flex-wrap gap-2">
          <Button variant="secondary" onclick={copy}>Copy text</Button>
          <Button variant="ghost" onclick={cancel}>Cancel</Button>
        </div>
        <p class="text-muted-foreground text-sm">This code works until {until(offer.expires_at)}, for one device. Waiting for the new device.</p>
      {:else if stage.stage === "confirm"}
        <p><b>{stage.device.name}</b> wants to join. It shows a 6-digit code. Type it here to send your vault to it.</p>
        <form class="grid max-w-xs gap-2" onsubmit={confirm}>
          <Label for="pairing-code">Code on {stage.device.name}</Label>
          <Input id="pairing-code" inputmode="numeric" autocomplete="one-time-code" maxlength={7} bind:value={code} required />
          <div class="flex gap-2">
            <Button type="submit" disabled={busy || code.replace(/\D/g, "").length !== 6}>{busy ? "Sending" : "Send vault"}</Button>
            <Button variant="ghost" type="button" onclick={cancel}>Cancel</Button>
          </div>
        </form>
        <p class="text-muted-foreground text-sm">If the codes don't match, don't send. Another device may have read the pairing code.</p>
      {:else if stage.stage === "sent"}
        <p>Sent to <b>{stage.device.name}</b>. It asks for your passphrase next.</p>
      {:else}
        <p><b>{stage.device.name}</b> has your vault. It asks for your passphrase, then downloads your records from iCloud.</p>
        <div><Button onclick={cancel}>Done</Button></div>
      {/if}
    </div>
  {/if}
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
  <ul class="grid gap-2">
    {#each devices as d (d.id)}
      <li class="row">
        <div class="grid flex-1 gap-0.5">
          <b class="break-words">{d.name}</b>
          <span class="text-muted-foreground text-sm">{kind(d)}, added {instant(d.added)}</span>
        </div>
        {#if d.this}
          <Chip tone="info">This {thisKind}</Chip>
        {:else if removing === d.id}
          <Button size="sm" variant="destructive" onclick={() => remove(d.id)}>Remove</Button>
          <Button size="sm" variant="ghost" onclick={() => (removing = null)}>Keep</Button>
        {:else}
          <Button size="sm" variant="ghost" onclick={() => (removing = d.id)}>Remove</Button>
        {/if}
      </li>
    {:else}
      <li class="text-muted-foreground">Only {here} so far.</li>
    {/each}
  </ul>
  {#if removing}<p class="text-muted-foreground text-sm">Removing a device only takes it off this list. It can still sync until you reset the encryption keys.</p>{/if}
</section>

<style>
  .qr { width: min(240px, 100%); height: auto; border-radius: 12px; }
  .code-text { width: 100%; font-family: ui-monospace, monospace; font-size: 13px; word-break: break-all; padding: 8px 10px; border-radius: 12px; background: var(--background); border: 1px solid var(--border); resize: none; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
</style>
