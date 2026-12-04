<script lang="ts">
  import { page } from "$app/state";
  import PolicyPage from "$lib/policies/PolicyPage.svelte";
</script>

{#key page.params.id}<PolicyPage id={page.params.id!} />{/key}
