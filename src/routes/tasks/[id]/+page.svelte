<script lang="ts">
  import { page } from "$app/state";
  import TaskDetail from "$lib/tasks/TaskDetail.svelte";
</script>

{#key page.params.id}<TaskDetail id={page.params.id!} />{/key}
