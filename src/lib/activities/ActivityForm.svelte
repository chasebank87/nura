<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onMount } from "svelte";
  import { toast } from "svelte-sonner";
  import { call } from "$lib/app/call";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { addDays, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { fullDraft, handoffDraft, handoffOf, readHandoff } from "$lib/app/shortcuts";
  import { Button } from "$lib/components/ui/button";
  import { filled, tasks } from "$lib/tasks/api";
  import LinkFields from "$lib/tasks/LinkFields.svelte";
  import { activities, types, type Activity } from "./api";
  import TypeIcon from "./TypeIcon.svelte";

  let { activity }: { activity?: Activity } = $props();

  // svelte-ignore state_referenced_locally
  const record = activity;
  const from = (name: string) => (record ? null : page.url.searchParams.get(name)) ?? "";
  const to = { customer: from("customer"), event: from("event") };
  const form = new Form(record ? `activity:${record.id}` : fullDraft(to), {
    type_id: record?.type_id ?? "", date: record?.date ?? todayText(), time: record?.time ?? "", notes: record?.notes ?? "",
    customer_id: record?.customer_id ?? from("customer"), policy_id: record?.policy_id ?? "", event_id: record?.event_id ?? from("event"),
    follow: false, follow_title: "", follow_date: addDays(todayText(), 7), follow_time: "",
  });
  const links = new Loaded(tasks.links);
  const kinds = new Loaded(types.list);
  const back = record ? `/activities/${record.id}` : from("customer") ? `/customers/${from("customer")}` : "/activities";
  const at = handoffOf(page.state);

  // What the quick log handed over. It fills a form without changes of its own, and the quick log's draft goes only once it is taken.
  async function receive() {
    const key = handoffDraft(to);
    const body = await call<string | null>("draft_load", { key }).catch(() => null);
    if (!body) return;
    const given = readHandoff(body, at);
    let taken = false;
    if (given) {
      await form.loaded;
      if (form.dirty) toast.info("This form already had changes, so it kept them. What you typed in the quick log is saved for ⌘L.");
      else taken = await form.adopt(given.values);
    }
    // An older hand-off goes too. The quick log kept its own draft of it.
    const cleared = await call("draft_save", { key, body: null }).then(() => true, () => false);
    if (!given || !taken || !cleared) return;
    // In one step, and only if it is still the draft that was handed over, so text typed into ⌘L since stays.
    await call<boolean>("draft_delete_if", { key: given.from, expected: given.draft }).catch(() => false);
  }
  onMount(() => {
    if (!record) void receive();
  });

  function only(row: ReturnType<typeof filled>) {
    return Object.fromEntries(Object.entries(row).filter(([k]) => !k.startsWith("follow")));
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const v = form.values;
    const follow = !record && v.follow ? { title: v.follow_title as string, due_date: v.follow_date as string, due_time: (v.follow_time as string) || null } : null;
    const patch = only(record ? form.patch() : filled(v));
    const receipt = await form.submit(() => activities.save(record?.id ?? null, patch, record?.version ?? null, follow), follow ? "Activity and follow-up saved" : "Activity saved");
    if (!receipt) return;
    await goto(record || !from("customer") ? `/activities/${receipt.id}` : back);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title={record ? "Edit activity" : "Log activity"}
    trail={record ? [{ label: "Activities", href: "/activities" }, { label: record.customer ? `${record.type_name}, ${record.customer}` : record.type_name, href: `/activities/${record.id}` }, { label: "Edit" }] : [{ label: "Activities", href: "/activities" }, { label: "Log activity" }]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : form.values.follow && !record ? "Save both" : "Save activity"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <section class="card grid gap-4">
    <Section from={kinds}>
      {#snippet children(all)}
        <fieldset role="radiogroup" tabindex="-1" aria-invalid={!!form.errors.type_id} aria-describedby={form.errors.type_id ? "type-error" : undefined}>
          <legend class="mb-2 text-sm font-medium">Type <span class="text-muted-foreground font-normal">(required)</span></legend>
          <div class="flex flex-wrap gap-2">
            {#each all.filter((t) => t.active || t.id === record?.type_id) as t (t.id)}
              <label class="kind"><input type="radio" name="type" value={t.id} bind:group={form.values.type_id} /><TypeIcon icon={t.icon} color={t.color} />{t.name}{t.active ? "" : ", inactive"}</label>
            {:else}<p>Every type is inactive. <a class="underline" href="/settings/activity-types">Turn one on</a> to log an activity.</p>{/each}
          </div>
          {#if form.errors.type_id}<p id="type-error" class="text-destructive mt-1.5 text-sm">{form.errors.type_id}</p>{/if}
        </fieldset>
      {/snippet}
    </Section>
    <div class="two"><Field {form} name="date" label="Date" type="date" required /><Field {form} name="time" label="Time" type="time" /></div>
    <LinkFields {form} from={links} />
    <Field {form} name="notes" label="Notes" type="area" />
  </section>
  {#if !record}
    <section class="card grid gap-4">
      <label class="flex items-center gap-2 font-semibold"><input type="checkbox" bind:checked={form.values.follow as boolean} />Remind me to follow up</label>
      {#if form.values.follow}
        <Field {form} name="follow_title" label="Task" required hint="This adds one task with the same customer, policy and event." />
        <div class="two"><Field {form} name="follow_date" label="When" type="date" required /><Field {form} name="follow_time" label="Time" type="time" /></div>
      {/if}
    </section>
  {/if}
</form>

<style>
  .kind { display: flex; align-items: center; gap: 8px; padding: 5px 14px 5px 8px; border-radius: 99px; background: var(--secondary); font-weight: 600; }
  .kind:has(:checked) { background: var(--section-soft); outline: 2px solid var(--section); }
  .kind:has(:focus-visible) { outline: 3px solid var(--ring); outline-offset: 2px; }
</style>
