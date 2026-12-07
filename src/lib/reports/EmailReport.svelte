<script lang="ts">
  // The Email button beside the PDF export. Rust renders the PDF and opens the mail app with it attached; the user
  // picks who it goes to and presses Send. It works with the assistant off.
  import { asError, call, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import EmailBody from "./EmailBody.svelte";
  import type { Email, EmailDialog, Outcome } from "./email";

  let { base }: { base: Email } = $props();
  const uid = $props.id();
  let open = $state(false);
  let request = $state<Email>();
  let shown = $state<EmailDialog | null>(null);
  let busy = $state(false);
  let fallback = $state(false);
  let problem = $state("");

  function start() {
    // The last dialog's words were for the report shown then; Open Mail waits for this one's.
    shown = null;
    fallback = false;
    problem = "";
    open = true;
  }

  async function send() {
    if (!request || busy) return;
    busy = true;
    problem = "";
    try {
      const outcome = await call<Outcome>("report_email", { request: $state.snapshot(request) });
      if (outcome === "unavailable") fallback = true;
      else open = false;
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  async function saveInstead() {
    if (!request || busy) return;
    busy = true;
    problem = "";
    try {
      if (await call<boolean>("report_email_fallback", { request: $state.snapshot(request) })) open = false;
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }
</script>

<Button variant="secondary" onclick={start}>Email</Button>
<Dialog.Root bind:open>
  <Dialog.Content class="email sm:max-w-lg" aria-describedby="{uid}-line">
    <Dialog.Header>
      <Dialog.Title>Email this report</Dialog.Title>
      <Dialog.Description id="{uid}-line">{shown?.line ?? ""}</Dialog.Description>
    </Dialog.Header>
    {#if open}<EmailBody {base} bind:request bind:shown />{/if}
    {#if fallback && shown}
      <section class="fallback" aria-labelledby="{uid}-fallback">
        <p id="{uid}-fallback">{shown.fallback}</p>
        <Button disabled={busy} onclick={saveInstead}>Save the PDF</Button>
      </section>
    {/if}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
    <Dialog.Footer>
      <Button variant="secondary" disabled={busy} onclick={() => (open = false)}>Cancel</Button>
      {#if !fallback}<Button disabled={busy || !shown} onclick={send}>{busy ? "Working" : "Open Mail"}</Button>{/if}
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<style>
  :global([data-slot="dialog-content"].email) { max-height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 2rem); overflow: auto; }
  .fallback { display: grid; gap: 8px; justify-items: start; padding: 12px 14px; border-radius: var(--pebble-3); outline: 2px solid var(--section); }
</style>
