<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { Camera, ClipboardPaste } from "@lucide/svelte";
  import { ios } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { Label } from "$lib/components/ui/label";
  import Passphrase from "$lib/settings/Passphrase.svelte";
  import { sayPairing, sayScan, sync, type Join } from "$lib/settings/api";

  // Joins this device to a vault on another device with a pairing code: scanned with the camera on iOS, or pasted.
  let { done, cancel }: { done: () => void; cancel: () => void } = $props();

  let step = $state<"enter" | "code" | "passphrase">("enter");
  let text = $state("");
  let join = $state<Join | null>(null);
  let passphrase = $state("");
  let problem = $state("");
  /** Says the paste worked, until pairing starts or fails. */
  let pasted = $state("");
  let busy = $state(false);
  let timer: ReturnType<typeof setInterval> | undefined;
  let heading: HTMLElement;
  onMount(() => heading.focus());

  const until = (at: number) => new Date(at * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

  function stop() {
    if (timer) clearInterval(timer);
    timer = undefined;
  }
  onDestroy(stop);

  async function scan() {
    busy = true;
    problem = "";
    try {
      const scanned = await sync.scan();
      busy = false;
      if (scanned.kind === "found") {
        text = scanned.text;
        await begin();
      } else {
        problem = sayScan(scanned);
      }
    } catch (raw) {
      problem = sayPairing(raw);
    } finally {
      busy = false;
    }
  }

  // A button rather than a text box on iPhone and iPad: a long code is never typed there, and a text box brings up the keyboard.
  // WebKit shows its own Paste bubble first, and the code goes in once that's tapped.
  async function paste() {
    problem = "";
    pasted = "";
    // iOS's own pasteboard, not navigator.clipboard: WebKit would show a second Paste button to tap.
    const clip = await sync.paste();
    if (clip.kind === "denied") {
      problem = "Nura isn't allowed to paste. Tap Paste again and choose Allow Paste, or scan the code instead.";
      return;
    }
    if (clip.kind !== "found" || !clip.text) {
      problem = "The clipboard is empty. Copy the pairing code on the other device first.";
      return;
    }
    text = clip.text;
    pasted = "Code pasted. Connecting.";
    await begin();
    pasted = "";
  }


  function start(event: SubmitEvent) {
    event.preventDefault();
    void begin();
  }

  async function begin() {
    busy = true;
    problem = "";
    try {
      join = await sync.join(text);
      text = "";
      step = "code";
      timer = setInterval(() => void poll(), 2000);
    } catch (raw) {
      problem = sayPairing(raw);
    } finally {
      busy = false;
    }
  }

  async function poll() {
    try {
      if (await sync.joinPoll()) {
        stop();
        step = "passphrase";
      }
    } catch (raw) {
      stop();
      problem = sayPairing(raw);
      join = null;
      step = "enter";
    }
  }

  async function finish(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = "";
    try {
      await sync.joinFinish(passphrase);
      passphrase = "";
      done();
    } catch (raw) {
      problem = sayPairing(raw);
    } finally {
      busy = false;
    }
  }

  async function back() {
    stop();
    await sync.cancel().catch(() => {});
    cancel();
  }
</script>

<div class="panel" aria-live="polite">
  <h2 bind:this={heading} tabindex="-1">Join a vault</h2>
  {#if step === "enter"}
    <form class="grid gap-3" onsubmit={start}>
      <p>On a device that has your vault, open Settings, then Sync, then <b>Add a device</b>. Both devices need the same iCloud account.</p>
      {#if ios}
        <div class="scan">
          <Button type="button" class="camera" disabled={busy} onclick={scan} aria-label="Scan the code"><Camera aria-hidden="true" /></Button>
          <span>Scan the code</span>
        </div>
        <p class="or" aria-hidden="true">or</p>
      {/if}
      {#if ios}
        <Button type="button" variant="secondary" class="paste" disabled={busy} onclick={paste}><ClipboardPaste aria-hidden="true" />Paste the pairing code</Button>
        <p class="said" role="status">{pasted}</p>
        <p class="problem text-center" role="alert">{problem}</p>
        <div class="flex justify-center"><Button variant="ghost" type="button" onclick={back}>Back</Button></div>
      {:else}
        <Label for="pairing">Paste the pairing code</Label>
        <textarea id="pairing" class="code-text" rows="3" bind:value={text} autocomplete="off" spellcheck="false" required></textarea>
        <p class="problem" role="alert">{problem}</p>
        <div class="flex flex-wrap gap-2">
          <Button type="submit" disabled={busy || !text.trim()}>{busy ? "Connecting" : "Continue"}</Button>
          <Button variant="ghost" type="button" onclick={back}>Back</Button>
        </div>
      {/if}
    </form>
  {:else if step === "code" && join}
    <p>Type this code on the other device:</p>
    <p class="digits" aria-label="Code {join.code.split('').join(' ')}">{join.code.slice(0, 3)} {join.code.slice(3)}</p>
    <p class="text-muted-foreground text-sm">Waiting for the other device. This works until {until(join.expires_at)}.</p>
    <p class="problem" role="alert">{problem}</p>
    <div><Button variant="ghost" onclick={back}>Cancel</Button></div>
  {:else}
    <form class="grid gap-3" onsubmit={finish}>
      <p>The other device sent your vault. Enter its passphrase to open it here. Your records download from iCloud next.</p>
      <Passphrase bind:value={passphrase} label="Vault passphrase" />
      <p class="problem" role="alert">{problem}</p>
      <div class="flex flex-wrap gap-2">
        <Button type="submit" disabled={busy || !passphrase}>{busy ? "Opening" : "Open vault"}</Button>
        <Button variant="ghost" type="button" onclick={back}>Cancel</Button>
      </div>
    </form>
  {/if}
</div>

<style>
  .code-text { width: 100%; font-family: ui-monospace, monospace; font-size: 13px; word-break: break-all; padding: 8px 10px; border-radius: 12px; background: var(--background); border: 1px solid var(--border); resize: none; }
  .scan { display: grid; justify-items: center; gap: 8px; padding-top: 4px; font-weight: 600; }
  .scan :global(.camera) { width: 76px; height: 76px; padding: 0; border-radius: var(--pebble-2); }
  .scan :global(.camera svg) { width: 32px; height: 32px; }
  form > :global(.paste) { justify-self: center; height: 52px; padding: 0 22px; font-size: 16px; }
  .said { font-size: 14px; font-weight: 600; text-align: center; }
  .said:empty { display: none; }
  .or { display: flex; align-items: center; gap: 12px; color: var(--muted-foreground); font-size: 14px; }
  .or::before, .or::after { content: ""; flex: 1; height: 1px; background: var(--border); }
  .digits { font-size: 40px; font-weight: 700; letter-spacing: 0.08em; font-variant-numeric: tabular-nums; }
</style>
