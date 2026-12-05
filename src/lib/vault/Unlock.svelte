<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import Nura from "$lib/nura/Nura.svelte";
  import Sea from "$lib/nura/Sea.svelte";
  import Restore from "$lib/settings/Restore.svelte";
  import { asError, explain, vault, type Status } from "./api";

  let { status, done }: { status: Status; done: () => void } = $props();

  const touch = $derived(status.touch_available && status.touch_enabled);
  const finger = $derived(status.biometry === "Touch ID");
  // svelte-ignore state_referenced_locally
  let typing = $state(!touch);
  let restoring = $state(false);
  let passphrase = $state("");
  let busy = $state(false);
  let problem = $state("");
  // svelte-ignore state_referenced_locally
  let wait = $state(status.wait_seconds);

  $effect(() => {
    if (wait <= 0) return;
    const timer = setTimeout(() => (wait -= 1), 1000);
    return () => clearTimeout(timer);
  });

  async function attempt(work: () => Promise<void>) {
    busy = true;
    problem = "";
    try {
      await work();
      done();
    } catch (raw) {
      const error = asError(raw);
      wait = error.wait_seconds ?? 0;
      problem = explain(error);
      if (error.code === "touch_invalidated" || error.code === "touch_unavailable") typing = true;
    } finally {
      passphrase = "";
      busy = false;
    }
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    attempt(() => vault.unlock(passphrase));
  }
</script>

<Sea>
  <Nura mood={problem ? "worry" : "sleep"} prop={typing ? "key" : null} size={180} />
  <h1>Nura is locked</h1>
  {#if restoring}
    <Restore hasVault cancel={() => (restoring = false)} />
  {:else if typing}
    <form class="panel" onsubmit={submit}>
      <Label for="passphrase">Passphrase</Label>
      <Input id="passphrase" type="password" autocomplete="current-password" bind:value={passphrase} required />
      <p class="problem" role="alert">{problem}</p>
      {#if wait > 0}<p class="text-sm">You can try again in {wait} {wait === 1 ? "second" : "seconds"}.</p>{/if}
      <Button type="submit" disabled={busy || wait > 0 || !passphrase}>{busy ? "Opening" : "Unlock"}</Button>
      {#if touch}<Button variant="ghost" disabled={busy} onclick={() => (typing = false)}>Use {status.biometry}</Button>{/if}
    </form>
  {:else}
    <p>{finger ? "Touch the sensor to wake Nura." : `Use ${status.biometry} to wake Nura.`}</p>
    <p class="problem" role="alert">{problem}</p>
    <button type="button" class="finger" class:waiting={busy} disabled={busy} aria-label={busy ? `Waiting for ${status.biometry}` : `Use ${status.biometry}`} onclick={() => attempt(vault.unlockTouch)}>
      <svg width="50" height="50" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true">
        {#if finger}
          <path d="M12 10a2 2 0 0 0-2 2c0 1 0 2.6-.3 4" /><path d="M14 13.1c0 2.4 0 6.4-1 8.9" /><path d="M17.3 21c.1-.6.4-2.3.5-3" /><path d="M2 12a10 10 0 0 1 18-6" /><path d="M21.8 16c.2-2 .1-5.4 0-6" /><path d="M5 19.5C5.5 18 6 15 6 12a6 6 0 0 1 .3-2" /><path d="M8.7 22c.2-.7.5-1.3.6-2" /><path d="M9 6.8a6 6 0 0 1 9 5.2v2" />
        {:else}
          <path d="M3 8V5a2 2 0 0 1 2-2h3" /><path d="M16 3h3a2 2 0 0 1 2 2v3" /><path d="M21 16v3a2 2 0 0 1-2 2h-3" /><path d="M8 21H5a2 2 0 0 1-2-2v-3" /><path d="M9 9v1" /><path d="M15 9v1" /><path d="M12 9v4h-1" /><path d="M9 16c1.7 1.3 4.3 1.3 6 0" />
        {/if}
      </svg>
    </button>
    {#if busy}<p role="status">Waiting for {status.biometry}</p>{/if}
    <Button size="lg" variant="secondary" disabled={busy} onclick={() => (typing = true)}>Use passphrase</Button>
  {/if}
  {#if !restoring}<Button variant="ghost" disabled={busy} onclick={() => (restoring = true)}>Restore a backup</Button>{/if}
</Sea>

<style>
  .finger { position: relative; display: grid; place-items: center; width: 88px; height: 88px; margin: 14px; border-radius: var(--pebble-1); background: #f4b8e4; color: #3b2a4b; transition: transform 0.25s cubic-bezier(0.3, 1.8, 0.5, 1), border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  @media (hover: hover) { .finger:hover { transform: scale(1.07); border-radius: var(--pebble-2); } }
  .finger:focus-visible { outline: 3px solid currentColor; outline-offset: 4px; }
  .finger::before, .finger::after { content: ""; position: absolute; inset: -9px; border: 2px solid #f4b8e4; border-radius: var(--pebble-3); }
  .finger::after { border-radius: var(--pebble-4); }
  .finger::after { display: none; }
  @media (prefers-reduced-motion: no-preference) {
    .finger::before, .finger::after { display: block; animation: ripple 2.6s infinite; }
    .finger::after { animation-delay: 1.3s; }
    .finger path { stroke-dasharray: 60; }
    .waiting path { animation: scan 2.6s infinite; }
  }
  @media (prefers-reduced-motion: reduce) { .finger { transition: none; } .finger:hover { transform: none; } }
  @keyframes ripple { from { opacity: 0.75; transform: scale(0.9); } to { opacity: 0; transform: scale(1.42); } }
  @keyframes scan { 0%, 20% { stroke-dashoffset: 60; } 60%, 100% { stroke-dashoffset: 0; } }
</style>
