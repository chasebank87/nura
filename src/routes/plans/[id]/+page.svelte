<script lang="ts">
  import { page } from "$app/state";
  import PlanPage from "$lib/plans/PlanPage.svelte";
</script>

{#key page.params.id}<PlanPage id={page.params.id!} />{/key}
