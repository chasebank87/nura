<script lang="ts">
  import { toast } from "svelte-sonner";
  import Hero from "$lib/app/Hero.svelte";
  import { device, ios } from "$lib/app/device";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Label } from "$lib/components/ui/label";
  import { Switch } from "$lib/components/ui/switch";
  import Nura from "$lib/nura/Nura.svelte";
  import { say, type Prefs } from "$lib/settings/api";
  import { prefs } from "$lib/settings/prefs.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

  const loaded = new Loaded(prefs.load);
  const looks = [["system", `Match ${device}`], ["dusk", "Dusk"], ["daylight", "Daylight"]] as const;
  const view = [["cards", "Cards by default", "Lists you haven't set yet open as cards. Turn off for tables."]] as const;
  const nura = [
    ["show_nura", "Show Nura", "Every status still appears as text. She stays on the lock page."],
    ["motion", "Little animations", `Reduce Motion in ${ios ? "Settings, Accessibility" : "System Settings"} also turns these off.`],
    ["celebrations", "Celebrations", "When you finish something."],
  ] as const;

  async function save(patch: Partial<Prefs>) {
    try {
      await prefs.save(patch);
    } catch (error) {
      toast.error(say(error));
    }
  }
</script>

{#snippet toggle([key, name, detail]: readonly ["cards" | "show_nura" | "motion" | "celebrations", string, string])}
  <div class="flex items-center gap-4 py-2">
    <div class="flex-1"><Label for="pref-{key}">{name}</Label><p id="pref-{key}-note" class="text-muted-foreground text-sm">{detail}</p></div>
    <span class="text-muted-foreground text-sm" aria-hidden="true">{prefs[key] ? "On" : "Off"}</span>
    <Switch id="pref-{key}" aria-describedby="pref-{key}-note" bind:checked={() => prefs[key], (on) => void save({ [key]: on })} />
  </div>
{/snippet}

<Hero title="Appearance" />
<SettingsNav />
{#if prefs.loaded}
  <div class="two">
    <section class="card">
      <h2 id="look">Look</h2>
      <div class="segment my-3" role="group" aria-labelledby="look">
        {#each looks as [value, name] (value)}
          <button type="button" class="pill" aria-pressed={prefs.theme === value} onclick={() => save({ theme: value })}>{name}</button>
        {/each}
      </div>
      <p class="text-muted-foreground text-sm">Your choice is part of the encrypted vault, so after a restart it applies once you unlock.</p>
      {#each view as row (row[0])}{@render toggle(row)}{/each}
    </section>
    <section class="card">
      <div class="flex items-center gap-3"><Nura mood="wave" size={74} /><h2>Nura</h2></div>
      {#each nura as row (row[0])}{@render toggle(row)}{/each}
    </section>
  </div>
{:else if loaded.problem}
  <section class="card" role="alert"><p class="mb-3">These settings didn't load. {loaded.problem}</p><Button onclick={loaded.reload}>Try again</Button></section>
{/if}
