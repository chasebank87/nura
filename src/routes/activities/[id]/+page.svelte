<script lang="ts">
  import { page } from "$app/state";
  import ActivityDetail from "$lib/activities/ActivityDetail.svelte";
</script>

{#key page.params.id}<ActivityDetail id={page.params.id!} />{/key}
