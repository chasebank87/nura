<script lang="ts">
  import Hero from "$lib/app/Hero.svelte";
  import Notices from "$lib/settings/Notices.svelte";
  import { shown } from "$lib/settings/places.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  import { shownVersion } from "$lib/app/version";
</script>

<Hero title="Settings" mood="happy" prop="wrench" />
<SettingsNav />
<Notices />
<ul class="places">
  {#each shown() as [name, to, detail] (to)}
    <li><a class="card lift block h-full" href={to}><h2>{name}</h2><p class="text-muted-foreground">{detail}</p></a></li>
  {/each}
</ul>
<!-- The same words on the Mac and on iOS, so you can see that your devices run the same release. -->
<p class="version text-muted-foreground">Nura {shownVersion}</p>

<style>
  .places { display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 14px; }
  .version { margin-top: 20px; font-size: 0.85rem; }
</style>
