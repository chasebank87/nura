<script lang="ts">
  import { page } from "$app/state";
  import PersonPage from "$lib/events/PersonPage.svelte";
</script>

{#key page.params.person}<PersonPage eventId={page.params.id!} id={page.params.person!} />{/key}
