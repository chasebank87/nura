<script lang="ts">
  import { toast } from "svelte-sonner";
  import Hero from "$lib/app/Hero.svelte";
  import { instant } from "$lib/app/format";
  import { device, ios } from "$lib/app/device";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Label } from "$lib/components/ui/label";
  import { say, sync } from "$lib/settings/api";
  import Keys from "$lib/settings/Keys.svelte";
  import Notices from "$lib/settings/Notices.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  import { vault } from "$lib/vault/api";
  import Security from "$lib/vault/Security.svelte";

  const status = new Loaded(vault.status);
  const loaded = new Loaded(prefs.load);
  // Key reset and recovery only mean something once sync is on, so nothing changes here before that.
  const syncing = new Loaded(sync.status);

  // Owner decision 6: one minute by default. iOS pauses Nura about 30 seconds after it leaves the screen,
  // and the vault locks then whatever this says.
  const graces = [[0, "Right away"], [30, "After 30 seconds"], [60, "After 1 minute"]] as const;

  async function grace(event: Event & { currentTarget: HTMLSelectElement }) {
    const select = event.currentTarget;
    try {
      await prefs.save({ lock_grace: Number(select.value) });
      toast.success("Lock changed");
    } catch (error) {
      select.value = String(prefs.lock_grace);
      toast.error(say(error));
    }
  }

  async function idle(event: Event & { currentTarget: HTMLSelectElement }) {
    const select = event.currentTarget;
    try {
      await prefs.save({ idle_minutes: Number(select.value) });
      toast.success("Idle lock changed");
    } catch (error) {
      select.value = String(prefs.idle_minutes);
      toast.error(say(error));
    }
  }
</script>

<Hero title="Security" />
<SettingsNav />
<Notices />
<div class="split">
  <Section from={status}>
    {#snippet children(s)}<Security status={s} refresh={async () => { await status.reload(); await prefs.load(); }} />{/snippet}
  </Section>
  {#if prefs.loaded}
    <section class="card grid gap-4">
      <div class="grid gap-1.5">
        <Label for="idle">Lock when idle for</Label>
        <select id="idle" class="select" value={String(prefs.idle_minutes)} onchange={idle} aria-describedby="idle-note">
          {#each Array.from({ length: 30 }, (_, i) => i + 1) as n (n)}<option value={String(n)}>{n} {n === 1 ? "minute" : "minutes"}</option>{/each}
        </select>
        <p id="idle-note" class="text-muted-foreground text-sm">{ios ? `Locking your ${device} and the Lock command always lock at once.` : "Sleep, screen lock, quitting and the Lock command always lock at once."}</p>
      </div>
      {#if ios}
        <div class="grid gap-1.5">
          <Label for="grace">Lock after you leave Nura</Label>
          <select id="grace" class="select" value={String(prefs.lock_grace)} onchange={grace} aria-describedby="grace-note">
            {#each graces as [seconds, label] (seconds)}<option value={String(seconds)}>{label}</option>{/each}
          </select>
          <p id="grace-note" class="text-muted-foreground text-sm">A short trip to another app keeps Nura open. Nura still locks when iOS pauses it, usually about 30 seconds after you leave.</p>
        </div>
      {/if}
      <div>
        <h2>Passphrase last confirmed</h2>
        <p>{prefs.passphrase_confirmed ? instant(prefs.passphrase_confirmed) : "Not yet"}</p>
        <p class="text-muted-foreground text-sm">Nura asks for it every 30 days so you don't forget it.</p>
      </div>
    </section>
  {:else if loaded.problem}
    <p class="note bad" role="alert">These settings didn't load. <button type="button" class="underline" onclick={loaded.reload}>Try again</button></p>
  {/if}
</div>
{#if syncing.data?.enabled && syncing.data.transport.on && status.data}
  <div class="split">
    <Keys status={syncing.data} biometry={status.data.biometry} refresh={syncing.reload} />
  </div>
{/if}
