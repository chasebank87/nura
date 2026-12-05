<script lang="ts">
  import { toast } from "svelte-sonner";
  import { X } from "@lucide/svelte";
  import Ask from "$lib/app/Ask.svelte";
  import { call } from "$lib/app/call";
  import { todayText } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import { customers } from "$lib/customers/api";
  import Nura from "$lib/nura/Nura.svelte";
  import { cms, salesYear } from "$lib/plans/api";
  import { backups } from "$lib/settings/api";
  import { DISMISSED, progress, settled, showSetup, steps, type Facts, type Reminders } from "./setup";

  // A status that can't be read leaves its step out rather than showing it as not done.
  const quiet = <T,>(work: Promise<T>) => work.catch(() => undefined);

  const setup = new Loaded(async () => {
    const [dismissed, backup, people, reminders, sets] = await Promise.all([
      call<string | null>("draft_load", { key: DISMISSED }).catch(() => null),
      quiet(backups.status()),
      quiet(customers.list()),
      quiet(call<Reminders>("reminder_status")),
      quiet(cms.datasets()),
    ]);
    const facts: Facts = { backup, customers: people?.length, reminders, planYears: sets?.map((s) => s.plan_year), year: salesYear(todayText()) };
    return { dismissed: dismissed !== null, list: steps(facts), settled: settled(facts) };
  });

  let hidden = $state(false);
  let asking = $state(false);
  const list = $derived(setup.data?.list ?? []);
  const count = $derived(progress(list));
  const shown = $derived(!hidden && showSetup(setup.data !== undefined, setup.data?.dismissed ?? false, list));

  // Once everything is read and done, the list stays away even if a step slips later.
  $effect(() => {
    if (setup.data && !setup.data.dismissed && setup.data.settled) void call("draft_save", { key: DISMISSED, body: "done" }).catch(() => {});
  });

  async function hide() {
    try {
      await call("draft_save", { key: DISMISSED, body: "hidden" });
      hidden = true;
    } catch {
      toast.error("The setup list couldn't be hidden. Try again.");
      return false;
    }
  }
</script>

{#if shown}
  <section class="card setup" aria-labelledby="setup">
    <div class="mb-3 flex items-center gap-3">
      <Nura mood="happy" size={44} />
      <div class="flex-1">
        <h2 id="setup">Finish setting up Nura</h2>
        <p class="text-muted-foreground text-sm">{count.done} of {count.n} done</p>
      </div>
      <Button size="sm" variant="ghost" onclick={() => (asking = true)}><X aria-hidden="true" />Hide</Button>
    </div>
    <ol class="grid gap-2">
      {#each list as step, i (step.key)}
        <li class="step" class:done={step.done}>
          <span class="mark" style:border-radius="var(--pebble-{(i % 4) + 1})" aria-hidden="true">{#if step.done}✓{/if}</span>
          <div class="text">
            <p class="font-semibold">{step.title}<span class="sr-only">{step.done ? ", done" : ", not done yet"}</span></p>
            <p class="text-muted-foreground text-sm">{step.detail}</p>
          </div>
          {#if !step.done}
            <div class="flex flex-wrap gap-2">
              {#each step.actions as action, a (action.href)}<Button size="sm" variant={a === 0 ? "default" : "secondary"} href={action.href}>{action.label}</Button>{/each}
            </div>
          {/if}
        </li>
      {/each}
    </ol>
  </section>
{/if}

<Ask bind:open={asking} title="Hide the setup list?" detail="It won't come back. You can still do each step from Settings and Customers." action="Hide" onconfirm={hide} />

<style>
  .step { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; padding: 10px 12px; border-radius: 22px; background: var(--background); }
  /* The words keep a readable width. The buttons wrap underneath them on a narrow screen. */
  .step .text { flex: 1 1 14rem; min-width: 0; }
  .step.done .font-semibold { color: var(--muted-foreground); }
  .mark {
    display: grid; flex: none; place-items: center; width: 1.5rem; height: 1.5rem;
    border: 2px solid var(--muted-foreground); background: var(--card);
    font-size: 0.875rem; font-weight: 800; color: var(--primary-foreground);
    transition: background-color 0.3s var(--ease-blubber), border-color 0.3s;
  }
  .done .mark { border-color: var(--section); background: var(--section); }
  @media (prefers-reduced-motion: reduce) { .mark { transition: none; } }
</style>
