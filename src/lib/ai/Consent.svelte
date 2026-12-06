<script lang="ts">
  // The consent dialog (spec §10.6), shaped like the CMS download consent. The assistant stays off until Turn on.
  import Ask from "$lib/app/Ask.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { CONSENT } from "./copy";

  let { open = $bindable(), onturned }: { open: boolean; onturned?: (on: boolean) => void } = $props();
  let problem = $state("");

  async function agree() {
    problem = "";
    try {
      const on = await call<boolean>("ai_enabled_set", { on: true });
      onturned?.(on);
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }
</script>

<Ask bind:open title={CONSENT.title} action={CONSENT.action} cancel={CONSENT.cancel} onconfirm={agree}>
  <div class="grid gap-2 text-sm">
    {#each CONSENT.lines as line (line)}<p>{line}</p>{/each}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  </div>
</Ask>
