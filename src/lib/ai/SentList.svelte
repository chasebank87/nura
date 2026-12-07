<script lang="ts">
  // "What Nura sent": every request this device made or stopped, newest first, with a filter for blocked ones.
  // Rows a restored backup brought from another device sit in their own group.
  import Ask from "$lib/app/Ask.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import { plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Label } from "$lib/components/ui/label";
  import { costText, OTHER_DEVICE, type SentRow } from "./sent";

  const uid = $props.id();
  let blocked = $state(false);
  let rows = $state.raw<SentRow[] | null>(null);
  let problem = $state("");
  let body = $state<string | null>(null);
  let clearing = $state(false);

  async function load() {
    try {
      rows = await call<SentRow[]>("ai_sent_list", { blocked, offset: null });
    } catch (error) {
      problem = explain(asError(error));
    }
  }
  $effect(() => {
    void blocked;
    void load();
  });

  async function view(row: SentRow) {
    const text = await call<string | null>("ai_sent_body", { id: row.id }).catch(() => null);
    if (!text) return void (body = "This request had no body. Nothing was sent.");
    try {
      body = JSON.stringify(JSON.parse(text), null, 2);
    } catch {
      body = text;
    }
  }

  async function clear() {
    try {
      await call<number>("ai_sent_delete_all");
      await load();
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  const when = (at: number) => new Date(at * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  const status = (r: SentRow) => r.status.replace(/_/g, " ");
  const mine = $derived(rows?.filter((r) => !r.other_device) ?? []);
  const theirs = $derived(rows?.filter((r) => r.other_device) ?? []);
</script>

{#snippet list(items: SentRow[])}
  <ul class="grid gap-2">
    {#each items as r (r.id)}
      <li class="row">
        <div class="min-w-0 flex-1">
          <p class="font-semibold">{when(r.at)} <Chip tone={r.status === "blocked" ? "bad" : r.status === "response_received" ? "good" : "plain"}>{status(r)}</Chip></p>
          <p class="text-muted-foreground text-sm">{r.delivery}{r.cost !== null ? ` Cost ${costText(r.cost)}.` : ""} {(r.bytes / 1024).toFixed(1)} KB.{r.suppressed ? ` ${plural(r.suppressed, "group")} hidden.` : ""}</p>
        </div>
        {#if r.bytes > 0}<Button size="sm" variant="secondary" onclick={() => view(r)}>View</Button>{/if}
      </li>
    {/each}
  </ul>
{/snippet}

<section class="card grid gap-3" aria-labelledby="{uid}-h">
  <div class="flex flex-wrap items-center gap-3">
    <h2 id="{uid}-h" class="flex-1">What Nura sent</h2>
    <Label class="flex items-center gap-2"><Checkbox bind:checked={blocked} />Blocked only</Label>
  </div>
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  {#if rows && rows.length === 0}<p class="text-muted-foreground">{blocked ? "Nothing was blocked." : "Nura hasn't sent anything from this device."}</p>{/if}
  {@render list(mine)}
  {#if theirs.length}<h3>{OTHER_DEVICE}</h3>{@render list(theirs)}{/if}
  {#if rows?.length}<div><Button variant="ghost" onclick={() => (clearing = true)}>Delete all</Button></div>{/if}
</section>

<Dialog.Root bind:open={() => body !== null, (open) => { if (!open) body = null; }}>
  <Dialog.Content class="sm:max-w-2xl">
    <Dialog.Header><Dialog.Title>Request</Dialog.Title><Dialog.Description>The exact bytes, as they left this device.</Dialog.Description></Dialog.Header>
    <pre class="body">{body}</pre>
  </Dialog.Content>
</Dialog.Root>
<Ask bind:open={clearing} title="Delete the record of what Nura sent?" detail="This removes the list on this device. It doesn't change your OpenRouter account." action="Delete all" danger onconfirm={clear} />

<style>
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border-radius: 18px; background: var(--background); }
  .body { max-height: 60vh; overflow: auto; padding: 12px; border-radius: 16px; background: var(--muted); font-size: 12px; white-space: pre-wrap; word-break: break-word; }
</style>
