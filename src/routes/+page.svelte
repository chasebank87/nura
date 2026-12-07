<script lang="ts">
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { clock, day, plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import Book from "$lib/reports/Book.svelte";
  import Birthdays from "$lib/today/Birthdays.svelte";
  import WeekCard from "$lib/insights/WeekCard.svelte";
  import PlanCard from "$lib/plan/PlanCard.svelte";
  import { Button } from "$lib/components/ui/button";
  import type { Mood } from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { keepFresh } from "$lib/tasks/api";
  import TaskRow from "$lib/tasks/TaskRow.svelte";
  import { today, type Review, type Today, type Upcoming } from "$lib/today/api";
  import { burst } from "$lib/today/burst";
  import Ring from "$lib/today/Ring.svelte";
  import Scene from "$lib/today/Scene.svelte";
  import Setup from "$lib/today/Setup.svelte";

  const now = new Loaded(today);
  $effect(() => keepFresh(now.reload));

  let reacting = $state(false);
  let left = -1;
  let card = $state<HTMLElement>();

  const quiet = (t: Today) => t.needs_you.length === 0 && t.follow_ups.length === 0 && t.review.length === 0;

  // Celebrate only when the last task due today was just finished.
  $effect(() => {
    const data = now.data;
    if (!data) return;
    if (left > 0 && data.needs_you.length === 0 && reacting) requestAnimationFrame(() => burst(card, 50));
    left = data.needs_you.length;
  });

  function react() {
    if (!prefs.celebrations) return;
    reacting = true;
    setTimeout(() => (reacting = false), 1400);
  }

  function greeting(): string {
    const hour = new Date().getHours();
    return hour < 12 ? "Good morning!" : hour < 18 ? "Good afternoon!" : "Good evening!";
  }

  function summary(t: Today): string {
    const due = t.needs_you.length - t.overdue;
    const parts = [t.overdue ? `${plural(t.overdue, "task")} ${t.overdue === 1 ? "is" : "are"} overdue` : "", due ? `${plural(due, "task")} ${due === 1 ? "is" : "are"} due today` : ""].filter(Boolean);
    return parts.length ? `${parts.join(" and ")}.` : "Nothing is due today.";
  }

  const mood = (t?: Today): Mood => (reacting || (t && quiet(t)) ? "joy" : "wave");
  const kinds = { customer: ["customer", "customers", "/customers/"], policy: ["policy", "policies", "/policies/"], plan: ["plan", "plans", "/plans/"], event: ["event", "events", "/events/"] } as const;
  const why = (r: Review) =>
    `${plural(r.count, kinds[r.kind][0], kinds[r.kind][1])} ${r.count === 1 ? "needs" : "need"} ${r.reason === "no_effective_date" ? "an effective date" : "a second look"}`;
  const eventTime = (e: Upcoming) =>
    `${day(e.date)}${e.start_time ? ` at ${clock(e.start_time)}` : ""}, ${e.capacity === null ? `${e.registered} registered` : `${e.registered} of ${e.capacity} registered`}`;
</script>

<Scene mood={mood(now.data)}>
  <h1>{greeting()}</h1>
  <p>{new Date().toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" })}. {now.data ? summary(now.data) : ""}</p>
  <div class="mt-2 flex flex-wrap gap-2"><Button href="/activities/new">Log activity</Button><Button variant="secondary" href="/customers/new">New customer</Button></div>
</Scene>

<Setup />

<Section from={now}>
  {#snippet children(t)}
    <div bind:this={card}>
      {#if quiet(t)}
        <section class="card">
          <Empty mood="joy" title="All caught up" detail={t.done ? `Nothing else is due. You finished ${plural(t.done, "task")} today.` : "Nothing needs you right now."}>
            <Button href="/tasks/new">New task</Button><Button variant="secondary" href="/events/new">Plan an event</Button>
          </Empty>
        </section>
      {/if}
    </div>
    <div class="split">
      <div class="grid gap-3.5">
        {#if !quiet(t)}
          <section class="card" aria-labelledby="needs">
            <div class="mb-3 flex items-center gap-3">
              {#if t.done + t.needs_you.length > 0}<Ring done={t.done} total={t.done + t.needs_you.length} />{/if}
              <h2 id="needs" class="flex-1">Due today and overdue</h2>
              <Button size="sm" variant="secondary" href="/tasks">All tasks</Button>
            </div>
            {#each t.needs_you as task (task.id)}<TaskRow {task} oncomplete={react} />{:else}<p class="text-muted-foreground">Nothing is due today.</p>{/each}
          </section>
        {/if}
        {#if t.follow_ups.length}
          <section class="card" aria-labelledby="follow">
            <h2 id="follow" class="mb-3">Follow-ups in the next 7 days</h2>
            {#each t.follow_ups as task (task.id)}<TaskRow {task} oncomplete={react} />{/each}
          </section>
        {/if}
        <Birthdays />
      </div>
      <div class="grid gap-3.5">
        <WeekCard />
        <PlanCard />
        {#if t.events.length}
          <section class="card" aria-labelledby="coming">
            <h2 id="coming">Coming up</h2>
            <ul class="mt-2 grid gap-2">
              {#each t.events as e (e.id)}
                <li><a class="item" href="/events/{e.id}"><b>{e.name}</b><span class="text-muted-foreground text-sm">{eventTime(e)}</span>{#if e.status === "in_progress"}<Chip tone="info">In progress</Chip>{/if}</a></li>
              {/each}
            </ul>
          </section>
        {/if}

        <Book />

        {#if t.review.length}
          <section class="card" aria-labelledby="tidy">
            <h2 id="tidy">Needs review</h2>
            {#each t.review as r (r.kind + r.reason)}
              <p class="mt-3 font-semibold">{why(r)}.</p>
              <ul class="mt-1 grid gap-1">{#each r.first as item (item.id)}<li><a class="underline" href="{kinds[r.kind][2]}{item.id}">{item.name}</a></li>{/each}</ul>
              {#if r.count > r.first.length}<p class="text-muted-foreground text-sm">And {(r.count - r.first.length).toLocaleString()} more.</p>{/if}
            {/each}
          </section>
        {/if}
      </div>
    </div>
  {/snippet}
</Section>

<style>
  .item { display: grid; justify-items: start; gap: 2px; padding: 10px 12px; border-radius: 22px; background: var(--background); transition: background-color 0.15s; }
  @media (hover: hover) { .item:hover { background: color-mix(in srgb, var(--section) 7%, var(--background)); } }
</style>
