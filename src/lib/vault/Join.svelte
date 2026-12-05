<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { ios } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { Label } from "$lib/components/ui/label";
  import Passphrase from "$lib/settings/Passphrase.svelte";
  import { sayPairing, sayScan, sync, type Join } from "$lib/settings/api";

  // Joins this device to a vault on another device with a pairing code: scanned with the camera on iOS, or
  // pasted, or read from a text file.
  let { done, cancel }: { done: () => void; cancel: () => void } = $props();

  let step = $state<"enter" | "code" | "passphrase">("enter");
  let text = $state("");
  let join = $state<Join | null>(null);
  let passphrase = $state("");
  let problem = $state("");
  let busy = $state(false);
  let timer: ReturnType<typeof setInterval> | undefined;
  let heading: HTMLElement;
  let picker = $state<HTMLInputElement>();
  let fileName = $state("");
  onMount(() => heading.focus());

  const until = (at: number) => new Date(at * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

  function stop() {
    if (timer) clearInterval(timer);
    timer = undefined;
  }
  onDestroy(stop);

  async function read(event: Event) {
    const file = (event.currentTarget as HTMLInputElement).files?.[0];
    if (!file) return;
    fileName = file.name;
    // A pairing code is about 190 characters. Anything much larger isn't one.
    text = file.size > 4096 ? "" : (await file.text()).trim();
    if (!text) problem = "That file doesn't hold a pairing code.";
  }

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
      {#if ios}<div><Button type="button" disabled={busy} onclick={scan}>Scan the code</Button></div>{/if}
      <Label for="pairing">{ios ? "Or paste the pairing code" : "Paste the pairing code"}</Label>
      <textarea id="pairing" class="code-text" rows="3" bind:value={text} autocomplete="off" spellcheck="false" required></textarea>
      <div class="flex min-w-0 flex-wrap items-center gap-2">
        <Button type="button" variant="outline" size="sm" onclick={() => picker?.click()}>Open a text file</Button>
        <span class="text-muted-foreground min-w-0 truncate text-sm">{fileName || "if the code was saved to one"}</span>
      </div>
      <input bind:this={picker} id="pairing-file" class="sr-only" type="file" accept=".txt,text/plain" tabindex="-1" aria-hidden="true" onchange={read} />
      <p class="problem" role="alert">{problem}</p>
      <div class="flex flex-wrap gap-2">
        <Button type="submit" disabled={busy || !text.trim()}>{busy ? "Connecting" : "Continue"}</Button>
        <Button variant="ghost" type="button" onclick={back}>Back</Button>
      </div>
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
  .digits { font-size: 40px; font-weight: 700; letter-spacing: 0.08em; font-variant-numeric: tabular-nums; }
</style>
