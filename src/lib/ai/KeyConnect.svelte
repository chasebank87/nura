<script lang="ts">
  // Connect (code or key) with the key's status, limit and expiry (spec §6.4). The Settings page places it.
  import { asError, call, explain } from "$lib/app/call";
  import { here } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { expiryText, limitText, refusalText, REMIND, statusFailureText, type KeyStatus, type Saving } from "./key";

  const uid = $props.id();
  let key = $state.raw<KeyStatus>();
  let pasted = $state("");
  let busy = $state(false);
  let opened = $state(false);
  let note = $state("");
  let problem = $state("");

  const savedDay = (at: number) => new Date(at * 1000).toLocaleDateString(undefined, { dateStyle: "long" });

  async function load() {
    try {
      key = await call<KeyStatus>("ai_key_status");
    } catch (error) {
      problem = explain(asError(error));
    }
  }
  void load();

  async function connect() {
    note = problem = "";
    try {
      opened = await call<boolean>("ai_key_connect");
      if (!opened) problem = "Nura couldn't open OpenRouter in your browser.";
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const input = pasted;
    // The field forgets the text at once. Rust hands it to the Keychain side and zeroizes its copy.
    pasted = "";
    if (!input.trim()) return;
    busy = true;
    note = problem = "";
    try {
      const done = await call<Saving>("ai_key_save", { input });
      if (done.outcome === "saved") {
        key = done.key;
        opened = false;
        note = `Key saved on ${here}.`;
      } else {
        problem = refusalText(done.reason);
      }
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  async function remove() {
    note = problem = "";
    try {
      if (await call<boolean>("ai_key_remove")) {
        note = `The key is removed from ${here}. It still works on openrouter.ai until you delete it there.`;
      } else {
        problem = `Nura couldn't remove the key from the Keychain on ${here}.`;
      }
      await load();
    } catch (error) {
      problem = explain(asError(error));
    }
  }
</script>

<section class="card grid grid-cols-1 gap-4" aria-labelledby="{uid}-key">
  <div class="grid gap-1">
    <h2 id="{uid}-key">OpenRouter key</h2>
    <p class="text-muted-foreground text-sm">Each device has its own key, kept in its Keychain. It isn't synced or backed up.</p>
  </div>

  {#if key?.saved_at}
    <div class="grid gap-1 text-sm" aria-live="polite">
      <p>Saved {savedDay(key.saved_at)}.</p>
      {#if key.limits}
        <p>{limitText(key.limits)}.</p>
        <p>{expiryText(key.limits.expires_at)}.</p>
      {:else if key.failure}
        <p class="text-muted-foreground">{statusFailureText(key.failure)}</p>
      {/if}
    </div>
    {#if key.remind}<p class="note">{REMIND}</p>{/if}
    <div><Button variant="secondary" disabled={busy} onclick={remove}>Remove key</Button></div>
  {/if}

  <div class="grid gap-3">
    <div class="flex flex-wrap items-center gap-3">
      <Button variant={key?.saved_at ? "secondary" : "default"} disabled={busy} onclick={connect}>Get a code</Button>
      <span class="text-muted-foreground text-sm">{opened ? "Sign in on the OpenRouter page, then paste the code it shows." : "Opens OpenRouter in your browser."}</span>
    </div>
    <form class="flex flex-wrap items-end gap-2" onsubmit={save}>
      <div class="grid min-w-56 flex-1 gap-1.5">
        <Label for="{uid}-paste">Code or key</Label>
        <Input id="{uid}-paste" type="password" autocomplete="off" spellcheck={false} bind:value={pasted} disabled={busy} />
      </div>
      <Button type="submit" disabled={busy || !pasted.trim()}>{busy ? "Checking" : key?.saved_at ? "Replace key" : "Save"}</Button>
    </form>
  </div>

  {#if note}<p class="note" role="status">{note}</p>{/if}
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
</section>
