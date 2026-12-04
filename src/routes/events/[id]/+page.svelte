<script lang="ts">
  import { page } from "$app/state";
  import EventPage from "$lib/events/EventPage.svelte";
</script>

{#key page.params.id}<EventPage id={page.params.id!} />{/key}
