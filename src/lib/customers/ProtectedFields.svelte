<script lang="ts">
  import { onDestroy } from "svelte";
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { act, asError, explain } from "$lib/app/call";
  import { here } from "$lib/app/device";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import Nura from "$lib/nura/Nura.svelte";
  import { explain as explainVault, vault } from "$lib/vault/api";
  import { secretName, secrets, type Field, type Protected } from "./api";
  import FreshCheck from "./FreshCheck.svelte";

  let { customer, saved }: { customer: string; saved: Protected[] } = $props();
  const SECONDS = 60;
  const uid = $props.id();
  const status = new Loaded(vault.status);
  const touch = $derived(!!status.data?.touch_enabled && !!status.data.touch_available);
  const fields: Field[] = ["ssn", "medicare_id"];

  let checking = $state<Field>();
  let shown = $state<{ field: Field; value: string; until: number }>();
  let left = $state(0);
  let editing = $state<Field>();
  let typed = $state("");
  let twins = $state<{ id: string; name: string }[]>([]);
  let clearing = $state(false);
  let cleared = $state<Field>("ssn");
  let busy = $state(false);
  let problem = $state("");
  let alive = true;
  let timer: ReturnType<typeof setInterval> | undefined;

  function hide() {
    clearInterval(timer);
    shown = undefined;
  }
  onDestroy(() => { alive = false; hide(); typed = ""; });

  function reset() {
    hide();
    checking = editing = undefined;
    typed = problem = "";
    twins = [];
  }

  function ask(field: Field) {
    reset();
    checking = field;
    if (touch) void reveal(null);
  }

  async function reveal(passphrase: string | null) {
    const field = checking;
    if (!field || busy) return;
    busy = true;
    problem = "";
    try {
      const value = await secrets.reveal(customer, field, passphrase);
      // The user may have left the record or cancelled while the check ran.
      if (!alive || checking !== field) return;
      checking = undefined;
      shown = { field, value, until: Date.now() + SECONDS * 1000 };
      left = SECONDS;
      timer = setInterval(() => {
        left = Math.max(0, Math.ceil(((shown?.until ?? 0) - Date.now()) / 1000));
        if (left === 0) hide();
      }, 250);
    } catch (raw) {
      const error = asError(raw);
      problem = error.code === "wrong_passphrase" && error.wait_seconds ? `That passphrase didn't match. Wait ${error.wait_seconds} seconds.`
        : error.code === "wait" ? `Too many tries. Wait ${error.wait_seconds} seconds.` : error.code === "not_found" ? explain(error) : explainVault(error);
      void status.reload();
    } finally {
      busy = false;
    }
  }

  async function copy() {
    if (!shown) return;
    try {
      await secrets.copy(shown.value);
      toast.success("Copied. It won't reach your other devices, and the clipboard clears in 30 seconds.");
    } catch {
      toast.error("Couldn't copy the value.");
    }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const field = editing;
    if (!field || busy) return;
    busy = true;
    problem = "";
    try {
      if (twins.length === 0) {
        twins = await secrets.matches(customer, field, typed);
        if (twins.length) return;
      }
      const value = typed;
      if (await act(() => secrets.save(customer, field, value), `${secretName(field)} saved`)) reset();
    } catch (raw) {
      const error = asError(raw);
      problem = error.code !== "invalid" ? explain(error)
        : field === "ssn" ? "Enter the nine digits of a valid Social Security number." : "Enter the 11 characters printed on the Medicare card.";
    } finally {
      busy = false;
    }
  }

  const grouped = (field: Field, v: string) =>
    field === "ssn" && v.length === 9 ? `${v.slice(0, 3)}-${v.slice(3, 5)}-${v.slice(5)}` : field === "medicare_id" && v.length === 11 ? `${v.slice(0, 4)}-${v.slice(4, 7)}-${v.slice(7)}` : v;
  const masked = (item: Protected | undefined) => (item ? (item.last4 ? `Hidden, ends in ${item.last4}` : "Hidden") : "Not set");
</script>

<svelte:document onvisibilitychange={() => document.hidden && hide()} />

<section class="card grid gap-3">
  <div class="flex items-center gap-3"><Nura mood="happy" prop="key" size={50} /><h2>Protected details</h2></div>
  {#each fields as field (field)}
    {@const item = saved.find((s) => s.field === field)}
    <div class="grid gap-2" role="group" aria-label={secretName(field)}>
      <div class="flex flex-wrap items-center gap-2"><span class="text-muted-foreground flex-1">{secretName(field)}</span><b>{shown?.field === field ? "Shown below" : masked(item)}</b></div>
      {#if shown?.field === field}
        <div class="note grid gap-2" aria-live="polite">
          <p class="value" oncopy={(e) => e.preventDefault()}>{grouped(field, shown.value)}</p>
          <p class="text-sm" aria-live="off">Hides in {left} seconds. Use the Copy button. The copy stays on {here} and clears after 30 seconds.</p>
          <div class="flex gap-2"><Button size="sm" onclick={copy}>Copy</Button><Button size="sm" variant="secondary" onclick={hide}>Hide now</Button></div>
        </div>
      {:else if checking === field}
        <FreshCheck {touch} {busy} {problem} action="Reveal" check={reveal} cancel={reset} />
      {:else if editing === field}
        <form class="grid gap-2" onsubmit={save}>
          <Label for="{uid}-{field}">New {secretName(field)}</Label>
          <Input id="{uid}-{field}" autocomplete="off" spellcheck={false} bind:value={typed} oninput={() => { twins = []; problem = ""; }} aria-invalid={!!problem} aria-describedby="{uid}-{field}-note" />
          <p id="{uid}-{field}-note" class="problem text-destructive" role="alert">{problem}</p>
          {#if twins.length}<p class="note text-sm" role="alert">Another customer has this value: {#each twins as t, i (t.id)}{i ? ", " : ""}<a class="underline" href="/customers/{t.id}">{t.name}</a>{/each}. <a class="underline" href="/customers/merge?keep={twins[0].id}&other={customer}">Review merge</a></p>{/if}
          <p class="text-muted-foreground text-sm">Unsaved text here is not kept as a draft. If the vault locks, type it again.</p>
          <div class="flex gap-2"><Button size="sm" type="submit" disabled={busy || !typed.trim()}>{twins.length ? "Save anyway" : "Save"}</Button><Button size="sm" variant="ghost" onclick={reset}>Cancel</Button></div>
        </form>
      {:else}
        <div class="flex flex-wrap gap-2">
          {#if item}<Button size="sm" variant="secondary" aria-label="Reveal {secretName(field)}" onclick={() => ask(field)}>Reveal</Button>{/if}
          <Button size="sm" variant="secondary" aria-label="{item ? 'Replace' : 'Add'} {secretName(field)}" onclick={() => { reset(); editing = field; }}>{item ? "Replace" : "Add"}</Button>
          {#if item}<Button size="sm" variant="ghost" aria-label="Clear {secretName(field)}" onclick={() => { reset(); cleared = field; clearing = true; }}>Clear</Button>{/if}
        </div>
      {/if}
    </div>
  {/each}
</section>
<Ask bind:open={clearing} title="Clear the {secretName(cleared)}?" detail="You can undo this until the vault locks." action="Clear" danger onconfirm={async () => (await act(() => secrets.save(customer, cleared, null), `${secretName(cleared)} cleared`)) !== null} />

<style>
  .value { text-align: center; font-size: 1.5rem; font-weight: 800; letter-spacing: 0.04em; font-variant-numeric: tabular-nums; -webkit-user-select: none; user-select: none; }
</style>
