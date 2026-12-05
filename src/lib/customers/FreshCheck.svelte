<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { bio } from "$lib/vault/api";
  // Asks for a fingerprint or the passphrase. Every use is a new check.
  let { touch, busy, problem, action, check, cancel }: {
    touch: boolean; busy: boolean; problem: string; action: string; check: (passphrase: string | null) => unknown; cancel?: () => void;
  } = $props();
  const uid = $props.id();
  let passphrase = $state("");

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const given = passphrase;
    passphrase = "";
    await check(given);
  }
</script>

<form class="grid gap-2" onsubmit={submit}>
  {#if touch}<Button disabled={busy} onclick={() => check(null)}>{action} with {bio.name}</Button>{/if}
  <Label for={uid}>{touch ? "Or use your passphrase" : "Passphrase"}</Label>
  <Input id={uid} type="password" autocomplete="off" bind:value={passphrase} aria-invalid={!!problem} aria-describedby="{uid}-note" />
  <p id="{uid}-note" class="problem text-destructive" role="alert">{problem}</p>
  <div class="flex flex-wrap gap-2">
    <Button type="submit" variant="secondary" disabled={busy || !passphrase}>{busy ? "Checking" : `${action} with passphrase`}</Button>
    {#if cancel}<Button variant="ghost" onclick={cancel}>Cancel</Button>{/if}
  </div>
</form>
