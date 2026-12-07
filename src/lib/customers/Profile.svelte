<script lang="ts">
  import { MediaQuery } from "svelte/reactivity";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Ask from "$lib/app/Ask.svelte";
  import { act } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { age, clock, day, instant, money, plural, todayText } from "$lib/app/format";
  import AskAbout from "$lib/ai/AskAbout.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import PinButton from "$lib/app/PinButton.svelte";
  import { memory } from "$lib/app/recents.svelte";
  import Review from "$lib/app/Review.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import * as Tabs from "$lib/components/ui/tabs";
  import { addHref, categoryName, size } from "$lib/documents/api";
  import History from "$lib/settings/History.svelte";
  import { consent, contact, counties, countyText, customers, fieldNames, list, matchText, statusName, statusTone, type Preview } from "./api";
  import Avatar from "./Avatar.svelte";
  import ContactButtons from "./ContactButtons.svelte";
  import Proofs from "./Proofs.svelte";
  import ProtectedFields from "./ProtectedFields.svelte";
  import Timeline from "./Timeline.svelte";

  let { id }: { id: string } = $props();
  // A phone has no room for the policy table, so policies show as a list there.
  const phone = new MediaQuery("max-width: 700px");
  const tabs = ["Overview", "Policies", "Tasks", "Documents", "Events", "Timeline"];
  const tab = $derived(tabs.find((t) => t === page.url.searchParams.get("tab")) ?? "Overview");
  const customer = new Loaded(() => customers.get(id));
  const related = new Loaded(() => customers.related(id));
  const timeline = new Loaded(() => customers.timeline(id));
  const twins = new Loaded(() => customers.duplicates(id, {}));
  const types = new Loaded(customers.planTypes);
  const places = new Loaded(counties);
  const answers = new Loaded(() => contact.history(id));
  let deleting = $state(false);
  let preview = $state<Preview>();
  $effect(() => { if (customer.code === "not_found") void memory.forget({ kind: "customer", id }); });

  const standings: Record<string, readonly [string, "good" | "warn" | "info" | "plain"]> = {
    in_force: ["In force", "good"], scheduled: ["Scheduled", "info"], pending: ["Pending", "warn"], undated: ["Needs a date", "warn"], cancelled: ["Cancelled", "plain"], ended: ["Ended", "plain"],
  };
  const answerNames: Record<string, string> = { unknown: "Unknown", granted: "Granted", denied: "Denied", unverified: "Unverified" };

  // The tab is part of the address, so going back returns to it.
  const choose = (next: string) => goto(`?tab=${next}`, { replaceState: true, keepFocus: true, noScroll: true });

  async function askDelete() {
    preview = await customers.preview(id).catch(() => undefined);
    deleting = true;
  }

  // Opens the quick log sheet over this page. Command-click opens the full form instead.
  function logActivity(event: MouseEvent) {
    event.preventDefault();
    if (event.metaKey) void goto(`/activities/new?customer=${encodeURIComponent(id)}`);
    else document.dispatchEvent(new CustomEvent("app-command", { detail: "log" }));
  }

  async function remove() {
    const receipt = await act(() => customers.remove(id), "Moved to Trash");
    if (receipt) {
      await goto("/customers");
      // After leaving, so the page can't record the visit again. Undo brings it back on the next visit.
      void memory.forget({ kind: "customer", id });
    }
    return receipt !== null;
  }
</script>

<Section from={customer}>
  {#snippet children(c)}
    {@const r = c.record}
    {@const may = consent(r as never)}
    <Hero title={r.name} trail={[{ label: "Customers", href: "/customers" }, { label: r.name }]}>
      {#snippet start()}<Avatar name={r.name} size={76} />{/snippet}
      {#snippet below()}<div class="mt-2 flex flex-wrap gap-1.5"><Chip tone={statusTone(r.status)}>{statusName(r.status)}{r.status_pinned ? ", pinned" : ""}</Chip><Chip tone={may.tone}>{may.text}</Chip>{#if c.proofs.length}<Chip tone={c.proofs.some((p) => p.date) ? "info" : "warn"}>SOA{c.proofs.some((p) => p.date) ? "" : ", needs review"}</Chip>{/if}</div>{/snippet}
      {#snippet actions()}
        <PinButton kind="customer" {id} name={r.name} />
        <ContactButtons customer={r} />
        <Button variant="secondary" href="/customers/{id}/edit">Edit</Button>
        <AskAbout kind="customer" {id} name={r.name} />
        <Button href="/activities/new?customer={id}" onclick={logActivity} aria-keyshortcuts="Meta+L" title="Log activity (⌘L). ⌘-click for the full form.">Log activity</Button>
        <Button variant="ghost" onclick={askDelete}>Delete</Button>
      {/snippet}
    </Hero>
    <Review table="customer" {id} marks={r.review} names={fieldNames} />
    {#if twins.data?.length}
      <div class="note flex flex-wrap items-center gap-2" role="status"><span class="flex-1"><b>Possible duplicate.</b> <a class="underline" href="/customers/{twins.data[0].id}">{twins.data[0].name}</a> has {matchText(twins.data[0])}{twins.data.length > 1 ? `, and ${plural(twins.data.length - 1, "more match", "more match")}` : ""}.</span><Button size="sm" variant="secondary" href="/customers/merge?keep={id}&other={twins.data[0].id}">Compare</Button></div>
    {/if}
    <Tabs.Root value={tab} onValueChange={choose}>
      <Tabs.List class="profile-tabs h-auto! flex-wrap rounded-full p-1">{#each tabs as t (t)}<Tabs.Trigger value={t} class="rounded-full px-4 py-1.5">{t}</Tabs.Trigger>{/each}</Tabs.List>
      <!-- Built only while it shows, so a revealed value goes away with the tab. -->
      <Tabs.Content value="Overview" class="mt-2">{#if tab === "Overview"}<div class="split">
        <div class="grid gap-3.5">
          <section class="card"><div class="flex items-center gap-2"><h2 class="flex-1">Policies</h2><Button size="sm" variant="secondary" href="/plans/compare?customer={id}">Compare plans</Button><Button size="sm" variant="secondary" href="/policies/new?customer={id}">New policy</Button></div>
            <Section from={related}>{#snippet children(x)}
              {#if x.policies.length === 0}<p class="text-muted-foreground mt-2">No policies yet.</p>{/if}
              <ul class="mt-2 grid gap-3">{#each x.policies.slice(0, 5) as p (p.id)}{@const s = standings[String(p.standing)]}<li class="flex items-center gap-3"><span class="min-w-0 flex-1"><a class="font-bold" href="/policies/{p.id}">{p.plan_name}</a><span class="text-muted-foreground block text-sm">{p.effective_date ? `Effective ${day(String(p.effective_date))}` : "Effective date not set"}{p.end_date ? `, last day ${day(String(p.end_date))}` : ""}</span></span><Chip tone={s[1]}>{s[0]}</Chip></li>{/each}</ul>
              {#if x.policies.length > 5}<button type="button" class="pill mt-3" onclick={() => choose("Policies")}>All {x.policies.length} policies</button>{/if}
            {/snippet}</Section></section>
          <Section from={timeline}>{#snippet children(entries)}<Timeline {entries} brief />{/snippet}</Section>
          {#if r.notes}<section class="card"><h2>Notes</h2><p class="mt-1 whitespace-pre-wrap">{r.notes}</p></section>{/if}
          <section class="card"><h2>Status history</h2><ol class="mt-2 grid gap-2">{#each c.history as h (h.id)}<li><b>{h.old_status ? `${statusName(String(h.old_status))} to ` : ""}{statusName(String(h.new_status))}</b> <span class="text-muted-foreground text-sm">{instant(h.entered_at as number | null)}{h.reason ? `, ${h.reason}` : h.automatic ? ", automatic" : ""}</span></li>{/each}</ol></section>
        </div>
        <div class="grid gap-3.5">
          <section class="card">
            <h2>About</h2>
            <dl class="facts">
              <dt>Age</dt><dd>{age(r.birth_date as string | null) ?? "Unknown"}</dd>
              <dt>Born</dt><dd>{day(r.birth_date as string | null)}</dd>
              <dt>Member ID</dt><dd>{r.member_id ?? "Not set"}</dd>
              <dt>Phone</dt><dd>{r.phone ?? "Not set"}</dd>
              <dt>Email</dt><dd>{r.email ?? "Not set"}</dd>
              <dt>Address</dt><dd>{[r.address, r.zip].filter(Boolean).join(" ") || "Not set"}</dd>
              <dt>County</dt><dd>{countyText(places.data, r.county_fips as string | null)}</dd>
              <dt>Coverage</dt><dd>{r.current_coverage ?? "Not set"}</dd>
              <dt>Interests</dt><dd>{c.interests.map((i) => types.data?.find((t) => t.id === i)?.name ?? "").filter(Boolean).join(", ") || "None"}</dd>
              <dt>Joined</dt><dd>{day(r.join_date as string | null)}</dd>
              <dt>Follow-up</dt><dd>{c.next_follow_up ? `${day(c.next_follow_up)}${c.next_follow_up < todayText() ? ", overdue" : ""}` : "None"}</dd>
            </dl>
            <Button class="mt-3" variant="secondary" onclick={() => act(() => customers.pin(id, !r.status_pinned), r.status_pinned ? "Status unpinned" : "Status pinned")}>{r.status_pinned ? "Unpin status" : "Pin status"}</Button>
          </section>
          <section class="card grid gap-3">
            <div class="flex items-center gap-2"><h2 class="flex-1">Permission to Contact (PTC)</h2><Button size="sm" variant="secondary" href="/customers/{id}/consent">Change</Button></div>
            <dl class="facts mt-0!"><dt>Now</dt><dd>{may.text}</dd>
              {#if r.do_not_contact && r.permission === "granted"}<dt>Rule</dt><dd>Do Not Contact overrides the granted permission</dd>{/if}
              {#if r.permission_date}<dt>Date</dt><dd>{day(String(r.permission_date))}</dd>{/if}{#if r.permission_source}<dt>Source</dt><dd>{r.permission_source}</dd>{/if}</dl>
            {#if answers.data && answers.data.length > 1}<details><summary>Earlier answers</summary><ol class="mt-2 grid gap-1 text-sm">{#each answers.data.slice(1) as a (a.id)}<li><b>{a.refused ? "Refused, not reviewed" : answerNames[String(a.permission)]}{list(a.channels).length ? ` for ${list(a.channels).join(", ")}` : ""}{a.do_not_contact ? ", Do Not Contact" : ""}</b> <span class="text-muted-foreground">{a.entered_at ? `Recorded ${instant(a.entered_at as number)}` : "From the import"}{a.source ? `, ${a.source}` : ""}</span></li>{/each}</ol></details>{/if}
          </section>
          <Proofs customer={id} proofs={c.proofs} planTypes={types.data ?? []} />
          <ProtectedFields customer={id} saved={c.protected} />
        </div>
      </div>{/if}</Tabs.Content>
      <Tabs.Content value="Policies" class="mt-2"><Section from={related}>{#snippet children(x)}
        <section class="card">
          {#if x.policies.length === 0}<Empty title="No policies yet" detail="Add the first policy for {r.name}."><Button href="/policies/new?customer={id}">New policy</Button><Button variant="secondary" href="/plans/compare?customer={id}">Compare plans</Button></Empty>
          {:else}
            <div class="mb-2 flex items-center gap-2"><h2 class="flex-1">Policies</h2><Button size="sm" variant="secondary" href="/plans/compare?customer={id}">Compare plans</Button><Button size="sm" href="/policies/new?customer={id}">New policy</Button></div>
            {#if phone.current}
              <ul class="grid gap-3">{#each x.policies as p (p.id)}{@const s = standings[String(p.standing)]}<li class="flex items-start gap-3"><span class="min-w-0 flex-1"><a class="font-bold" href="/policies/{p.id}">{p.plan_name}</a>
                <span class="text-muted-foreground block text-sm">{[p.carrier, p.effective_date ? `Effective ${day(String(p.effective_date))}` : "Effective date not set", p.end_date ? `last day ${day(String(p.end_date))}` : "", p.residual != null ? `${money(p.residual as number)} a month` : ""].filter(Boolean).join(", ")}</span></span><Chip tone={s[1]}>{s[0]}</Chip></li>{/each}</ul>
            {:else}
            <div class="overflow-x-auto"><table><thead><tr><th scope="col">Plan</th><th scope="col">Carrier</th><th scope="col">Status</th><th scope="col">Effective</th><th scope="col">Last day</th><th scope="col" class="num">Expected monthly</th></tr></thead>
              <tbody>{#each x.policies as p (p.id)}{@const s = standings[String(p.standing)]}<tr><td><a class="font-bold" href="/policies/{p.id}">{p.plan_name}</a></td><td>{p.carrier}</td><td><Chip tone={s[1]}>{s[0]}</Chip></td><td>{day(p.effective_date as string | null)}</td><td>{day(p.end_date as string | null)}</td><td class="num">{money(p.residual as number | null)}</td></tr>{/each}</tbody></table></div>
            {/if}
          {/if}
        </section>
      {/snippet}</Section></Tabs.Content>
      <Tabs.Content value="Tasks" class="mt-2"><Section from={related}>{#snippet children(x)}
        <section class="card">
          {#if x.tasks.length === 0}<Empty title="No tasks yet"><Button href="/tasks/new?customer={id}">New task</Button></Empty>
          {:else}
            <div class="mb-2 flex items-center gap-2"><h2 class="flex-1">Tasks</h2><Button size="sm" href="/tasks/new?customer={id}">New task</Button></div>
            <ul class="grid gap-3">{#each x.tasks as t (t.id)}<li class="flex flex-wrap items-center gap-2"><span class="min-w-40 flex-1"><a class="font-bold" href="/tasks/{t.id}">{t.title}</a><span class="text-muted-foreground block text-sm">{t.state === "completed" ? `Completed ${instant(t.completed_at as number | null)}` : `Due ${day(String(t.due_date))}${t.due_time ? `, ${clock(String(t.due_time))}` : ""}`}</span></span>{#if t.is_follow_up}<Chip tone="accent">Follow-up</Chip>{/if}<Chip tone={t.state === "completed" ? "good" : t.state === "open" && String(t.due_date) < todayText() ? "bad" : "plain"}>{t.state === "completed" ? "Completed" : t.state === "cancelled" ? "Cancelled" : String(t.due_date) < todayText() ? "Overdue" : "Open"}</Chip></li>{/each}</ul>
          {/if}
        </section>
      {/snippet}</Section></Tabs.Content>
      <Tabs.Content value="Documents" class="mt-2"><Section from={related}>{#snippet children(x)}
        <section class="card">
          {#if x.documents.length === 0}<Empty title="No documents yet" detail="Documents linked to {r.name} appear here."><Button href={addHref("customer", id, r.name)}>Add documents</Button></Empty>
          {:else}
            <div class="mb-2 flex items-center gap-2"><h2 class="flex-1">Documents</h2><Button size="sm" href={addHref("customer", id, r.name)}>Add documents</Button></div>
            <ul class="grid gap-3">{#each x.documents as d (d.id)}<li class="flex items-center gap-2"><span class="min-w-0 flex-1"><a class="font-bold" href="/documents/{d.id}">{d.name}</a><span class="text-muted-foreground block text-sm">{categoryName(String(d.category))}{typeof d.size === "number" ? `, ${size(d.size)}` : ""}</span></span>{#if d.is_proof}<Chip tone="info">SOA</Chip>{/if}</li>{/each}</ul>
          {/if}
        </section>
      {/snippet}</Section></Tabs.Content>
      <Tabs.Content value="Events" class="mt-2"><Section from={related}>{#snippet children(x)}
        <section class="card">
          {#if x.events.length === 0}<Empty title="No events yet" detail="Events that list {r.name} appear here." />
          {:else}<ul class="grid gap-3">{#each x.events as e (e.id)}<li class="flex items-center gap-2"><span class="min-w-0 flex-1"><a class="font-bold" href="/events/{e.id}">{e.name}</a><span class="text-muted-foreground block text-sm">{day(String(e.date))}{e.start_time ? `, ${clock(String(e.start_time))}` : ""}</span></span><Chip tone={e.attended ? "good" : "plain"}>{e.attended === 1 ? "Attended" : e.attended === 0 ? "Did not attend" : e.registered ? "Registered" : "Attendance unknown"}</Chip></li>{/each}</ul>{/if}
        </section>
      {/snippet}</Section></Tabs.Content>
      <Tabs.Content value="Timeline" class="mt-2 grid gap-3.5"><Section from={timeline}>{#snippet children(entries)}<Timeline {entries} />{/snippet}</Section></Tabs.Content>
    </Tabs.Root>
    <History table="customer" {id} />
    <Ask bind:open={deleting} title="Move {r.name} to Trash?" detail="You can restore this for 30 days." action="Move to Trash" danger disabled={!preview} onconfirm={remove}>
      {#if preview}
        <p>Also going to Trash: {plural(preview.policies, "policy", "policies")}, {plural(preview.tasks, "task")}, {plural(preview.activities, "activity", "activities")} and {plural(preview.documents_removed, "document")}.</p>
        <p>Staying: {plural(preview.attendance, "event entry", "event entries")} without the link, and {plural(preview.documents_kept, "shared document")}.</p>
      {:else}<p role="alert">The related records couldn't be counted, so nothing can be deleted.</p>{/if}
    </Ask>
  {/snippet}
</Section>

<style>
  table { width: 100%; border-collapse: collapse; }
  th { text-align: left; font-size: 13px; color: var(--muted-foreground); padding: 8px; }
  td { padding: 10px 8px; border-top: 1px solid var(--secondary); }
  .num { text-align: right; font-variant-numeric: tabular-nums; }
  /* Phones: the tabs stay on one line and scroll sideways, so none of them lands on top of another. */
  @media (max-width: 700px) {
    :global(.profile-tabs) { flex-wrap: nowrap; justify-content: flex-start; width: 100%; overflow-x: auto; scrollbar-width: none; overscroll-behavior-x: contain; }
    :global(.profile-tabs::-webkit-scrollbar) { display: none; }
    :global(.profile-tabs > *) { flex: none; padding-inline: 0.85rem !important; }
  }
</style>
