<script lang="ts">
  import { page } from "$app/state";
  import Profile from "$lib/customers/Profile.svelte";
</script>

{#key page.params.id}<Profile id={page.params.id!} />{/key}
