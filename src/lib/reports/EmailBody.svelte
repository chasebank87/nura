<script lang="ts">
  // What the email dialog shows under its first line: for the plan retirement report, "Include client list" with the
  // field picker, a preview of the columns and the consent rule; then where Mail keeps its copies. The words come from
  // Rust (`report_email_dialog`), asked again whenever the choice changes.
  import { untrack } from "svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { Switch } from "$lib/components/ui/switch";
  import ClientFields from "./ClientFields.svelte";
  import { INCLUDE, chosen, type Email, type EmailDialog } from "./email";

  let { base, request = $bindable(), shown = $bindable(null) }: { base: Email; request?: Email; shown?: EmailDialog | null } = $props();
  const uid = $props.id();
  // "Include client list" always starts off. Nura may preselect a few fields; the user's choice is what goes in.
  let clients = $state(false);
  let fields = $state<string[]>(untrack(() => [...base.fields]));
  let problem = $state("");
  // Only the newest answer counts.
  let asked = 0;

  const next = $derived(chosen(base, clients, fields));

  // The parent reads the choice back, and Rust words the dialog for it.
  $effect(() => {
    request = next;
    void ask(next);
  });

  async function ask(wanted: Email) {
    const mine = ++asked;
    try {
      const found = await call<EmailDialog>("report_email_dialog", { request: $state.snapshot(wanted) });
      if (mine === asked) {
        shown = found;
        problem = "";
      }
    } catch (error) {
      if (mine !== asked) return;
      // The words no longer match the choice, so Open Mail waits: the consent rule must be on screen whenever the
      // client list goes in.
      shown = null;
      problem = explain(asError(error));
    }
  }
</script>

{#if base.report === "plan_retirement"}
  <div class="flex items-center gap-3">
    <Switch id="{uid}-clients" bind:checked={clients} />
    <label for="{uid}-clients" class="font-bold">{INCLUDE}</label>
  </div>
  {#if clients}
    <ClientFields bind:fields />
    {#if shown}
      <section class="preview" aria-labelledby="{uid}-columns">
        <h3 id="{uid}-columns" class="font-extrabold">Columns</h3>
        <p>{shown.columns.join(", ")}</p>
      </section>
      {#if shown.policy_note}<p class="note">{shown.policy_note}</p>{/if}
    {/if}
  {/if}
{/if}
{#if shown}<p class="text-muted-foreground text-sm">{shown.copies}</p>{/if}
{#if problem}<p class="note bad" role="alert">{problem}</p>{/if}

<style>
  .preview { display: grid; gap: 4px; padding: 10px 14px; border-radius: var(--pebble-2); background: var(--section-soft); }
</style>
