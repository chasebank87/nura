<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Field from "$lib/app/Field.svelte";
  import { Form } from "$lib/app/form.svelte";
  import FormStatus from "$lib/app/FormStatus.svelte";
  import { todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import { filled, priorities, purposes, tasks, type Task } from "./api";
  import LinkFields from "./LinkFields.svelte";

  let { task }: { task?: Task } = $props();

  // svelte-ignore state_referenced_locally
  const record = task;
  const from = (name: string) => (record ? null : page.url.searchParams.get(name)) ?? "";
  const valuesOf = (t?: Task) => ({
    title: t?.title ?? "", due_date: t?.due_date ?? todayText(), due_time: t?.due_time ?? "",
    priority: t?.priority ?? "medium", purpose: t?.purpose ?? "other", is_follow_up: !!t?.is_follow_up, notes: t?.notes ?? "",
    customer_id: t?.customer_id ?? from("customer"), policy_id: t?.policy_id ?? "", event_id: t?.event_id ?? from("event"),
  });
  const latest = async () => (record ? tasks.get(record.id).then((t) => ({ values: valuesOf(t), version: t.version })) : null);
  const form = new Form(record ? `task:${record.id}` : `task:new:${from("customer")}${from("event")}`, valuesOf(record), record ? { version: record.version, latest } : undefined);
  const links = new Loaded(tasks.links);
  const back = record ? `/tasks/${record.id}` : from("customer") ? `/customers/${from("customer")}` : "/tasks";

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const receipt = await form.submit(() => tasks.save(record?.id ?? null, record ? form.patch() : filled(form.values), form.version), "Task saved");
    if (!receipt) return;
    await goto(record || !from("customer") ? `/tasks/${receipt.id}` : back);
  }
</script>

<form class="contents" onsubmit={save}>
  <Hero title={record ? "Edit task" : "New task"} detail={record?.title ?? ""}
    trail={record ? [{ label: "Tasks", href: "/tasks" }, { label: record.title, href: `/tasks/${record.id}` }, { label: "Edit" }] : [{ label: "Tasks", href: "/tasks" }, { label: "New task" }]}>
    {#snippet actions()}
      <Button variant="secondary" href={back}>Cancel</Button>
      <Button type="submit" disabled={form.busy}>{form.busy ? "Saving" : "Save task"}</Button>
    {/snippet}
  </Hero>
  <FormStatus {form} />
  <section class="card grid gap-4">
    <Field {form} name="title" label="Task" required />
    <div class="two"><Field {form} name="due_date" label="Due" type="date" required /><Field {form} name="due_time" label="Time" type="time" hint="Leave empty if any time that day works." /></div>
    <div class="two"><Field {form} name="priority" label="Priority" type="select" options={priorities} /><Field {form} name="purpose" label="Purpose" type="select" options={purposes} /></div>
    <label class="flex items-center gap-2"><input type="checkbox" bind:checked={form.values.is_follow_up as boolean} />Show this as the customer's next follow-up</label>
    <Field {form} name="notes" label="Notes" type="area" />
  </section>
  <section class="card grid gap-4" aria-label="Links"><LinkFields {form} from={links} /></section>
</form>
