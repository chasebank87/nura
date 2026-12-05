<script lang="ts">
  import { toast } from "svelte-sonner";
  import { asError } from "$lib/app/call";
  import { ios, saveAction, saved } from "$lib/app/device";
  import { plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import FreshCheck from "$lib/customers/FreshCheck.svelte";
  import { vault } from "$lib/vault/api";
  import { exportProblem, reports, type ListName, type Wanted } from "./api";
  // Saves exactly the listed records as CSV. Protected fields start off and need a new check each time.
  let { list, count, ids }: { list: ListName; count: number; ids: () => string[] | Promise<string[]> } = $props();

  const status = new Loaded(vault.status);
  const touch = $derived(!!status.data?.touch_enabled && !!status.data.touch_available);
  let open = $state(false);
  let choices = $state<{ key: string; label: string }[]>([]);
  let columns = $state<string[]>([]);
  let secret = $state<Wanted["protected"]>([]);
  let busy = $state(false);
  let problem = $state("");
  const some = $derived(columns.length + secret.length > 0);

  async function start() {
    open = true;
    problem = "";
    secret = [];
    try {
      choices = await reports.columns(list);
      columns = choices.map((c) => c.key).filter((key) => !["notes", "birth_date", "allowance", "allowance_on"].includes(key));
    } catch (error) {
      problem = exportProblem(asError(error));
    }
  }

  async function save(passphrase: string | null) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      const wanted = { list, ids: await ids(), columns: $state.snapshot(columns), protected: $state.snapshot(secret) };
      if (await reports.exportList(wanted, passphrase)) {
        open = false;
        toast.success(`${saved} ${plural(wanted.ids.length, "record")}. The file is not encrypted.`);
      }
    } catch (error) {
      problem = exportProblem(asError(error));
      void status.reload();
    } finally {
      busy = false;
    }
  }
</script>

<button type="button" class="pill" disabled={count === 0} onclick={start}>Export CSV</button>
<Dialog.Root bind:open>
  <Dialog.Content interactOutsideBehavior="ignore">
    <Dialog.Header>
      <Dialog.Title>Export {plural(count, "record")}?</Dialog.Title>
      <Dialog.Description>The file has the records in this list now. It will not be encrypted, so anyone who opens it can read it.</Dialog.Description>
    </Dialog.Header>
    <fieldset class="grid max-h-60 grid-cols-2 gap-1.5 overflow-auto p-1">
      <legend class="mb-1 font-bold">Columns</legend>
      {#each choices as c (c.key)}<label class="flex items-center gap-2"><input type="checkbox" value={c.key} bind:group={columns} />{c.label}</label>{/each}
    </fieldset>
    {#if list === "customers"}
      <fieldset class="grid gap-1.5 p-1">
        <legend class="mb-1 font-bold">Protected details</legend>
        <p class="text-muted-foreground text-sm">Off unless you turn them on. Each export needs a new check.</p>
        <label class="flex items-center gap-2"><input type="checkbox" value="ssn" bind:group={secret} />Social Security number</label>
        <label class="flex items-center gap-2"><input type="checkbox" value="medicare_id" bind:group={secret} />Medicare ID</label>
      </fieldset>
    {/if}
    {#if secret.length}
      <FreshCheck {touch} {busy} {problem} action={ios ? "Share" : "Choose a place and export"} check={save} cancel={() => (open = false)} />
    {:else}
      <p class="problem text-destructive" role="alert">{problem}</p>
      <Dialog.Footer>
        <Button variant="secondary" onclick={() => (open = false)}>Cancel</Button>
        <Button disabled={busy || !some} onclick={() => save(null)}>{saveAction}</Button>
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>
