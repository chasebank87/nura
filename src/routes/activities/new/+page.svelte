<script lang="ts">
  import { page } from "$app/state";
  import ActivityForm from "$lib/activities/ActivityForm.svelte";
  import { handoffOf } from "$lib/app/shortcuts";
</script>

<!-- The form reads its links and draft once, so a new address or a hand-off from the quick log starts it again. -->
{#key `${page.url.search}:${handoffOf(page.state) ?? ""}`}<ActivityForm />{/key}
