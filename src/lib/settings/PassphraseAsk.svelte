<script lang="ts">
  import type { Snippet } from "svelte";
  import Ask from "$lib/app/Ask.svelte";
  import { say } from "./api";
  import Passphrase from "./Passphrase.svelte";
  // A serious action that needs a fresh passphrase check.
  let { open = $bindable(), title, detail = "", action, run, children }: {
    open: boolean; title: string; detail?: string; action: string; run: (passphrase: string) => Promise<void>; children?: Snippet;
  } = $props();
  let passphrase = $state("");
  let problem = $state("");

  $effect(() => { if (!open) passphrase = problem = ""; });

  async function confirm() {
    problem = "";
    try {
      await run(passphrase);
      return true;
    } catch (error) {
      problem = say(error);
      return false;
    } finally {
      passphrase = "";
    }
  }
</script>

<Ask bind:open {title} {detail} {action} danger disabled={!passphrase} onconfirm={confirm}>
  {@render children?.()}
  <Passphrase bind:value={passphrase} {problem} />
</Ask>
