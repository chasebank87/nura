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
<ul class="places" class:pairs={shown().length % 3 === 1}>
  {#each shown() as [name, to, detail] (to)}
    <li><a class="card lift block h-full" href={to}><h2>{name}</h2><p class="text-muted-foreground">{detail}</p></a></li>
  {/each}
</ul>
<!-- The same words on the Mac and on iOS, so you can see that your devices run the same release. -->
<p class="version text-muted-foreground">Nura {shownVersion}</p>

<style>
  /* The places sit in rows of three, so no tile is left alone on the last row. Eleven, with Sync, end on a row of two. Ten, without it, sit in rows of two, or five when there is room. */
  .places { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; }
  @container page (width >= 34rem) { .places { grid-template-columns: repeat(3, minmax(0, 1fr)); } .places.pairs { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
  @container page (width >= 64rem) { .places.pairs { grid-template-columns: repeat(5, minmax(0, 1fr)); } }
  .version { margin-top: 20px; font-size: 0.85rem; }
</style>
