<script lang="ts">
  import { page } from "$app/state";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { tasks } from "$lib/tasks/api";
  import TaskForm from "$lib/tasks/TaskForm.svelte";
  const task = new Loaded(() => tasks.get(page.params.id!));
</script>

<Section from={task}>{#snippet children(t)}<TaskForm task={t} />{/snippet}</Section>
