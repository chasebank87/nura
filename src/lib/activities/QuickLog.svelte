<script lang="ts">
  import { tick } from "svelte";
  import { ExternalLink } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import Field from "$lib/app/Field.svelte";
  import { Form, goWith } from "$lib/app/form.svelte";
  import { call } from "$lib/app/call";
  import { addDays, day, todayText } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { followTitle, fullForm, fullValues, handOver, handoff, handoffDraft, handoffOf, nowTime, quickDraft, type Handoff, type LogFor } from "$lib/app/shortcuts";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import { consent } from "$lib/customers/api";
  import { filled, tasks } from "$lib/tasks/api";
  import Picker from "$lib/tasks/Picker.svelte";
  import { activities, types } from "./api";
  import TypeIcon from "./TypeIcon.svelte";

  // Logs an activity over the page that is open. Shell mounts it while it shows, so each opening starts a new form.
  // Nura's log_activity opens it with the type, day and follow-up filled in; the user still types the notes and saves.
  // A plan comparison card also fills in template notes, which the user edits; its type is made on Save when missing.
  type Given = { type_id: string; date: string; follow_date: string; notes?: string; type_name?: string; nura?: boolean };
  let { to, given, onsaved, onclose }: { to: LogFor; given?: Given; onsaved?: () => void; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  const start = to;
  // svelte-ignore state_referenced_locally
  const first = given;
  const form = new Form(quickDraft(start), {
    type_id: first?.type_id ?? "", date: first?.date || todayText(), time: nowTime(), notes: first?.notes ?? "",
    customer_id: start.customer, policy_id: start.policy, event_id: start.event, follow_date: first?.follow_date ?? "",
  });
  const links = new Loaded(tasks.links);
  const kinds = new Loaded(types.list);
  // Closing with changes asks first, the same question a form asks before the window closes.
  let dismissing = $state(false);
  const asking = $derived(dismissing || form.leaving !== null);
  // True while what was typed here moves to the full form.
  let moving = $state(false);
  let fields = $state<HTMLFormElement>();
  // Where focus was before the question, to go back to after "Keep editing".
  let before: HTMLElement | null = null;
  $effect.pre(() => {
    if (asking) before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  });
  const typeName = $derived(kinds.data?.find((t) => t.id === form.values.type_id)?.name ?? (form.values.type_id === first?.type_id ? first?.type_name : undefined));
  // A type Nura asked for that the vault doesn't have yet, such as Plan comparison: Save makes it.
  const coming = $derived(first?.type_name && kinds.data && !kinds.data.some((t) => t.id === first.type_id) ? first : null);
  const linked = $derived({ customer: form.values.customer_id as string, policy: form.values.policy_id as string, event: form.values.event_id as string });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (asking || moving) return;
    const { follow_date, ...v } = form.values;
    const follow = follow_date ? { title: followTitle(typeName), due_date: follow_date as string, due_time: null } : null;
    const receipt = await form.submit(() => activities.save(null, filled(v), null, follow, first?.nura ?? false), follow ? "Activity and follow-up saved" : "Activity saved");
    if (!receipt) return;
    onsaved?.();
    onclose();
  }

  function dismiss() {
    if (form.busy) return;
    if (form.dirty) dismissing = true;
    else onclose();
  }

  async function stay() {
    dismissing = false;
    form.stay();
    await tick();
    const back = before?.isConnected ? before : fields?.querySelector<HTMLElement>("input, textarea, select, [role=combobox]");
    back?.focus();
  }

  async function decide(keep: boolean) {
    dismissing = false;
    await (keep ? form.keepDraft() : form.discard());
    onclose();
  }

  /** Opens the full form with what was typed here. This draft must save first, and stays until the full form takes it; a full form with its own changes keeps them. */
  async function openFull(event: MouseEvent) {
    event.preventDefault();
    if (form.busy || moving) return;
    moving = true;
    const state = handoff();
    if (form.dirty) {
      // The draft as the form saves it, so the full form clears it only if nothing was typed into ⌘L since.
      const draft = JSON.stringify(form.values);
      const given: Handoff = { at: handoffOf(state)!, from: quickDraft(start), draft, values: fullValues(form.values, typeName, addDays(todayText(), 7)) };
      // The full form deletes this draft once it takes the hand-off, so the hand-off is written only after this draft is safe.
      const moved = await handOver(form.keepDraft, () => call("draft_save", { key: handoffDraft(linked), body: JSON.stringify(given) }).then(() => true, () => false));
      if (moved === "stay") {
        form.resume();
        moving = false;
        toast.error("Couldn't open the full form. Your text is still here.");
        return;
      }
      if (moved === "kept") toast.info("Nura couldn't move what you typed to the full form. It's saved for ⌘L.");
    }
    onclose();
    // A full form that is already open starts again and reads the hand-off.
    await goWith(fullForm(linked), state);
  }
</script>

<Dialog.Root open={true}>
  <Dialog.Content class="quick sm:max-w-xl" showCloseButton={false} interactOutsideBehavior="ignore"
    onEscapeKeydown={(e) => { e.preventDefault(); if (asking) stay(); else dismiss(); }}>
    <Dialog.Header>
      <Dialog.Title>Log activity</Dialog.Title>
      <Dialog.Description>Save it here and stay on this page.</Dialog.Description>
    </Dialog.Header>
    <form id="quick-log" class="grid gap-4" onsubmit={save} inert={asking || moving} bind:this={fields}>
      {#if form.restored}<p class="note" role="status">Your unsaved draft is back.</p>{/if}
      {#if form.problem}<p class="note bad" role="alert">{form.problem}</p>{/if}
      <Section from={kinds}>
        {#snippet children(all)}
          <fieldset role="radiogroup" tabindex="-1" aria-invalid={!!form.errors.type_id} aria-describedby={form.errors.type_id ? "quick-type-error" : undefined}>
            <legend class="mb-2 text-sm font-medium">Type <span class="text-muted-foreground font-normal">(required)</span></legend>
            <div class="flex flex-wrap gap-2">
              {#if coming}
                <label class="kind"><input type="radio" name="quick-type" value={coming.type_id} bind:group={form.values.type_id} /><TypeIcon icon="star" color="mauve" />{coming.type_name}</label>
              {/if}
              {#each all.filter((t) => t.active) as t (t.id)}
                <label class="kind"><input type="radio" name="quick-type" value={t.id} bind:group={form.values.type_id} /><TypeIcon icon={t.icon} color={t.color} />{t.name}</label>
              {:else}<p>Every type is inactive. <a class="underline" href="/settings/activity-types" onclick={() => !form.dirty && onclose()}>Turn one on</a> to log an activity.</p>{/each}
            </div>
            {#if form.errors.type_id}<p id="quick-type-error" class="text-destructive mt-1.5 text-sm">{form.errors.type_id}</p>{/if}
          </fieldset>
        {/snippet}
      </Section>
      <Section from={links}>
        {#snippet children(all)}
          <Picker label="Customer" items={all.customers.map((c) => ({ id: c.id, name: c.name, detail: c.phone ?? c.email ?? "", note: consent(c) }))}
            bind:value={form.values.customer_id as string} error={form.errors.customer_id} onchange={() => (form.values.policy_id = "")} />
          {#if form.values.policy_id}
            <Picker label="Policy" items={all.policies.filter((p) => p.id === form.values.policy_id).map((p) => ({ ...p, detail: p.carrier }))}
              bind:value={form.values.policy_id as string} error={form.errors.policy_id} />
          {/if}
          {#if form.values.event_id}
            <Picker label="Event" items={all.events.map((e) => ({ id: e.id, name: e.name, detail: day(e.date) }))}
              bind:value={form.values.event_id as string} error={form.errors.event_id} />
          {/if}
        {/snippet}
      </Section>
      <div class="two"><Field {form} name="date" label="Date" type="date" required /><Field {form} name="time" label="Time" type="time" /></div>
      <Field {form} name="notes" label="Notes" type="area" rows={3} />
      <Field {form} name="follow_date" label="Follow up" type="date" hint={form.values.follow_date ? `Adds the task "${followTitle(typeName)}" on that day.` : "Pick a day to add a follow-up task."} />
    </form>
    {#if asking}
      <div class="note grid gap-3" role="alertdialog" aria-labelledby="quick-ask">
        <p id="quick-ask"><b>Keep this activity for later?</b> It isn't saved yet.</p>
        <div class="flex flex-wrap justify-end gap-2">
          <Button variant="ghost" onclick={() => decide(false)}>Discard</Button>
          <Button variant="secondary" onclick={() => decide(true)}>Keep draft</Button>
          <Button onclick={stay} autofocus>Keep editing</Button>
        </div>
      </div>
    {:else}
      <Dialog.Footer class="items-center">
        <a class="full" href={fullForm(linked)} onclick={openFull}>Open full form<ExternalLink size={14} aria-hidden="true" /></a>
        <Button variant="secondary" onclick={dismiss}>Cancel</Button>
        <Button type="submit" form="quick-log" aria-keyshortcuts="Meta+S" disabled={form.busy || moving}>{form.busy ? "Saving" : form.values.follow_date ? "Save both" : "Save activity"}<kbd aria-hidden="true">⌘S</kbd></Button>
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  :global([data-slot="dialog-content"].quick) { max-height: calc(var(--vv-height, 100dvh) - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 2rem); overflow: auto; }
  .kind { display: flex; align-items: center; gap: 8px; padding: 5px 14px 5px 8px; border-radius: 99px; background: var(--secondary); font-weight: 600; transition: scale 0.5s var(--ease-blubber); }
  .kind:has(:checked) { background: var(--section-soft); outline: 2px solid var(--section); }
  .kind:has(:focus-visible) { outline: 3px solid var(--ring); outline-offset: 2px; }
  .kind:active { scale: 0.96; }
  .full { display: inline-flex; align-items: center; gap: 6px; margin-right: auto; color: var(--muted-foreground); font-weight: 600; text-decoration: underline; text-underline-offset: 3px; }
  @media (hover: hover) { .full:hover { color: var(--foreground); } }
  @media (pointer: coarse) { .kind, .full { min-height: 44px; } }
  kbd { margin-left: 6px; font: inherit; font-size: 12px; opacity: 0.7; }
  @media (prefers-reduced-motion: reduce) { .kind { transition: none; } .kind:active { scale: none; } }
</style>
