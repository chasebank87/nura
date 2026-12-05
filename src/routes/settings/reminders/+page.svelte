<script lang="ts">
  import { toast } from "svelte-sonner";
  import { asError, call, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import Hero from "$lib/app/Hero.svelte";
  import { device, here, ios } from "$lib/app/device";
  import Pick from "$lib/app/Pick.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { Switch } from "$lib/components/ui/switch";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  import { sync } from "$lib/settings/api";

  type Prefs = { tasks: boolean; task_lead: number; events: boolean; event_lead: number; daily: boolean; daily_time: string };
  type State = "unavailable" | "ask" | "denied" | "allowed";

  const status = new Loaded(() => call<{ state: State; prefs: Prefs }>("reminder_status"));
  const leads = [[0, "At the time"], [5, "5 minutes before"], [10, "10 minutes before"], [15, "15 minutes before"], [30, "30 minutes before"], [60, "1 hour before"], [120, "2 hours before"]] as const;
  let busy = $state(false);
  // With sync on, these choices and the tasks behind them reach every device (owner decision 7).
  let syncing = $state(false);
  void sync.status().then((s) => (syncing = s.enabled)).catch(() => {});
  // A lead the user just picked, shown until the saved prefs come back.
  let picked = $state<Partial<Record<"task_lead" | "event_lead", string>>>({});

  async function save(prefs: Prefs) {
    busy = true;
    try {
      await call("reminder_save", { prefs });
      toast.success("Reminders saved");
    } catch (raw) {
      toast.error(explain(asError(raw)));
    } finally {
      await status.reload();
      busy = false;
      picked = {};
    }
  }

  async function allow() {
    busy = true;
    try {
      await call<State>("reminder_allow");
    } catch (raw) {
      toast.error(explain(asError(raw)));
    } finally {
      await status.reload();
      busy = false;
    }
  }

  const states: Record<State, { chip: string; tone: "good" | "warn" | "bad" | "plain"; text: string }> = {
    allowed: { chip: "Allowed", tone: "good", text: `Your ${device} can show Nura reminders.` },
    ask: { chip: "Not asked yet", tone: "warn", text: `Your ${device} will ask for permission once.` },
    denied: { chip: "Not allowed", tone: "bad", text: `Your ${device} isn't letting Nura show reminders. You can allow it in ${ios ? "Settings" : "System Settings"}, under Notifications. Your tasks still work.` },
    unavailable: { chip: "Not available", tone: "plain", text: "Reminders need the installed Nura app, so they can't appear from this copy. Your tasks still work." },
  };
</script>

<Hero title="Reminders" detail="Reminders never show customer names, task or event titles, or counts." />
<SettingsNav />
<Section from={status}>
  {#snippet children({ state: current, prefs })}
    {@const s = states[current]}
    <section class="card flex flex-wrap items-center gap-3">
      <div class="min-w-52 flex-1"><h2>On {here}</h2><p role="status">{s.text}</p></div>
      <Chip tone={s.tone}>{s.chip}</Chip>
      {#if current === "ask"}<Button disabled={busy} onclick={allow}>Allow reminders</Button>{/if}
      {#if current === "denied"}<Button variant="secondary" disabled={busy} onclick={status.reload}>Check again</Button>{/if}
    </section>
    <section class="card grid gap-5">
      {@render choice("tasks", "Timed tasks", "Tasks with no time are in the daily reminder.", prefs, "task_lead")}
      {@render choice("events", "Planned events", "Events with a start time.", prefs, "event_lead")}
      <div class="line">
        <div class="min-w-52 flex-1"><Label for="daily">Daily reminder</Label><p class="text-muted-foreground text-sm">Only on days with something due. It covers the next 14 days, so open Nura now and then.</p></div>
        <div class="grid gap-1"><Label for="daily_time" class="sr-only">Time of the daily reminder</Label><Input id="daily_time" type="time" value={prefs.daily_time} disabled={busy} onchange={(e) => save({ ...prefs, daily_time: e.currentTarget.value })} /></div>
        <Switch id="daily" checked={prefs.daily} disabled={busy} onCheckedChange={(on) => save({ ...prefs, daily: on })} />
      </div>
    </section>
    {#if syncing}<p class="note">Every device that holds this vault shows these reminders, with the same choices. An iPhone or iPad updates its reminders the next time you unlock Nura on it.</p>{/if}
    <p class="note">You can snooze a reminder for 10 minutes or 1 hour without opening your vault. Your {device} keeps the times of upcoming reminders outside the vault so it can show them while Nura is closed.</p>
  {/snippet}
</Section>

{#snippet choice(key: "tasks" | "events", label: string, hint: string, prefs: Prefs, lead: "task_lead" | "event_lead")}
  <div class="line">
    <div class="min-w-52 flex-1"><Label for={key}>{label}</Label><p class="text-muted-foreground text-sm">{hint}</p></div>
    <div class="grid w-44 gap-1">
      <Label for={lead} class="sr-only">When to remind about {label.toLowerCase()}</Label>
      <Pick id={lead} controlled value={picked[lead] ?? String(prefs[lead])} disabled={busy} options={leads.map(([value, text]) => [String(value), text] as const)}
        onchange={(v) => { picked[lead] = v; void save({ ...prefs, [lead]: Number(v) }); }} />
    </div>
    <Switch id={key} checked={prefs[key]} disabled={busy} onCheckedChange={(on) => save({ ...prefs, [key]: on })} />
  </div>
{/snippet}

<style>
  .line { display: flex; flex-wrap: wrap; align-items: center; gap: 14px; }
</style>
