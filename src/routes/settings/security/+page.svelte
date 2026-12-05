<script lang="ts">
  import { toast } from "svelte-sonner";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { instant } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Label } from "$lib/components/ui/label";
  import { say } from "$lib/settings/api";
  import Notices from "$lib/settings/Notices.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  import { vault } from "$lib/vault/api";
  import Security from "$lib/vault/Security.svelte";

  const status = new Loaded(vault.status);
  const loaded = new Loaded(prefs.load);

  // The minutes just picked, shown while they save. A failed save shows the saved minutes again.
  let picked = $state<string>();
  async function idle(minutes: string) {
    picked = minutes;
    try {
      await prefs.save({ idle_minutes: Number(minutes) });
      toast.success("Idle lock changed");
    } catch (error) {
      toast.error(say(error));
    } finally {
      picked = undefined;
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
        <Pick id="idle" controlled value={picked ?? String(prefs.idle_minutes)} onchange={idle} aria-describedby="idle-note"
          options={Array.from({ length: 30 }, (_, i) => i + 1).map((n) => [String(n), `${n} ${n === 1 ? "minute" : "minutes"}`] as const)} />
        <p id="idle-note" class="text-muted-foreground text-sm">Sleep, screen lock, quitting and the Lock command always lock at once.</p>
      </div>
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
