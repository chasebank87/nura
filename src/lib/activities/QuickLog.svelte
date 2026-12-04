<script lang="ts">
  import { goto } from "$app/navigation";
  import { tick } from "svelte";
  import { ExternalLink } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import { call } from "$lib/app/call";
  import { addDays, day, todayText } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { followTitle, fullDraft, fullForm, handoff, nowTime, quickDraft, type LogFor } from "$lib/app/shortcuts";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import { consent } from "$lib/customers/api";
  import { filled, tasks } from "$lib/tasks/api";
  import Picker from "$lib/tasks/Picker.svelte";
  import { activities, types } from "./api";
  import TypeIcon from "./TypeIcon.svelte";

  // Logs an activity over the page that is open. Shell mounts it while it shows, so each opening starts a new form.
  let { to, onclose }: { to: LogFor; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  const start = to;
  const form = new Form(quickDraft(start), {
    type_id: "", date: todayText(), time: nowTime(), notes: "",
    customer_id: start.customer, policy_id: start.policy, event_id: start.event, follow_date: "",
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
  const typeName = $derived(kinds.data?.find((t) => t.id === form.values.type_id)?.name);
  const linked = $derived({ customer: form.values.customer_id as string, policy: form.values.policy_id as string, event: form.values.event_id as string });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (asking || moving) return;
    const { follow_date, ...v } = form.values;
    const follow = follow_date ? { title: followTitle(typeName), due_date: follow_date as string, due_time: null } : null;
    const receipt = await form.submit(() => activities.save(null, filled(v), null, follow), follow ? "Activity and follow-up saved" : "Activity saved");
    if (receipt) onclose();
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
    const back = before?.isConnected ? before : fields?.querySelector<HTMLElement>("input, textarea, select");
    back?.focus();
  }

  async function decide(keep: boolean) {
    dismissing = false;
    await (keep ? form.keepDraft() : form.discard());
    onclose();
  }

  /** Opens the full form with what was typed here. An older draft of the full form is never replaced. */
  async function openFull(event: MouseEvent) {
    event.preventDefault();
    if (form.busy || moving) return;
    moving = true;
    const href = fullForm(linked);
    if (form.dirty) {
      const key = fullDraft(linked);
      const older = await call<string | null>("draft_load", { key }).then((body) => (body ? "draft" : null), () => "unknown");
      if (older) {
        await form.keepDraft();
        toast.info(older === "draft"
          ? "The full form already had a draft, so it opened that one. What you typed here is saved for ⌘L."
          : "Nura couldn't move what you typed to the full form. It's saved for ⌘L.");
      } else {
        const { follow_date, ...v } = form.values;
        const body = { ...v, follow: !!follow_date, follow_title: followTitle(typeName), follow_date: follow_date || addDays(todayText(), 7), follow_time: "" };
        // The sheet's draft goes only once the full form's draft is written.
        const moved = await call("draft_save", { key, body: JSON.stringify(body) }).then(() => true, () => false);
        await (moved ? form.discard() : form.keepDraft());
        if (!moved) toast.info("Nura couldn't move what you typed to the full form. It's saved for ⌘L.");
      }
    }
    onclose();
    // A full form that is already open starts again and reads the new draft.
    await goto(href, { state: handoff() });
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
  :global([data-slot="dialog-content"].quick) { max-height: calc(100vh - 2rem); overflow: auto; }
  .kind { display: flex; align-items: center; gap: 8px; padding: 5px 14px 5px 8px; border-radius: 99px; background: var(--secondary); font-weight: 600; transition: scale 0.5s var(--ease-blubber); }
  .kind:has(:checked) { background: var(--section-soft); outline: 2px solid var(--section); }
  .kind:has(:focus-visible) { outline: 3px solid var(--ring); outline-offset: 2px; }
  .kind:active { scale: 0.96; }
  .full { display: inline-flex; align-items: center; gap: 6px; margin-right: auto; color: var(--muted-foreground); font-weight: 600; text-decoration: underline; text-underline-offset: 3px; }
  .full:hover { color: var(--foreground); }
  kbd { margin-left: 6px; font: inherit; font-size: 12px; opacity: 0.7; }
  @media (prefers-reduced-motion: reduce) { .kind { transition: none; } .kind:active { scale: none; } }
</style>
