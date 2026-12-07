<script lang="ts">
  // The confirmation for an action Nura proposed. The effect and every name are read from the vault on this device; the
  // model only learns whether the user confirmed. A web search has its own dialog, with the scope's pickers. Rust checks each person's permission again on Confirm, and a lock
  // since the dialog opened makes Confirm write nothing.
  import QuickLog from "$lib/activities/QuickLog.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import ClientFields from "$lib/reports/ClientFields.svelte";
  import EmailBody from "$lib/reports/EmailBody.svelte";
  import { fromFile, type Email, type EmailDialog } from "$lib/reports/email";
  import Drafts from "./Drafts.svelte";
  import Research from "./Research.svelte";
  import { draftRequest } from "./draft";
  import { CHECK_FIRST, NOT_SENT, type Choice, canConfirm, confirmLabel, effect as effectLine, group, leftOut, leftOutLine, quickLog, reasonLabel, saveCall, title, type Pending } from "./action";

  type Member = { id: string; label: string };
  let { conversation, onanswered }: { conversation: string; onanswered: (turn: string | null) => void } = $props();
  const uid = $props.id();

  let pending = $state.raw<Pending | null>(null);
  let names = $state.raw<Record<string, Member[]>>({});
  let busy = $state(false);
  let problem = $state("");
  // Quick Log saved the activity itself; closing it after that is not a "no".
  let saved = false;
  // The email dialog and the retirement report's picker: what the user chose, and what Rust says about it.
  let email = $state<Email>();
  let emailShown = $state<EmailDialog | null>(null);
  let retirementFields = $state<string[]>([]);
  // Neither compose path works here: offer to save the PDF and open a new email.
  let fallback = $state(false);

  $effect(() => void open(conversation));

  async function open(talk: string) {
    pending = null;
    names = {};
    problem = "";
    email = undefined;
    emailShown = null;
    retirementFields = [];
    fallback = false;
    try {
      const found = await call<Pending | null>("ai_pending", { conversation: talk });
      if (talk !== conversation) return;
      pending = found;
      const labelled: Record<string, Member[]> = {};
      for (const g of found?.groups ?? []) {
        if (!g.ids.length) continue;
        labelled[g.group] = await call<Member[]>("ai_labels", { kind: g.kind, ids: g.ids }).catch(() => []);
      }
      names = labelled;
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  function choice(p: Pending): Choice {
    if (p.tool === "export_retirement_pdf") return { clients: true, fields: $state.snapshot(retirementFields) };
    return { clients: email?.clients ?? false, fields: [...(email?.fields ?? [])] };
  }

  async function answer(confirmed: boolean) {
    if (!pending || busy) return;
    busy = true;
    problem = "";
    try {
      const save = confirmed ? saveCall(pending, choice(pending)) : null;
      if (save) {
        const result = await call<unknown>(save.command, save.args);
        // The save panel's or the email's Cancel keeps the dialog open, so the user can try again or decline.
        if (result === false || result === "cancelled") return;
        if (result === "unavailable") {
          fallback = true;
          return;
        }
      }
      await done(confirmed);
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  async function done(confirmed: boolean) {
    if (!pending) return;
    const turn = await call<string | null>("ai_confirm", { conversation, confirmed, epoch: pending.epoch });
    pending = null;
    onanswered(turn);
  }

  /** Saves the PDF where the user picks, then opens a new email without it. */
  async function saveInstead() {
    if (!pending || !email || busy) return;
    busy = true;
    problem = "";
    try {
      if (await call<boolean>("report_email_fallback", { request: $state.snapshot(email) })) await done(true);
    } catch (error) {
      problem = explain(asError(error));
    } finally {
      busy = false;
    }
  }

  const log = $derived(pending ? quickLog(pending) : null);
  const line = $derived(pending ? leftOutLine(pending) : null);
</script>

{#if pending?.tool === "web_research"}
  <Research {conversation} pending={pending} onanswered={(turn) => { pending = null; onanswered(turn); }} />
{:else if pending && log}
  <QuickLog to={log.to} given={log.given} onsaved={() => { saved = true; void answer(true); }} onclose={() => { if (!saved) void answer(false); }} />
{:else if pending}
  {@const p = pending}
  {@const included = names.included ?? []}
  {@const check = names.check_first ?? []}
  <Dialog.Root bind:open={() => pending !== null, (open) => { if (!open) void answer(false); }}>
    <Dialog.Content class="action {p.tool === 'draft_message' ? 'sm:max-w-2xl' : 'sm:max-w-lg'}" aria-describedby="{uid}-effect">
      <Dialog.Header>
        <Dialog.Title>{title(p.tool)}</Dialog.Title>
        <Dialog.Description id="{uid}-effect">{p.tool === "email_report" ? (emailShown?.line ?? "") : effectLine(p)}</Dialog.Description>
      </Dialog.Header>
      {#if included.length}
        <details class="group" open={included.length <= 5}>
          <summary>{["create_tasks", "export_mailing", "draft_message"].includes(p.tool) ? "Included" : "In this list"} <span class="count">{group(p, "included").length}</span></summary>
          <ul>{#each included as m (m.id)}<li>{m.label}</li>{/each}</ul>
        </details>
      {/if}
      {#if line}
        <p class="note">{line}</p>
        {#each leftOut(p) as g (g.group)}
          <details class="group">
            <summary>{reasonLabel(g.group)} <span class="count">{g.ids.length}</span></summary>
            <ul>{#each names[g.group] ?? [] as m (m.id)}<li>{m.label}</li>{/each}</ul>
          </details>
        {/each}
      {/if}
      {#if group(p, "check_first").length}
        <section class="check" aria-labelledby="{uid}-check">
          <h3 id="{uid}-check">{CHECK_FIRST}</h3>
          <p class="text-muted-foreground text-sm">They may be in an enrollment period. Nothing is added for them.</p>
          <ul>{#each check as m (m.id)}<li>{m.label}</li>{/each}</ul>
        </section>
      {/if}
      {#if p.tool === "draft_message"}
        {@const request = draftRequest(p.file)}
        {#if request && request.ids.length}<Drafts {request} />{/if}
      {/if}
      {#if p.tool === "email_report"}
        {@const base = fromFile(p.file)}
        {#if base}<EmailBody {base} bind:request={email} bind:shown={emailShown} />{/if}
        {#if fallback && emailShown}
          <section class="check" aria-labelledby="{uid}-fallback">
            <p id="{uid}-fallback">{emailShown.fallback}</p>
            <Button class="justify-self-start" disabled={busy} onclick={saveInstead}>Save the PDF</Button>
          </section>
        {/if}
      {:else if p.tool === "export_retirement_pdf"}
        <ClientFields bind:fields={retirementFields} />
        <p class="text-muted-foreground text-sm">Social Security numbers and Medicare IDs are never in this file.</p>
      {/if}
      {#if p.groups.length}<p class="text-muted-foreground text-xs">{NOT_SENT}</p>{/if}
      {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
      <Dialog.Footer>
        <Button variant="secondary" disabled={busy} onclick={() => answer(false)}>Cancel</Button>
        {#if !fallback}<Button disabled={busy || !canConfirm(p) || (p.tool === "email_report" && !emailShown)} onclick={() => answer(true)}>{busy ? "Working" : confirmLabel(p.tool)}</Button>{/if}
      </Dialog.Footer>
    </Dialog.Content>
  </Dialog.Root>
{:else if problem}
  <p class="note bad" role="alert">{problem}</p>
{/if}

<style>
  :global([data-slot="dialog-content"].action) { max-height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 2rem); overflow: auto; }
  .group { padding: 8px 14px; border-radius: var(--pebble-2); background: var(--section-soft); }
  .group summary { display: flex; align-items: center; gap: 8px; min-height: 36px; cursor: pointer; font-weight: 700; }
  .group summary::first-letter { text-transform: uppercase; }
  .count { margin-left: auto; font-variant-numeric: tabular-nums; color: var(--muted-foreground); }
  .group ul, .check ul { display: grid; gap: 2px; max-height: 12rem; overflow: auto; padding: 4px 0 6px; }
  .check { display: grid; gap: 6px; padding: 12px 14px; border-radius: var(--pebble-3); outline: 2px solid var(--section); }
  .check h3 { font-weight: 800; }
  @media (pointer: coarse) { .group summary { min-height: 44px; } }
</style>
