<script lang="ts">
  import Hero from "$lib/app/Hero.svelte";
  import Notices from "$lib/settings/Notices.svelte";
  import { places } from "$lib/settings/places";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
</script>

<Hero title="Settings" mood="happy" prop="wrench" />
<SettingsNav />
<Notices />
<ul class="places">
  {#each places as [name, to, detail] (to)}
    <li><a class="card lift block h-full" href={to}><h2>{name}</h2><p class="text-muted-foreground">{detail}</p></a></li>
  {/each}
</ul>

<style>
  /* Nine places sit in even rows of three, so no tile is left alone on the last row. */
  .places { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; }
  @container page (width >= 34rem) { .places { grid-template-columns: repeat(3, minmax(0, 1fr)); } }
</style>
