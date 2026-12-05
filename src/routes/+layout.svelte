<script lang="ts">
  import "../app.css";
  import { onMount } from "svelte";
  import { scroller } from "$lib/app/scroll";
  import Shell from "$lib/app/Shell.svelte";
  import { watchTouch } from "$lib/app/touch";
  import Nura from "$lib/nura/Nura.svelte";
  import Sea from "$lib/nura/Sea.svelte";
  import { asError, explain, vault, type Status } from "$lib/vault/api";
  import Setup from "$lib/vault/Setup.svelte";
  import Unlock from "$lib/vault/Unlock.svelte";

  // Going back returns to the same position.
  export const snapshot = { capture: scroller.capture, restore: scroller.restore };

  let { children } = $props();
  let status = $state<Status>();
  let problem = $state("");
  // Setup makes the vault before its last step, so it decides when it is finished.
  let settingUp = $state(false);

  async function refresh() {
    try {
      status = await vault.status();
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  onMount(watchTouch);
  // iOS can start Nura in the background while the device is locked, when the key file can't be read yet.
  // Coming to the screen reads the status again, so the lock screen offers Face ID once it can.
  onMount(() => {
    const seen = () => document.visibilityState === "visible" && status?.state === "locked" && void refresh();
    document.addEventListener("visibilitychange", seen);
    return () => document.removeEventListener("visibilitychange", seen);
  });
  onMount(async () => {
    await refresh();
    settingUp = status?.state === "new";
  });
</script>

{#if problem}
  <Sea><Nura mood="worry" size={150} /><h1>Nura couldn't start</h1><p role="alert">{problem}</p></Sea>
{:else if !status}
  <Sea><p>Opening Nura</p></Sea>
{:else if settingUp}
  <Setup touchAvailable={status.touch_available} biometry={status.biometry} done={async () => { await refresh(); settingUp = false; }} />
{:else if status.state === "open"}
  <Shell>{@render children()}</Shell>
{:else}
  <Unlock {status} done={refresh} />
{/if}
